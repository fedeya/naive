//! Inclusive ranges for indexed surfaces. Only the adapter knows what a row is.
use super::{Bindings, Parser, Position, Scope, checked_range, letter};
use mlua::{Function, Lua, Result, Table};
use naive_client::modal::{self, ModalAction, Mode, Op, Target};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Default)]
struct Stream {
    prefix: String,
    mode: Mode,
    last_put: Option<ModalAction>,
    // A workspace adapter can serve multiple windows with independent selections.
    selected_objects: HashMap<Option<usize>, String>,
}

pub(super) struct Indexed {
    pub bindings: Rc<Bindings>,
    pub spec: Table,
    scope: Scope,
    stream: RefCell<Stream>,
}

impl Indexed {
    pub fn new(bindings: Rc<Bindings>, scope: Scope, spec: Table) -> Rc<Self> {
        Rc::new(Self {
            bindings,
            spec,
            scope,
            stream: RefCell::default(),
        })
    }

    fn position(&self) -> Result<Option<(Position, Option<usize>)>> {
        let (cursor, anchor, size, view) = self.spec.get::<Function>("position")?.call::<(
            Option<usize>,
            Option<usize>,
            Option<usize>,
            Option<usize>,
        )>(())?;
        let (Some(cursor), Some(size)) = (cursor, size) else {
            return Ok(None);
        };
        if size == 0 {
            return Ok(None);
        }
        if anchor.is_none() {
            self.stream.borrow_mut().selected_objects.remove(&view);
        }
        Ok(Some((
            Position {
                cursor: cursor.clamp(1, size),
                anchor: anchor.map(|a| a.clamp(1, size)),
                size,
            },
            view,
        )))
    }

    fn select(&self, cursor: usize, anchor: Option<usize>) -> Result<()> {
        self.spec.get::<Function>("select")?.call((cursor, anchor))
    }

    fn mode(&self) -> Result<Mode> {
        if self.stream.borrow().mode == Mode::OperatorPending {
            return Ok(Mode::OperatorPending);
        }
        Ok(Mode::indexed(
            self.position()?.is_some_and(|(p, _)| p.anchor.is_some()),
        ))
    }

    pub fn view(self: &Rc<Self>, lua: &Lua) -> Result<Table> {
        let view = lua.create_table()?;
        view.set("spec", self.spec.clone())?;
        let surface = self.clone();
        view.set(
            "mode",
            lua.create_function(move |_, _: Table| {
                Ok(match surface.mode()? {
                    Mode::Normal => "n",
                    Mode::Visual(_) => "x",
                    Mode::OperatorPending => "o",
                })
            })?,
        )?;
        let surface = self.clone();
        view.set(
            "feed",
            super::yieldable(
                lua,
                lua.create_function(move |lua, (_, key): (Table, String)| {
                    let ch = if key == "<Esc>" {
                        '\x1b'
                    } else {
                        letter(&key)?
                    };
                    surface.feed(lua, ch)
                })?,
            )?,
        )?;
        Ok(view)
    }

    fn feed(&self, lua: &Lua, key: char) -> Result<(bool, Option<Function>)> {
        let mode = Mode::indexed(self.position()?.is_some_and(|(p, _)| p.anchor.is_some()));
        let parser = Parser {
            lua,
            bindings: &self.bindings,
            scope: self.scope,
            spec: &self.spec,
            hints: None,
        };
        let cmd = {
            let mut stream = self.stream.borrow_mut();
            stream.mode = Mode::Normal;
            let Some(cmd) =
                modal::feed(&mut stream.prefix, key, |keys| parser.resolve(keys, mode))?
            else {
                return Ok((false, None));
            };
            if let Op::Pending(next) = cmd.action {
                stream.mode = next;
                return Ok((true, None));
            }
            cmd
        };
        Ok((true, self.execute(lua, cmd)?))
    }

    pub fn execute(&self, lua: &Lua, mut cmd: ModalAction) -> Result<Option<Function>> {
        if cmd.action == Op::Repeat {
            let Some(last) = self.stream.borrow().last_put.clone() else {
                return Ok(None);
            };
            cmd = last;
        }
        match cmd.action {
            Op::Ignore | Op::Pending(_) => return Ok(None),
            Op::Callback => {
                let Target::Mapping(key) = &cmd.target else {
                    return Err(mlua::Error::runtime("Expected a visual mapping"));
                };
                return self.bindings.mapping(self.scope, false, key).map(Some);
            }
            Op::Put | Op::Before => {
                let Some(value) = self.bindings.get(cmd.register) else {
                    return self.spec.get("missing");
                };
                if let Some(put) = self.spec.get::<Option<Function>>("put")? {
                    let run = put.bind((value, cmd.action == Op::Before, cmd.count.max(1)))?;
                    self.stream.borrow_mut().last_put = Some(cmd);
                    return Ok(Some(run));
                }
                return Ok(None);
            }
            _ => {}
        }
        let Some((pos, view)) = self.position()? else {
            return self.spec.get("empty");
        };
        let Position {
            cursor,
            anchor,
            size,
        } = pos;
        if cmd.target == Target::Selection
            && let Some(key) = self.stream.borrow().selected_objects.get(&view)
        {
            cmd.target = Target::Object(key.clone());
        }
        let count = cmd.count.max(1);
        let end = cursor.saturating_add(count - 1).min(size);
        let set_selection = |cursor, anchor, object| {
            self.select(cursor, anchor)?;
            let mut stream = self.stream.borrow_mut();
            if let Some(key) = object {
                stream.selected_objects.insert(view, key);
            } else {
                stream.selected_objects.remove(&view);
            }
            Ok(None)
        };
        match cmd.action {
            Op::Cancel | Op::End => return set_selection(cursor, None, None),
            Op::Begin(_) => return set_selection(end, Some(cursor), None),
            Op::Swap => {
                return self
                    .select(anchor.unwrap_or(cursor), Some(cursor))
                    .map(|_| None);
            }
            _ => {}
        }
        let (a, b) = if matches!(cmd.target, Target::Mapping(_)) {
            let Some((a, b)) = self.bindings.range(lua, self.scope, &cmd, pos, None)? else {
                return Ok(None);
            };
            if cmd.action == Op::Select {
                return set_selection(b, Some(a), None);
            }
            (a, b)
        } else {
            let other = if let Target::Motion(key) = &cmd.target {
                let motions = self.spec.get::<Table>("motions")?;
                let motion = motions.raw_get::<Function>(key.as_str())?;
                motion
                    .call::<i64>((cursor, count, size))?
                    .clamp(1, size as i64) as usize
            } else {
                anchor.unwrap_or(end)
            };
            if cmd.action == Op::Move {
                return self.select(other, anchor).map(|_| None);
            }
            (cursor.min(other), cursor.max(other))
        };
        let reader = match &cmd.target {
            Target::Object(key) => self
                .spec
                .get::<Table>("objects")?
                .raw_get::<Function>(key.as_str())?,
            _ => self.spec.get("read")?,
        };
        let Some(value) = reader.call::<Option<Table>>((a, b))? else {
            return Ok(None);
        };
        if cmd.action == Op::Select {
            let first = value.get::<Option<usize>>("first")?.unwrap_or(a);
            let last = value.get::<Option<usize>>("last")?.unwrap_or(b);
            checked_range((Some(first), Some(last)), size)?;
            let object = match cmd.target {
                Target::Object(key) => Some(key),
                _ => None,
            };
            return set_selection(last, Some(first), object);
        }
        if anchor.is_some() {
            set_selection(a, None, None)?;
        }
        match cmd.action {
            Op::Yank => {
                self.bindings.yank(value.clone(), cmd.register);
                if let Some(copied) = self.spec.get::<Option<Function>>("copied")? {
                    return copied
                        .bind((value, cmd.register.map(|ch| ch.to_string())))
                        .map(Some);
                }
                Ok(None)
            }
            Op::Operator => self.bindings.operator(&cmd, value).map(Some),
            _ => Ok(None),
        }
    }
}
