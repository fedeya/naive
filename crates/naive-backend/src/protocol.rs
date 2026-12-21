//! Convert scoped Lua callbacks to typed events. Adapters never construct a
//! local session ID or select a destination for another run's messages.
use std::collections::HashMap;

use mlua::{
    AnyUserData, Function, Lua, LuaSerdeExt, Result, Table, UserData, UserDataFields,
    UserDataMethods,
};
use naive_core::{
    Action, AgentEvent, Capabilities, Change, ConversationRef, HistoricalTurn, Outcome, Request,
    RunId,
};
use serde_json::Value;

use crate::Provider;

#[derive(Debug)]
pub(crate) enum Output {
    Send(Value),
    Event(AgentEvent),
}

#[derive(Default)]
struct Queue {
    ready: bool,
    output: Vec<Output>,
}

fn push(lua: &Lua, output: Output) {
    lua.app_data_mut::<Queue>().unwrap().output.push(output);
}

fn outcome(status: String, error: Option<String>) -> Result<Outcome> {
    match status.as_str() {
        "completed" => Ok(Outcome::Completed),
        "interrupted" => Ok(Outcome::Interrupted),
        "failed" => Ok(Outcome::Failed(
            error.unwrap_or_else(|| "Turn failed".into()),
        )),
        _ => Err(mlua::Error::runtime("Invalid turn status")),
    }
}

struct Run {
    id: RunId,
    provider: String,
    expected: Option<String>,
}

impl Run {
    fn emit(&self, lua: &Lua, change: Change) -> Result<()> {
        push(
            lua,
            Output::Event(AgentEvent::Turn {
                run: self.id,
                change,
            }),
        );
        Ok(())
    }
}

impl UserData for Run {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("session", |_, run| Ok(run.id.session.index()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("started", |lua, run, native_id: String| {
            if native_id.is_empty() || run.expected.as_ref().is_some_and(|id| id != &native_id) {
                return Err(mlua::Error::runtime(
                    "Backend returned a different conversation",
                ));
            }
            run.emit(
                lua,
                Change::Started(ConversationRef {
                    provider: run.provider.clone(),
                    native_id,
                }),
            )
        });
        methods.add_method("delta", |lua, run, (item, text)| {
            run.emit(lua, Change::Delta { item, text })
        });
        methods.add_method("final", |lua, run, (item, text)| {
            run.emit(lua, Change::Final { item, text })
        });
        methods.add_method("notice", |lua, run, message| {
            run.emit(lua, Change::Notice(message))
        });
        methods.add_method("requested", |lua, run, (id, description)| {
            run.emit(lua, Change::Requested(Request { id, description }))
        });
        methods.add_method("resolved", |lua, run, id| {
            run.emit(lua, Change::Resolved(id))
        });
        methods.add_method("finish", |lua, run, (status, error)| {
            run.emit(lua, Change::Finished(outcome(status, error)?))
        });
    }
}

fn history(turns: Table) -> Result<Vec<HistoricalTurn>> {
    turns
        .sequence_values::<Table>()
        .map(|turn| {
            let turn = turn?;
            let messages = turn
                .get::<Table>("messages")?
                .sequence_values::<Table>()
                .map(|m| {
                    let m = m?;
                    Ok((m.get("id")?, m.get("text")?))
                })
                .collect::<Result<_>>()?;
            Ok(HistoricalTurn {
                prompt: turn.get("prompt")?,
                messages,
                outcome: outcome(turn.get("status")?, turn.get("error")?)?,
            })
        })
        .collect()
}

pub(crate) struct Protocol {
    lua: Lua,
    provider: String,
    api: Table,
    receive: Function,
    runs: HashMap<RunId, AnyUserData>,
    pub command: Option<Vec<String>>,
    pub capabilities: Capabilities,
}

impl Protocol {
    pub fn new(provider: &Provider) -> Result<Self> {
        let (lua, module) = provider.load()?;
        lua.set_app_data(Queue::default());
        let send = lua.create_function(|lua, message: Table| {
            push(
                lua,
                Output::Send(lua.from_value(mlua::Value::Table(message))?),
            );
            Ok(())
        })?;
        let (rpc, receive): (Table, Function) = lua
            .load(include_str!("../../../runtime/lua/naive/rpc.lua"))
            .set_name("naive.rpc")
            .eval::<Function>()?
            .call(send)?;
        let command = module.get("command")?;
        let api = module.get::<Function>("connect")?.call::<Table>(rpc)?;
        api.get::<Function>("submit")?;
        let declared = module.get::<Option<Table>>("capabilities")?;
        let check = |name: &str| {
            let enabled = match &declared {
                Some(c) => c.get::<bool>(name)?,
                None => false,
            };
            if enabled != api.get::<Option<Function>>(name)?.is_some() {
                return Err(mlua::Error::runtime(format!(
                    "Capability and handler disagree · {name}"
                )));
            }
            Ok(enabled)
        };
        let capabilities = Capabilities {
            history: check("history")?,
            interrupt: check("interrupt")?,
            decline: check("decline")?,
        };
        if let Some(initialize) = api.get::<Option<Function>>("initialize")? {
            let ready = lua.create_function(|lua, ()| {
                lua.app_data_mut::<Queue>().unwrap().ready = true;
                Ok(())
            })?;
            initialize.call::<()>(ready)?;
        } else {
            lua.app_data_mut::<Queue>().unwrap().ready = true;
        }
        Ok(Self {
            lua,
            provider: provider.name.clone(),
            api,
            receive,
            runs: HashMap::new(),
            command,
            capabilities,
        })
    }

    pub fn ready(&self) -> bool {
        self.lua.app_data_ref::<Queue>().unwrap().ready
    }

    pub fn drain(&mut self) -> Vec<Output> {
        let output = std::mem::take(&mut self.lua.app_data_mut::<Queue>().unwrap().output);
        for item in &output {
            if let Output::Event(AgentEvent::Turn {
                run,
                change: Change::Finished(_),
            }) = item
            {
                self.runs.remove(run);
            }
        }
        output
    }

    pub fn receive(&mut self, message: Value) -> Result<Vec<Output>> {
        self.receive.call::<()>(self.lua.to_value(&message)?)?;
        Ok(self.drain())
    }

    pub fn command(&mut self, action: Action) -> Result<Vec<Output>> {
        match action {
            Action::Submit(s) => {
                let native_id = s.conversation.map(|r| r.native_id);
                let handle = self.lua.create_userdata(Run {
                    id: s.run,
                    provider: self.provider.clone(),
                    expected: native_id.clone(),
                })?;
                let Some(cwd) = s.directory.to_str() else {
                    return Ok(vec![Output::Event(AgentEvent::Turn {
                        run: s.run,
                        change: Change::Finished(Outcome::Failed(
                            "Backend requires a UTF-8 path".into(),
                        )),
                    })]);
                };
                self.runs.insert(s.run, handle.clone());
                self.api
                    .get::<Function>("submit")?
                    .call::<()>((handle, s.text, cwd, native_id))?;
            }
            Action::LoadHistory {
                session,
                conversation,
            } => {
                let native_id = conversation.native_id.clone();
                let done = self.lua.create_function(
                    move |lua, (turns, error): (Option<Table>, Option<String>)| {
                        let result = match turns {
                            Some(turns) => Ok(history(turns)?),
                            None => Err(error.unwrap_or_else(|| "History unavailable".into())),
                        };
                        push(
                            lua,
                            Output::Event(AgentEvent::History {
                                session,
                                conversation: conversation.clone(),
                                result,
                            }),
                        );
                        Ok(())
                    },
                )?;
                if let Some(load) = self.api.get::<Option<Function>>("history")? {
                    load.call::<()>((native_id, done))?;
                } else {
                    done.call::<()>((mlua::Value::Nil, "Backend does not support history"))?;
                }
            }
            Action::Interrupt(run) | Action::Decline { run, .. } => {
                let Some(handle) = self.runs.get(&run) else {
                    return Ok(vec![]);
                };
                let (name, request) = match action {
                    Action::Decline { request, .. } => ("decline", Some(request)),
                    _ => ("interrupt", None),
                };
                if let Some(f) = self.api.get::<Option<Function>>(name)? {
                    f.call::<()>((handle.clone(), request))?;
                } else {
                    push(
                        &self.lua,
                        Output::Event(AgentEvent::Turn {
                            run,
                            change: Change::Notice(format!("Unsupported operation · {name}")),
                        }),
                    );
                }
            }
        }
        Ok(self.drain())
    }
}

#[cfg(test)]
#[path = "replay.rs"]
mod replay;
