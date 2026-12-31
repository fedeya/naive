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

#[derive(Default)]
struct Bindings {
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
    let draft = text.clone();
    let dispatch = lua.create_function(move |lua, invocation: AnyUserData| {
        let Invocation { cmd, selection } = invocation.take()?;
        let Some(value) = selection else {
            return Ok((false, None));
        };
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
        Err(mlua::Error::runtime("Missing operator callback"))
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
            scope: Scope::Draft,
            spec: &self.reader,
        }
        .resolve(keys, mode)
    }

    pub fn apply_maps(&self, edits: Table, leader: char) -> Result<()> {
        let mut layers = self.layers.borrow().clone();
        for edit in edits.sequence_values::<Table>() {
            let edit = edit?;
            let mode = edit.get::<String>("mode")?;
            if matches!(mode.as_str(), "n" | "x" | "o") {
                let key = edit
                    .get::<String>(1)?
                    .replace("<leader>", &leader.to_string());
                let key = if mode == "n" && key.contains('<') && !key.starts_with("<prefix>") {
                    naive_client::parse_keys(&key)
                        .map_err(mlua::Error::runtime)?
                        .concat()
                } else {
                    key
                };
                let default = edit.get::<bool>("default")?;
                let rhs = edit.get::<mlua::Value>(2)?;
                let is_action = matches!(rhs, mlua::Value::Function(_))
                    || matches!(
                        rhs,
                        mlua::Value::String(ref text)
                            if text
                                .to_str()?
                                .strip_prefix("<Cmd>")
                                .and_then(|s| s.strip_suffix("<CR>"))
                                .is_some_and(|s| !s.is_empty())
                    );
                if default
                    && mode == "n"
                    && !edit.get::<bool>("motion")?
                    && !edit.get::<bool>("expr")?
                    && is_action
                    && (self.reader_command(&key, Mode::Normal)?.is_some()
                        || self
                            .parser(Scope::Draft)
                            .resolve(&key, Mode::Normal)?
                            .is_some())
                {
                    layers.remove(&(default, mode, key));
                    continue;
                }
                let key = if key == "<CR>" && !default {
                    "\r".into()
                } else if let Some(prefix) = key.strip_suffix("<Tab>")
                    && !prefix.is_empty()
                {
                    format!("{prefix}\t")
                } else {
                    key
                };
                if edit.get::<mlua::Value>(2)?.is_nil() {
                    if !default {
                        layers.remove(&(true, mode.clone(), key.clone()));
                        if key == "\r" {
                            layers.remove(&(true, mode.clone(), "<CR>".into()));
                        }
                    }
                    layers.remove(&(default, mode, key));
                } else {
                    layers.insert((default, mode, key), edit);
                }
            }
        }
        self.layers.replace(layers);
        self.bindings.leader.set(leader);
        Ok(())
    }

    fn parser(&self, scope: Scope) -> Parser<'_> {
        Parser {
            scope,
            spec: &self.text,
        }
    }

    fn resolve(&self, surface: Surface, keys: &str, mode: Mode) -> Result<Option<ModalAction>> {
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
        let cmd = self.parser(scope).resolve(keys, mode)?;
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
    ) -> Result<Option<(usize, usize)>> {
        let Target::Object(key) = &cmd.target else {
            return Err(mlua::Error::runtime("Expected a text object target"));
        };
        let reader = self
            .text
            .get::<Table>("objects")?
            .get::<Function>(key.as_str())?;
        let result = checked_range(
            reader.call((text, cursor + 1, cmd.count.max(1)))?,
            text.len(),
        )?;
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
        self.resolve(surface, keys, mode)
            .map_err(|err| err.to_string())
    }
    fn range(
        &self,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        _anchor: Option<usize>,
    ) -> std::result::Result<Option<(usize, usize)>, String> {
        self.text_range(cmd, text, cursor)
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
