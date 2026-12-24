//! Resolve Lua tools on the workspace thread. Only the public schema and
//! instructions cross to the backend. Tool calls are scoped to the caller.
use crate::{Runtime, runtime::session_id, workspace::session_item};
use mlua::{Error, Function, LuaSerdeExt, Result, Table};
use naive_client::{App, SessionId};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub enum ToolReply {
    Value(Value),
    Program(naive_client::ProcessSpec),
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
        if app.sessions()[id.index()].active_turn().is_none() || app.read_only(id) {
            return Err(Error::runtime("No active turn in the calling session"));
        }
        let callback = self.tools()?.get("call")?;
        let pending = self.invoke(
            app,
            callback,
            (session, model, name, self.lua.to_value(&args)?),
        )?;
        // Unlike a keyboard callback a tool must never act on whichever
        // session or dialog the user happens to have focused.
        for key in pending.clone().pairs::<String, mlua::Value>() {
            if !matches!(key?.0.as_str(), "links" | "value") {
                return Err(Error::runtime(
                    "Tools may only update links in their own session",
                ));
            }
        }
        let program: Function = self.tools()?.get("program")?;
        if let Some(path) = program.call::<Option<String>>(name)? {
            if pending.contains_key("links")? {
                return Err(Error::runtime("Program tools cannot change links"));
            }
            let mut argv = vec![path];
            argv.extend(pending.get::<Vec<String>>("value")?);
            return Ok(ToolReply::Program(naive_client::ProcessSpec {
                argv,
                cwd: Some(app.sessions()[id.index()].directory.clone()),
                env: vec![],
                stdin: None,
                keep_stdin_open: false,
                timeout: Some(std::time::Duration::from_secs(25)),
                stream_stdout: false,
                stream_stderr: false,
            }));
        }
        let value = self.lua.from_value(pending.get("value")?)?;
        let links = pending
            .get::<Option<Vec<Table>>>("links")?
            .unwrap_or_default();
        for spec in &links {
            if session_id(app, spec.get("id")?)? != id {
                return Err(Error::runtime("Cannot change another session"));
            }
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
        assert_eq!(tools[0]["name"], "custom");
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
