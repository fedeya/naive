//! Mappings that decide what a key does while it is still in the input queue.
//! They can read the workspace. Staged requests need an action, so they fail.
use mlua::{Function, Lua, Table, Value};
use naive_client::{App, Binding};
use std::{cell::RefCell, collections::HashMap};

struct Entry {
    run: Function,
    /// A function that it returned, until the client asks for it.
    chosen: Option<Function>,
}

pub(crate) struct Expressions {
    lua: Lua,
    lent: Table,
    entries: RefCell<HashMap<usize, Entry>>,
}

impl Expressions {
    pub fn new(lua: Lua, lent: Table) -> Self {
        Self {
            lua,
            lent,
            entries: Default::default(),
        }
    }

    pub fn replace(&self, functions: impl Iterator<Item = (usize, Function)>) {
        let entries = functions.map(|(id, run)| (id, Entry { run, chosen: None }));
        *self.entries.borrow_mut() = entries.collect();
    }

    pub fn take(&self, id: usize) -> Option<Function> {
        self.entries.borrow_mut().get_mut(&id)?.chosen.take()
    }

    fn choose(&self, app: &mut App, id: usize) -> mlua::Result<Option<Binding>> {
        let run = self.entries.borrow().get(&id).map(|e| e.run.clone());
        let run = run.ok_or_else(|| mlua::Error::runtime("Unknown mapping"))?;
        match crate::runtime::with_client(&self.lua, &self.lent, app, || run.call(()))? {
            Value::Nil | Value::Boolean(false) => Ok(None),
            Value::String(text) => {
                let rhs = text.to_str()?;
                let Some(name) = rhs
                    .strip_prefix("<Cmd>")
                    .and_then(|s| s.strip_suffix("<CR>"))
                    .filter(|s| !s.is_empty())
                else {
                    return Err(mlua::Error::runtime(if Binding::named(&rhs).is_ok() {
                        format!("command names now require <Cmd>{rhs}<CR> or a function")
                    } else {
                        "expected <Cmd>command<CR> or a function".into()
                    }));
                };
                if let Ok(binding) = Binding::named(name) {
                    return Ok(Some(binding));
                }
                let action = self
                    .lent
                    .get::<Function>("run_command")?
                    .bind(name.to_string())?;
                if let Some(entry) = self.entries.borrow_mut().get_mut(&id) {
                    entry.chosen = Some(action);
                }
                Ok(Some(Binding::Callback(id)))
            }
            Value::Function(action) => {
                if let Some(entry) = self.entries.borrow_mut().get_mut(&id) {
                    entry.chosen = Some(action);
                }
                Ok(Some(Binding::Callback(id)))
            }
            value => Err(mlua::Error::runtime(format!(
                "expected an expr mapping to return an action or nil, got {}",
                value.type_name()
            ))),
        }
    }
}

impl naive_client::Expressions for Expressions {
    fn resolve(&self, app: &mut App, id: usize) -> Result<Option<Binding>, String> {
        self.choose(app, id).map_err(|error| error.to_string())
    }
}
