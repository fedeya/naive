use super::Runtime;
use mlua::{Function, Table, Value};
use naive_client::{Binding, InsertAction, Keymap};
use std::collections::HashMap;

impl Runtime {
    /// Validate the whole batch before replacing the live bindings and hints.
    pub(crate) fn apply_keymaps(&mut self, map: &mut Keymap, edits: Table) -> mlua::Result<()> {
        if !self.role.has_client() {
            return Ok(());
        }
        let mut updated = map.clone();
        let mut added = HashMap::new();
        let mut added_commands = HashMap::new();
        for edit in edits.sequence_values::<Table>() {
            let edit = edit?;
            let keys = edit.get::<String>(1)?;
            let mode = edit.get::<String>("mode")?;
            if matches!(mode.as_str(), "x" | "o")
                || edit.get::<bool>("motion")? && edit.get::<bool>("default")?
            {
                continue;
            }
            let action = match edit.get::<Value>(2)? {
                Value::Function(_)
                    if mode == "n"
                        && (edit.get::<bool>("expr")? || edit.get::<bool>("motion")?) =>
                {
                    None
                }
                Value::Function(callback) if edit.get::<bool>("expr")? => {
                    let id = self.next_callback + added.len();
                    added.insert(id, callback);
                    Some(Binding::Expression(id))
                }
                Value::Function(callback) => {
                    let id = self.next_callback + added.len();
                    added.insert(id, callback);
                    Some(Binding::Callback(id))
                }
                Value::String(ref rhs) if mode == "i" && rhs.to_str()?.as_ref() == "<Esc>" => {
                    updated
                        .set_insert(&keys, Some(InsertAction::Escape))
                        .map_err(mlua::Error::runtime)?;
                    continue;
                }
                Value::String(command) => {
                    let rhs = command.to_str()?;
                    if let Some(name) = rhs
                        .strip_prefix("<Cmd>")
                        .and_then(|s| s.strip_suffix("<CR>"))
                        .filter(|s| !s.is_empty())
                    {
                        let id = self.next_callback + added.len();
                        added.insert(
                            id,
                            self.lent
                                .get::<Function>("run_command")?
                                .bind(name.to_string())?,
                        );
                        added_commands.insert(id, name.to_string());
                        Some(Binding::Callback(id))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let deleted = edit.get::<Value>(2)?.is_nil();
            match mode.as_str() {
                "i" => updated.set_insert(&keys, action.map(InsertAction::Run)),
                "t" => updated.set_terminal(&keys, action),
                _ if deleted => updated.delete_layer(&keys, edit.get("default")?),
                _ => updated.set_layer(
                    &keys,
                    action,
                    edit.get("default")?,
                    edit.get(3)?,
                    edit.get("repeat_ms")?,
                ),
            }
            .map_err(mlua::Error::runtime)?;
        }

        let mut callbacks = HashMap::new();
        let mut command_callbacks = HashMap::new();
        for id in updated.callback_ids() {
            let function = self
                .callbacks
                .get(&id)
                .or_else(|| added.get(&id))
                .ok_or_else(|| mlua::Error::runtime("Unknown callback"))?;
            callbacks.insert(id, function.clone());
            if let Some(name) = self
                .command_callbacks
                .get(&id)
                .or_else(|| added_commands.get(&id))
            {
                command_callbacks.insert(id, name.clone());
            }
        }
        let hints = self.lua.create_table()?;
        for (binding, hint) in updated.hints() {
            if let Binding::Callback(id) = binding {
                if let Some(name) = command_callbacks.get(&id) {
                    hints.set(name.as_str(), hint)?;
                    hints.set(format!("<Cmd>{name}<CR>"), hint)?;
                } else {
                    hints.set(&callbacks[&id], hint)?;
                }
            }
        }
        self.modal.apply_maps(edits, updated.leader())?;
        self.lent.set("hints", hints)?;
        self.next_callback += added.len();
        self.expressions.replace(
            updated
                .expression_ids()
                .map(|id| (id, callbacks[&id].clone())),
        );
        self.callbacks = callbacks;
        self.command_callbacks = command_callbacks;
        *map = updated;
        Ok(())
    }
}
