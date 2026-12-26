//! Resolve Lua tools on the workspace thread. Only the public schema and
//! instructions cross to the backend. Tool calls are scoped to the caller.
use crate::{Runtime, runtime::session_id, workspace::session_item};
use mlua::{Error, Function, LuaSerdeExt, Result, Table};
use naive_client::{App, RunId, SessionId};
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

/// What Lua offers the agent of one session.
#[derive(Debug, PartialEq)]
pub struct AgentConfig {
    /// Schemas of the Naive tools.
    pub tools: Vec<Value>,
    pub instructions: Option<String>,
    /// Other MCP servers by name. Lua validates them and each backend
    /// translates them, so the host passes them through unread.
    pub servers: Option<Value>,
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

    pub fn agent_config(&self, app: &App, id: SessionId) -> Result<AgentConfig> {
        let describe: Function = self.tools()?.get("describe")?;
        let (tools, instructions, servers): (Vec<Table>, Option<String>, Option<Table>) =
            describe.call(self.tool_context(app, id)?)?;
        let json = |table| self.lua.from_value(mlua::Value::Table(table));
        Ok(AgentConfig {
            tools: tools.into_iter().map(json).collect::<Result<_>>()?,
            instructions,
            servers: servers.map(json).transpose()?,
        })
    }

    /// The MCP servers of a session, for a backend that reads its history.
    pub fn agent_servers(&self, app: &App, id: SessionId) -> Result<Option<Value>> {
        let servers: Function = self.tools()?.get("servers")?;
        let servers: Option<Table> = servers.call(self.tool_context(app, id)?)?;
        let json = |table| self.lua.from_value(mlua::Value::Table(table));
        servers.map(json).transpose()
    }

    pub fn call_tool(
        &mut self,
        app: &mut App,
        id: SessionId,
        name: &str,
        args: Value,
    ) -> Result<ToolReply> {
        let (session, model) = self.tool_context(app, id)?;
        let Some(turn) = app.sessions()[id.index()]
            .active_turn()
            .filter(|_| !app.read_only(id))
        else {
            return Err(Error::runtime("No active turn in the calling session"));
        };
        let run = turn.id;
        let callback = self.tools()?.get("call")?;
        let pending = self.invoke(
            app,
            callback,
            true,
            (session, model, name, self.lua.to_value(&args)?),
        )?;
        let program: Function = self.tools()?.get("program")?;
        let path = program.call::<Option<String>>(name)?;
        if (pending.contains_key("load")? || pending.contains_key("wait")?) && path.is_none() {
            return self.read_reply(app, run, pending);
        }
        if let Some(open) = pending.get::<Option<Table>>("open")?
            && path.is_none()
        {
            return tool_child(id, run, &pending, open).map(ToolReply::Later);
        }
        // Unlike a keyboard callback a tool must never act on whichever
        // session or dialog the user happens to have focused.
        for key in pending.clone().pairs::<String, mlua::Value>() {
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

    // Continuations are strictly read-only, including the last one.
    pub(crate) fn read_reply(&self, app: &App, run: RunId, pending: Table) -> Result<ToolReply> {
        let load = pending.get::<Option<Table>>("load")?;
        let wait = pending.get::<Option<Table>>("wait")?;
        for key in pending.clone().pairs::<String, mlua::Value>() {
            if !matches!(key?.0.as_str(), "load" | "wait" | "value")
                || load.is_some() && wait.is_some()
            {
                return Err(Error::runtime("Waiting tools may only read sessions"));
            }
        }
        let step = if let Some(load) = load {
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
        for key in pending.clone().pairs::<String, mlua::Value>() {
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
            naive.mcp.add("docs", {
              url = "https://example.com/mcp", headers = { Authorization = "Bearer key" },
            })
            naive.mcp.add("first", function(ctx)
              if ctx.cwd == "/project/first" then
                return { command = "npx", args = { "-y", "server" }, env = { ROOT = ctx.cwd } }
              end
            end)
            naive.mcp.add("second", function(ctx)
              if ctx.cwd == "/project/second" then return { command = "other" } end
            end)
            naive.mcp.add("bare", { command = "server", args = {}, env = {} })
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
        // A server with headers never reaches the provider as written.
        let refused = rt.agent_config(&app, id).unwrap_err().to_string();
        assert!(
            refused
                .contains("MCP server docs · could not open its relay · Relays are not available"),
            "{refused}"
        );
        assert!(!refused.contains("Bearer key"));
        let relay = crate::runtime::RecordedRelay::default();
        rt.set_relay(Box::new(relay.clone()));
        let config = rt.agent_config(&app, id).unwrap();
        assert!(config.tools.iter().any(|tool| tool["name"] == "custom"));
        assert_eq!(
            config.instructions.unwrap(),
            "/project/first with codex\n\nUse custom for the directory."
        );
        assert_eq!(
            config.servers.clone().unwrap(),
            json!({
                "docs":{"url":"http://127.0.0.1:9/1","headers":{"Authorization":"Bearer token-1"}},
                "first":{"command":"npx","args":["-y","server"],"env":{"ROOT":"/project/first"}},
                "bare":{"command":"server"},
            })
        );
        let (_, _, spec) = relay.0.borrow()[0].clone();
        assert_eq!(spec.url, "https://example.com/mcp");
        assert_eq!(
            spec.headers,
            [("Authorization".into(), "Bearer key".into())]
        );
        assert_eq!(relay.1.borrow()[&1], Some(id.index() + 1));
        // The next turn keeps the address that the provider already has.
        assert_eq!(rt.agent_config(&app, id).unwrap().servers, config.servers);
        assert_eq!(
            relay.calls(),
            [
                "open 1 https://example.com/mcp",
                "set 1 https://example.com/mcp"
            ]
        );
        // The history of a session gets the servers that the provider reached
        // by itself. This never opens a relay or carries its real headers.
        let mut direct = config.servers.clone().unwrap();
        direct.as_object_mut().unwrap().remove("docs");
        assert_eq!(rt.agent_servers(&app, id).unwrap(), Some(direct));
        assert_eq!(relay.calls().len(), 2);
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
        assert!(app.current().unwrap().links.is_empty());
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
        assert!(app.sessions().iter().all(|s| s.links.is_empty()));
    }
}
