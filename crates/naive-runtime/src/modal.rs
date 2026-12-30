//! Host for the modal grammar. Lua supplies live binding tables and callbacks.
mod parse;
mod stream;

use mlua::{AnyUserData, Function, Lua, Result, Table, UserData};
use naive_client::{
    Modal, ModalAction, TextSelection,
    modal::{Mode, Op, Shape, Surface, Target},
};
use parse::Parser;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Scope {
    Draft,
    Field,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Field => "field",
        }
    }
}

#[derive(Default)]
struct Bindings {
    maps: RefCell<HashMap<(Scope, bool), HashMap<String, Table>>>,
    registers: RefCell<HashMap<char, Table>>,
    leader: Cell<char>,
}

impl Bindings {
    fn get(&self, name: Option<char>) -> Option<Table> {
        self.registers.borrow().get(&name.unwrap_or('"')).cloned()
    }

    fn yank(&self, value: Table, name: Option<char>) {
        let mut registers = self.registers.borrow_mut();
        if let Some(name) = name {
            registers.insert(name, value.clone());
        }
        registers.insert('"', value);
    }

    fn mapping(&self, scope: Scope, operator: bool, key: &str) -> Result<Function> {
        self.maps
            .borrow()
            .get(&(scope, operator))
            .and_then(|map| map.get(key))
            .ok_or_else(|| mlua::Error::runtime("Mapping removed"))?
            .get(2)
    }

    fn range(
        &self,
        lua: &Lua,
        scope: Scope,
        cmd: &ModalAction,
        pos: Position,
        text: Option<&str>,
    ) -> Result<Option<(usize, usize)>> {
        let Target::Mapping(key) = &cmd.target else {
            return Err(mlua::Error::runtime("Expected a range mapping"));
        };
        let operator = cmd.action != Op::Select;
        let reader = self.mapping(scope, operator, key)?;
        let ctx = lua.create_table()?;
        ctx.set("scope", scope.name())?;
        ctx.set("mode", if operator { "o" } else { "x" })?;
        ctx.set("count", cmd.count.max(1))?;
        ctx.set("cursor", pos.cursor)?;
        ctx.set("anchor", pos.anchor)?;
        ctx.set("size", pos.size)?;
        ctx.set("text", text)?;
        ctx.set("register", cmd.register.map(|c| c.to_string()))?;
        ctx.set("operator", cmd.operator.map(|c| c.to_string()))?;
        checked_range(reader.call(ctx)?, pos.size)
    }
}

struct Position {
    cursor: usize,
    anchor: Option<usize>,
    size: usize,
}

fn checked_range(
    pair: (Option<usize>, Option<usize>),
    size: usize,
) -> Result<Option<(usize, usize)>> {
    match pair {
        (None, None) => Ok(None),
        (Some(a), Some(b)) if a > 0 && a <= b && b <= size => Ok(Some((a, b))),
        _ => Err(mlua::Error::runtime(
            "Expected a one-based inclusive range within the surface",
        )),
    }
}

pub(crate) struct Grammar {
    lua: Lua,
    bindings: Rc<Bindings>,
    text: Table,
    reader: Table,
    pub lent: RefCell<Option<Table>>,
    layers: RefCell<HashMap<(bool, String, String), Table>>,
    serial: Cell<u64>,
    deferred: RefCell<Option<(u64, Function)>>,
    pub dispatch: Function,
}

pub(crate) struct Invocation {
    pub cmd: ModalAction,
    pub selection: Option<TextSelection>,
}
impl UserData for Invocation {}

pub(crate) fn snapshot(lua: &Lua, value: TextSelection) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("text", value.text)?;
    table.set("kind", value.kind)?;
    Ok(table)
}

fn copy(lua: &Lua, value: &Table) -> Result<Table> {
    let table = lua.create_table()?;
    for pair in value.pairs::<mlua::Value, mlua::Value>() {
        let (key, value) = pair?;
        table.raw_set(key, value)?;
    }
    Ok(table)
}

fn register_name(value: mlua::Value) -> Result<Option<char>> {
    match value {
        mlua::Value::Nil => Ok(None),
        mlua::Value::String(name) => match *name.as_bytes() {
            [ch @ b'a'..=b'z'] => Ok(Some(ch.into())),
            _ => Err(mlua::Error::runtime("Expected a register from a to z")),
        },
        _ => Err(mlua::Error::runtime("Expected a register from a to z")),
    }
}

/// The public view of the register bank. Callers never share the stored table.
fn registers(lua: &Lua, bindings: Rc<Bindings>) -> Result<Table> {
    let table = lua.create_table()?;
    let bank = bindings.clone();
    table.set(
        "get",
        lua.create_function(move |lua, name: mlua::Value| {
            bank.get(register_name(name)?)
                .map(|value| copy(lua, &value))
                .transpose()
        })?,
    )?;
    table.set(
        "set",
        lua.create_function(move |lua, (value, name): (Table, mlua::Value)| {
            let name = register_name(name)?;
            let value = copy(lua, &value)?;
            let utf8 = |value| matches!(value, mlua::Value::String(s) if s.to_str().is_ok());
            if !utf8(value.raw_get("text")?) {
                return Err(mlua::Error::runtime("Expected UTF-8 register text"));
            }
            match value.raw_get::<mlua::Value>("kind")? {
                mlua::Value::Nil => value.raw_set("kind", "character")?,
                kind if utf8(kind.clone()) => {}
                _ => return Err(mlua::Error::runtime("Expected a register kind")),
            }
            bindings.yank(value, name);
            Ok(())
        })?,
    )?;
    Ok(table)
}

fn yieldable(lua: &Lua, resolve: Function) -> Result<Function> {
    lua.load(
        r#"
        local resolve = ...
        return function(...)
            local handled, run = resolve(...)
            if run then run() end
            return handled
        end
    "#,
    )
    .set_name("draft action")
    .call(resolve)
}

pub(crate) fn install(lua: &Lua, api: &Table) -> Result<Rc<Grammar>> {
    let bindings = Rc::new(Bindings::default());
    let text = lua.create_table()?;
    api.set("registers", registers(lua, bindings.clone())?)?;
    let bank = bindings.clone();
    let draft = text.clone();
    let dispatch = lua.create_function(move |lua, invocation: AnyUserData| {
        let Invocation { cmd, selection } = invocation.take()?;
        let Some(value) = selection else {
            return Ok((false, None));
        };
        let run = if let (Op::Callback, Target::Mapping(key)) = (cmd.action, &cmd.target) {
            bank.mapping(Scope::Draft, false, key)?
                .bind((value.text, value.kind))?
        } else {
            let v = snapshot(lua, value)?;
            let windows: Table = lua.globals().get::<Table>("naive")?.get("windows")?;
            v.set(
                "session",
                windows.get::<Function>("session")?.call::<usize>(())?,
            )?;
            if cmd.action == Op::Yank {
                let copied = draft.get::<Option<Function>>("copied")?;
                let name = cmd.register.map(|ch| ch.to_string());
                return Ok((true, copied.map(|run| run.bind((v, name))).transpose()?));
            }
            return Err(mlua::Error::runtime("Missing operator callback"));
        };
        Ok((true, Some(run)))
    })?;
    let dispatch = yieldable(lua, dispatch)?;
    Ok(Rc::new(Grammar {
        lua: lua.clone(),
        bindings,
        text,
        reader: lua.create_table()?,
        lent: Default::default(),
        layers: Default::default(),
        serial: Default::default(),
        deferred: Default::default(),
        dispatch,
    }))
}

impl Grammar {
    pub fn draft_keys(&self) -> Table {
        self.text.clone()
    }
    pub fn reader_keys(&self) -> Table {
        self.reader.clone()
    }

    pub fn reader_command(&self, keys: &str, mode: Mode) -> Result<Option<ModalAction>> {
        Parser {
            bindings: None,
            scope: Scope::Draft,
            spec: &self.reader,
        }
        .resolve(keys, mode)
    }

    pub fn apply_maps(&self, edits: Table, leader: char) -> Result<()> {
        let mut maps = self.bindings.maps.borrow().clone();
        let mut layers = self.layers.borrow().clone();
        for edit in edits.sequence_values::<Table>() {
            let edit = edit?;
            let mode = edit.get::<String>("mode")?;
            let scope: Option<String> = edit.get("scope")?;
            if scope.is_none() && matches!(mode.as_str(), "n" | "x" | "o") {
                let key = edit
                    .get::<String>(1)?
                    .replace("<leader>", &leader.to_string());
                let default = edit.get::<bool>("default")?;
                let key = if key == "<CR>" && !default {
                    "\r".into()
                } else if let Some(prefix) = key.strip_suffix("<Tab>")
                    && !prefix.is_empty()
                {
                    format!("{prefix}\t")
                } else {
                    key
                };
                let slot = (default, mode.clone(), key);
                if edit.get::<mlua::Value>(2)?.is_nil() {
                    layers.remove(&slot);
                } else {
                    layers.insert(slot, edit.clone());
                }
            }
            let operator = match mode.as_str() {
                "x" => false,
                "o" => true,
                _ => continue,
            };
            let key = edit
                .get::<String>(1)?
                .replace("<leader>", &leader.to_string());
            let callback = edit.get::<mlua::Value>(2)?.is_function()
                && !edit.get::<bool>("expr")?
                && !edit.get::<bool>("motion")?;
            let map = maps.entry((Scope::Draft, operator)).or_default();
            if edit.get::<bool>("default")?
                && let Some(existing) = map.get(&key)
                && !existing.get::<bool>("default")?
            {
                continue;
            }
            if callback && scope.is_some() {
                map.retain(|old, _| !key.starts_with(old) && !old.starts_with(&key));
                map.insert(key, edit);
            } else {
                map.remove(&key);
            }
        }
        self.layers.replace(layers);
        self.bindings.maps.replace(maps);
        self.bindings.leader.set(leader);
        Ok(())
    }

    fn parser(&self, scope: Scope) -> Parser<'_> {
        Parser {
            bindings: Some(&self.bindings),
            scope,
            spec: &self.text,
        }
    }

    fn resolve(
        &self,
        surface: Surface,
        keys: &str,
        mode: Mode,
        mappings: bool,
    ) -> Result<Option<ModalAction>> {
        let scope = match surface {
            Surface::Draft { empty } => {
                if empty
                    && mode == Mode::Normal
                    && self
                        .text
                        .get::<Table>("passthrough")?
                        .raw_get::<bool>(keys)?
                {
                    return Ok(None);
                }
                Scope::Draft
            }
            Surface::Field => Scope::Field,
        };
        let cmd = self.parser(scope).parse(keys, mode, mappings)?;
        if cmd.is_none()
            && matches!(mode, Mode::Visual(_))
            && !keys.starts_with(self.bindings.leader.get())
        {
            return Ok(Some(ModalAction::new(Op::Ignore)));
        }
        Ok(cmd)
    }

    fn text_range(
        &self,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        anchor: Option<usize>,
    ) -> Result<Option<(usize, usize)>> {
        let result = if let Target::Object(key) = &cmd.target {
            let reader = self
                .text
                .get::<Table>("objects")?
                .get::<Function>(key.as_str())?;
            checked_range(
                reader.call((text, cursor + 1, cmd.count.max(1)))?,
                text.len(),
            )?
        } else {
            let pos = Position {
                cursor: cursor + 1,
                anchor: anchor.map(|i| i + 1),
                size: text.len(),
            };
            self.bindings
                .range(&self.lua, Scope::Draft, cmd, pos, Some(text))?
        };
        Ok(result.map(|(a, b)| (a - 1, b)))
    }
}

impl Modal for Grammar {
    fn refresh(
        self: Rc<Self>,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        visual: Option<(usize, Shape)>,
    ) -> Option<ModalAction> {
        stream::Stream::new(self)
            .refresh(cmd, text, cursor, visual)
            .ok()
            .flatten()
    }
    fn stream(self: Rc<Self>) -> Box<dyn naive_client::modal::TextStream> {
        Box::new(stream::Stream::new(self))
    }
    fn parse(
        &self,
        surface: Surface,
        keys: &str,
        mode: Mode,
    ) -> std::result::Result<Option<ModalAction>, String> {
        self.resolve(surface, keys, mode, true)
            .map_err(|err| err.to_string())
    }
    fn range(
        &self,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        anchor: Option<usize>,
    ) -> std::result::Result<Option<(usize, usize)>, String> {
        self.text_range(cmd, text, cursor, anchor)
            .map_err(|err| err.to_string())
    }
    fn read(&self, name: Option<char>) -> std::result::Result<Option<TextSelection>, String> {
        self.bindings
            .get(name)
            .map(|t| -> Result<_> {
                Ok(TextSelection {
                    text: t.get("text")?,
                    kind: t.get("kind")?,
                })
            })
            .transpose()
            .map_err(|err| err.to_string())
    }
    fn write(
        &self,
        name: Option<char>,
        value: TextSelection,
        session: usize,
    ) -> std::result::Result<(), String> {
        let v = snapshot(&self.lua, value).map_err(|err| err.to_string())?;
        v.set("session", session).map_err(|err| err.to_string())?;
        self.bindings.yank(v, name);
        Ok(())
    }
}
