use super::Runtime;
use super::sessions::validate_terminal;
use mlua::LuaSerdeExt;
use mlua::{Function, Lua, Table};
use naive_client::{App, LastResult, Msg, SessionId, TerminalAlert, TerminalEvent};

/// Changes applied to the local session projection outside Runtime::update.
pub enum SessionEvent<'a> {
    Create,
    Enter,
    Start {
        turn: naive_client::Uuid,
        untitled: bool,
    },
    Finish {
        turn: naive_client::Uuid,
        result: LastResult,
    },
    Synced,
    Request(String),
    Signal(&'a serde_json::Value),
    Background,
    Directory(&'a str),
    BackendChanged(&'a str),
    Moved {
        from: &'a std::path::Path,
        from_root: &'a std::path::Path,
        followed: bool,
    },
}

pub(super) fn turn_event(app: &App, msg: &Msg) -> Option<(SessionId, SessionEvent<'static>)> {
    use naive_client::{AgentEvent, Change};
    let Msg::Agent(AgentEvent::Turn { run, change, .. }) = msg else {
        return None;
    };
    let index = run.session.index();
    let active = || {
        let session = app.sessions().get(index)?;
        let run = session.local_run(*run);
        session.active_turn().filter(|turn| turn.id == run)
    };
    match change {
        Change::Finished(outcome) => {
            let event = SessionEvent::Finish {
                turn: active()?.uuid,
                result: outcome.into(),
            };
            Some((run.session, event))
        }
        Change::Started(_) => {
            let turn = active()?;
            if turn.status != naive_client::Status::Sending {
                return None;
            }
            let turn = turn.uuid;
            let session = &app.sessions()[index];
            let untitled = session.meta.conversation.is_none() && session.meta.title.is_none();
            Some((run.session, SessionEvent::Start { turn, untitled }))
        }
        Change::Requested(request) => {
            if active()?.requests.iter().any(|r| r.id == request.id) {
                return None;
            }
            Some((run.session, SessionEvent::Request(request.id.clone())))
        }
        _ => None,
    }
}

impl Runtime {
    pub fn bind_hooks(&self, app: &mut App) {
        app.keymap.modal.get_or_insert_with(|| self.modal.clone());
        app.keymap
            .expressions
            .get_or_insert_with(|| self.expressions.clone());
        if app.listener.is_some() {
            return;
        }
        let lua = self.lua.clone();
        let hooks = self.hooks.clone();
        app.on_enter = Some(Box::new(move |session| {
            session_start(&lua, &hooks, session).map_err(|err| format!("Lua · {err}"))
        }));
        let hooks = self.hooks.clone();
        app.handles_split = Some(Box::new(move |key, candidate| {
            hooks
                .get::<Function>("handles_split")
                .and_then(|handler| handler.call((key, candidate)))
                .unwrap_or(false)
        }));
        let hooks = self.hooks.clone();
        app.listener = Some(Box::new(move |event| {
            use naive_client::Event::*;
            let id = |session: Option<SessionId>| session.map_or(0, |s| s.index() + 1);
            let hook = |name| hooks.get::<Function>(name);
            match event {
                WindowOpened {
                    session,
                    key,
                    startup,
                    split,
                } => hook("open").and_then(|f| {
                    let (target, direction) = split
                        .map(|(key, right)| (Some(key), Some(if right { "right" } else { "down" })))
                        .unwrap_or_default();
                    f.call::<()>((id(session), key, startup, target, direction))
                }),
                WindowClosed(key) => hook("close").and_then(|f| f.call(key)),
                TerminalToggle(session) => hook("toggle").and_then(|f| f.call(id(session))),
                SessionClosed(session) => {
                    return hook("delete")
                        .and_then(|f| f.call::<Option<Vec<String>>>(id(Some(session))))
                        .map(Option::unwrap_or_default)
                        .map_err(|err| format!("Lua · {err}"));
                }
            }
            .map(|()| Vec::new())
            .map_err(|err| format!("Lua · {err}"))
        }));
    }
    /// Emit once after resolving a daemon UUID to a local session. Updates
    /// handled by Runtime::update already emit their own events.
    pub fn emit_session(&self, app: &mut App, id: SessionId, event: SessionEvent<'_>) {
        if let Err(error) = self.dispatch_session(app, id, event) {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn dispatch_session(
        &self,
        app: &App,
        id: SessionId,
        event: SessionEvent<'_>,
    ) -> mlua::Result<()> {
        let session = app
            .sessions()
            .get(id.index())
            .ok_or_else(|| mlua::Error::runtime("unknown session"))?;
        let item = crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
        let emit = &self.session_event;
        match event {
            SessionEvent::Create => emit.call(("session.create", item)),
            SessionEvent::Enter => emit.call(("session.enter", item)),
            SessionEvent::Start { turn, untitled } => {
                emit.call(("session.start", item, untitled, turn.to_string()))
            }
            SessionEvent::Synced => emit.call(("session.synced", item)),
            SessionEvent::Finish { turn, result } => {
                let outcome = match result {
                    LastResult::Completed => "completed",
                    LastResult::Interrupted => "interrupted",
                    LastResult::Failed => "failed",
                };
                emit.call(("session.finish", item, outcome, turn.to_string()))
            }
            SessionEvent::Request(request) => emit.call(("session.request", item, request)),
            SessionEvent::Signal(data) => {
                emit.call(("session.signal", item, self.lua.to_value(data)?))
            }
            SessionEvent::Background => emit.call(("session.background", item)),
            SessionEvent::Directory(path) => emit.call(("session.directory", item, path)),
            SessionEvent::BackendChanged(from) => {
                emit.call(("session.backend_changed", item, from))
            }
            SessionEvent::Moved {
                from,
                from_root,
                followed,
            } => emit.call(("session.moved", item, from, followed, from_root)),
        }
    }

    pub(super) fn emit_terminal(&self, app: &App, event: &TerminalEvent) -> mlua::Result<()> {
        let live = app
            .terminals()
            .iter()
            .find(|t| t.resource == event.terminal);
        let Some(live) = live else {
            return Ok(());
        };
        let terminal = crate::workspace::terminal_item(&self.lua, live)?;
        terminal.set("visible", event.visible)?;
        terminal.set("focused", event.focused)?;
        let table = self.lua.create_table()?;
        table.set("terminal", terminal)?;
        let name = match &event.alert {
            TerminalAlert::Bell => "terminal.bell",
            TerminalAlert::Notification { title, body } => {
                table.set("title", title.as_str())?;
                table.set("body", body.as_str())?;
                "terminal.notification"
            }
        };
        self.hooks.get::<Function>("route")?.call((name, table))
    }
}

fn session_start(
    lua: &Lua,
    hooks: &Table,
    s: &naive_client::Session,
) -> mlua::Result<naive_client::SessionStart> {
    use naive_client::SessionStart;
    let data = lua.create_table()?;
    data.set("id", s.id.index() + 1)?;
    data.set("parent", s.parent.map(|p| p.index() + 1))?;
    data.set("saved", s.meta.conversation.is_some())?;
    data.set("turns", s.turns.len())?;
    data.set("has_draft", !s.draft.is_empty())?;
    data.set("backend", s.meta.backend.as_deref())?;
    match hooks.get::<Function>("enter")?.call::<mlua::Value>(data)? {
        mlua::Value::Boolean(false) => Ok(SessionStart::Idle),
        mlua::Value::Boolean(true) | mlua::Value::Nil => Ok(SessionStart::Connect),
        mlua::Value::Table(command) => {
            let argv = command
                .sequence_values()
                .collect::<mlua::Result<Vec<String>>>()?;
            validate_terminal(&argv)?;
            Ok(SessionStart::Terminal(argv))
        }
        _ => Err(mlua::Error::runtime(
            "Expected a boolean or a terminal command",
        )),
    }
}
