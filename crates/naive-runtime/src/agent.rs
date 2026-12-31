//! Resolve Lua tools on the workspace thread. Only the public schema and
//! instructions cross to the backend. Tool calls are scoped to the caller.
use crate::{Runtime, runtime::session_id, workspace::session_item};
use mlua::{Error, Function, LuaSerdeExt, Result, Table};
use naive_client::{App, LastResult, RunId, SessionId};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub enum ToolReply {
    Value(Value),
    /// Pass it to `Runtime::finish_tool`.
    Later(ToolRequest),
    Program(naive_client::ProcessSpec),
}

/// What a tool needs before it can answer. Bound to the caller's live turn.
#[derive(Debug, PartialEq)]
pub struct ToolRequest {
    pub(crate) run: RunId,
    pub(crate) step: ToolStep,
}

#[derive(Debug, PartialEq)]
pub(crate) enum ToolStep {
    Search(naive_client::TurnSearch, Function),
    Relations(naive_client::RelationQuery, Function),
    History {
        session: SessionId,
        older: Option<usize>,
        done: Function,
    },
    Wait {
        ms: u64,
        done: Function,
    },
    /// A background child of the calling session.
    Child(Table),
}

/// Providers can wake to answer a task notification after finishing a turn.
/// Keep the same ownership check for the initial call and every continuation.
pub(crate) fn tool_run(app: &App, id: SessionId) -> Option<RunId> {
    let session = app.sessions().get(id.index())?;
    if session.deleted || app.read_only(id) {
        return None;
    }
    if let Some(turn) = session.active_turn() {
        return Some(turn.id);
    }
    let run = session.background_run()?;
    let conversation = session.meta.conversation.as_ref()?;
    (session.summary.result == Some(LastResult::Completed)
        && conversation.provider == app.backend(id)
        && !session.queued())
    .then_some(run)
}

impl Runtime {
    fn tool_context(&self, app: &App, id: SessionId) -> Result<(Table, Option<String>)> {
        let s = app
            .sessions()
            .get(id.index())
            .filter(|s| !s.deleted)
            .ok_or_else(|| Error::runtime("Unknown session"))?;
        let session = session_item(&self.lua, app, s, &app.label(s))?;
        Ok((session, app.settings(id).remove("model")))
    }

    fn tools(&self) -> Result<Table> {
        self.lua.globals().get::<Table>("naive")?.get("tools")
    }

    pub fn agent_config(&self, app: &App, id: SessionId) -> Result<(Vec<Value>, Option<String>)> {
        let describe: Function = self.tools()?.get("describe")?;
        let (tools, instructions): (Vec<Table>, Option<String>) =
            describe.call(self.tool_context(app, id)?)?;
        let tools = tools
            .into_iter()
            .map(|tool| self.lua.from_value(mlua::Value::Table(tool)))
            .collect::<Result<Vec<_>>>()?;
        Ok((tools, instructions))
    }

    pub fn call_tool(
        &mut self,
        app: &mut App,
        id: SessionId,
        name: &str,
        args: Value,
    ) -> Result<ToolReply> {
        let (session, model) = self.tool_context(app, id)?;
        let run = tool_run(app, id).ok_or_else(|| {
            Error::runtime("No active turn or background work in the calling session")
        })?;
        let callback = self.tools()?.get("call")?;
        let pending = self.invoke(
            app,
            callback,
            true,
            (session, model, name, self.lua.to_value(&args)?),
        )?;
        let program: Function = self.tools()?.get("program")?;
        let path = program.call::<Option<String>>(name)?;
        if (pending.contains_key("search")?
            || pending.contains_key("relations")?
            || pending.contains_key("load")?
            || pending.contains_key("wait")?)
            && path.is_none()
        {
            return self.read_reply(app, run, pending);
        }
        if let Some(open) = pending.get::<Option<Table>>("open")?
            && path.is_none()
        {
            return tool_child(id, run, &pending, open).map(ToolReply::Later);
        }
        for key in pending.pairs::<String, mlua::Value>() {
            if !matches!(key?.0.as_str(), "links" | "titles" | "value") {
                return Err(Error::runtime(
                    "Tools may only update links, rename or create a child in their own session",
                ));
            }
        }
        if let Some(path) = path {
            if pending.contains_key("links")? || pending.contains_key("titles")? {
                return Err(Error::runtime("Program tools cannot change sessions"));
            }
            let mut argv = vec![path];
            argv.extend(pending.get::<Vec<String>>("value")?);
            return Ok(ToolReply::Program(naive_client::ProcessSpec {
                argv,
                cwd: Some(app.sessions()[id.index()].directory.clone()),
                env: vec![],
                stdin: None,
                timeout: Some(std::time::Duration::from_secs(25)),
                stream_stdout: false,
                stream_stderr: false,
                binary: false,
                foreground: false,
                service: false,
            }));
        }
        let value = self.lua.from_value(pending.get("value")?)?;
        let links = pending
            .get::<Option<Vec<Table>>>("links")?
            .unwrap_or_default();
        let titles = pending
            .get::<Option<Vec<Table>>>("titles")?
            .unwrap_or_default();
        for spec in links.iter().chain(&titles) {
            if session_id(app, spec.get("id")?)? != id {
                return Err(Error::runtime("Cannot change another session"));
            }
        }
        for spec in &titles {
            let title = naive_client::valid_title(&spec.get::<String>("title")?);
            if !title.is_some_and(|title| app.set_title(id, title)) {
                return Err(Error::runtime("Session is read only"));
            }
        }
        if !titles.is_empty() {
            self.scene.refresh();
        }
        if !links.is_empty() {
            for spec in links {
                if !app.set_link(id, spec.get("key")?, spec.get("state")?) {
                    return Err(Error::runtime("Session is read only"));
                }
            }
            self.scene.refresh();
        }
        Ok(ToolReply::Value(value))
    }

    pub(crate) fn read_reply(&self, app: &App, run: RunId, pending: Table) -> Result<ToolReply> {
        let search = pending.get::<Option<Table>>("search")?;
        let relations = pending
            .get::<Option<Vec<Table>>>("relations")?
            .unwrap_or_default();
        let load = pending.get::<Option<Table>>("load")?;
        let wait = pending.get::<Option<Table>>("wait")?;
        let readers = [&search, &load, &wait].into_iter().flatten().count() + relations.len();
        for key in pending.pairs::<String, mlua::Value>() {
            if !matches!(
                key?.0.as_str(),
                "search" | "relations" | "load" | "wait" | "value"
            ) || readers > 1
            {
                return Err(Error::runtime("Waiting tools may only read sessions"));
            }
        }
        let step = if let Some(spec) = search {
            ToolStep::Search(crate::runtime::turn_search(app, &spec)?, spec.get("done")?)
        } else if let Some(spec) = relations.first() {
            let naive_client::RelationRequest::Find(query) =
                crate::runtime::relation_request(&self.lua, app, spec)?
            else {
                return Err(Error::runtime("Waiting tools may only read sessions"));
            };
            ToolStep::Relations(query, spec.get("done")?)
        } else if let Some(load) = load {
            ToolStep::History {
                session: session_id(app, load.get("id")?)?,
                older: load.get("older")?,
                done: load.get("done")?,
            }
        } else if let Some(wait) = wait {
            ToolStep::Wait {
                ms: wait.get("ms")?,
                done: wait.get("done")?,
            }
        } else {
            return self.tool_value(pending).map(ToolReply::Value);
        };
        Ok(ToolReply::Later(ToolRequest { run, step }))
    }

    /// The result of a callback that must not stage any other request.
    pub(crate) fn tool_value(&self, pending: Table) -> Result<Value> {
        for key in pending.pairs::<String, mlua::Value>() {
            if key?.0 != "value" {
                return Err(Error::runtime("This tool callback may only return a value"));
            }
        }
        self.lua.from_value(pending.get("value")?)
    }
}

/// A tool cannot move focus, use another session's checkout or take over a
/// draft or an existing conversation.
fn tool_child(id: SessionId, run: RunId, pending: &Table, open: Table) -> Result<ToolRequest> {
    for key in pending.clone().pairs::<String, mlua::Value>() {
        if !matches!(key?.0.as_str(), "open" | "value") {
            return Err(Error::runtime("Create a child on its own"));
        }
    }
    if open.get::<Option<usize>>("inherit")? != Some(id.index() + 1)
        || !open.get::<bool>("background")?
        || !open.contains_key("done")?
        || !open.contains_key("prompt")?
        || open.contains_key("consume")?
        || open.contains_key("native_id")?
    {
        return Err(Error::runtime(
            "Tools may only create a background child of their own session with a prompt and a callback",
        ));
    }
    Ok(ToolRequest {
        run,
        step: ToolStep::Child(open),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Source;
    use naive_client::Command;
    use serde_json::json;

    fn runtime(source: &str) -> Runtime {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("init.lua");
        std::fs::write(&path, source).unwrap();
        Source::Explicit(path).load().unwrap().runtime
    }

    #[test]
    fn configured_instructions_and_tools_are_session_specific() {
        let mut rt = runtime(
            r#"
            naive.instructions.clear()
            naive.instructions.add("project", "replace me")
            naive.instructions.add("project", function(ctx)
              return ctx.cwd .. " with " .. ctx.backend
            end)
            naive.instructions.add("unused", "remove me")
            naive.instructions.remove("unused")
            naive.tools.remove("link_pull_request")
            naive.tools.register("custom", {
              description = "Return the working directory",
              instructions = "Use custom for the directory.",
              run = function(ctx) return ctx.cwd end,
            })
        "#,
        );
        let mut app = App::default();
        app.default_backend = "codex".into();
        app.open("/project/first".into());
        let id = app.current().unwrap().id;
        assert!(rt.call_tool(&mut app, id, "custom", json!({})).is_err());
        app.dispatch(Command::SetDraft {
            session: id,
            text: "work".into(),
        });
        app.dispatch(Command::Submit);
        app.open("/project/second".into());
        let (tools, instructions) = rt.agent_config(&app, id).unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "custom"));
        assert_eq!(
            instructions.unwrap(),
            "/project/first with codex\n\nUse custom for the directory."
        );
        assert_eq!(
            rt.call_tool(&mut app, id, "custom", json!({})).unwrap(),
            ToolReply::Value(json!("/project/first"))
        );
        assert!(
            rt.call_tool(&mut app, id, "link_pull_request", json!({}))
                .is_err()
        );
    }

    #[test]
    fn a_history_callback_cannot_stage_a_write() {
        let mut rt = runtime(
            r#"
            naive.tools.register("bad", {
              description = "Attempt a write after reading history",
              run = function(ctx)
                return naive.sessions.load(ctx.session, function()
                  naive.sessions.set_link(ctx.session, "bad", "open")
                end)
              end,
            })
        "#,
        );
        let mut app = App::default();
        app.open("/one".into());
        let id = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session: id,
            text: "work".into(),
        });
        app.dispatch(Command::Submit);
        let ToolReply::Later(read) = rt.call_tool(&mut app, id, "bad", json!({})).unwrap() else {
            panic!("expected a history request");
        };
        let (tx, rx) = std::sync::mpsc::channel();
        rt.finish_tool(&mut app, read, move |reply| tx.send(reply).unwrap());
        rt.update(&mut app, naive_client::Msg::Wake);
        assert!(rx.try_recv().unwrap().unwrap_err().contains("only read"));
        assert!(app.current().unwrap().meta.links.is_empty());
    }

    #[test]
    fn tools_cannot_redirect_pending_writes_to_the_focused_session() {
        let mut rt = runtime(
            r#"
            naive.tools.register("bad", {
              description = "Attempt to write to another session",
              run = function(ctx)
                naive.sessions.set_link(ctx.session,"local","open")
                naive.sessions.set_link(2,"other","open")
              end,
            })
        "#,
        );
        let mut app = App::default();
        app.open("/one".into());
        let id = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session: id,
            text: "work".into(),
        });
        app.dispatch(Command::Submit);
        app.open("/two".into());
        assert!(rt.call_tool(&mut app, id, "bad", json!({})).is_err());
        assert!(app.sessions().iter().all(|s| s.meta.links.is_empty()));
    }
}
