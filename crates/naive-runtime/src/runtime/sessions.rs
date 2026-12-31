use super::Runtime;
use mlua::IntoLuaMulti;
use mlua::{Function, Table, Value};
use naive_client::{App, Effect, OpenIntent, SessionId};
use std::path::PathBuf;

impl Runtime {
    /// Without a callback, only a failure needs reporting.
    pub(super) fn finish_launch(
        &mut self,
        app: &mut App,
        token: u64,
        result: Result<SessionId, String>,
    ) -> mlua::Result<()> {
        let Some(done) = self.launching.remove(&token) else {
            if let Err(reason) = result {
                app.notify(reason);
            }
            return Ok(());
        };
        match result {
            Ok(id) => {
                let session = &app.sessions()[id.index()];
                let item =
                    crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
                self.call(app, done, item)
            }
            Err(reason) => self.call(app, done, (mlua::Value::Nil, reason)),
        }
    }

    /// Without a callback, only a failure needs reporting.
    pub(super) fn finish_move(
        &mut self,
        app: &mut App,
        token: u64,
        failure: Option<String>,
    ) -> mlua::Result<()> {
        match (self.moving.remove(&token), failure) {
            (Some(done), failure) => self.call(app, done, (failure.is_none(), failure)),
            (None, Some(reason)) => {
                app.notify(format!("Could not move session · {reason}"));
                Ok(())
            }
            (None, None) => Ok(()),
        }
    }

    pub(super) fn checkout_hook(
        &mut self,
        app: &mut App,
        hook: &str,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<()> {
        let Some(callback) = self
            .hooks
            .get::<Table>("checkout")?
            .get::<Option<Function>>(hook)?
        else {
            return Ok(());
        };
        self.call(app, callback, args)
    }

    pub fn prepare(&mut self, app: &mut App, id: SessionId) -> mlua::Result<()> {
        let project = app.sessions()[id.index()].project().to_owned();
        let callback = self.hooks.get::<Table>("checkout")?.get("prepare")?;
        self.call(app, callback, (id.index() + 1, project))
    }
    /// Returns the arguments for the creation callback.
    #[allow(
        clippy::type_complexity,
        reason = "The tuple matches the Lua session creation callback"
    )]
    pub(super) fn create_child(
        &self,
        app: &mut App,
        open: &Table,
    ) -> mlua::Result<((Option<Table>, Option<String>), Effect)> {
        let parent = session_id(app, open.get("inherit")?)?;
        let opts = naive_client::ChildOptions {
            backend: open.get("backend")?,
            options: open.get::<Option<_>>("options")?.unwrap_or_default(),
            native_id: open.get("native_id")?,
            title: open.get("title")?,
            links: open.get::<Option<_>>("links")?.unwrap_or_default(),
            prompt: open.get("prompt")?,
            consume: open.get("consume")?,
            background: open.get("background")?,
            prepare: open.get("prepare")?,
            detached: open.get("detached")?,
        };
        Ok(match app.create_child(parent, opts) {
            Ok((id, effect)) => {
                let session = &app.sessions()[id.index()];
                let item =
                    crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
                ((Some(item), None), effect)
            }
            Err(reason) => ((None, Some(session_error(reason))), Effect::None),
        })
    }

    /// The host resolves the directory first. Only a session that asks for
    /// nothing but focus gives way to further input.
    pub(super) fn create_session(&mut self, app: &mut App, open: &Table) -> mlua::Result<()> {
        let backend = open.get::<Option<String>>("backend")?;
        let new = naive_client::NewSession {
            host: open.get("host")?,
            conversation: open.get::<Option<_>>("native_id")?.map(|native_id| {
                naive_client::ConversationRef {
                    provider: backend.clone().unwrap_or_default(),
                    native_id,
                }
            }),
            stage: None,
            title: open.get("title")?,
            links: open.get::<Option<_>>("links")?.unwrap_or_default(),
            parent: open
                .get::<Option<usize>>("parent")?
                .map(|id| session_id(app, id))
                .transpose()?,
            project: project_path(open)?,
            backend,
            options: open.get::<Option<_>>("options")?.unwrap_or_default(),
            prompt: open.get("prompt")?,
            prepare: open.get::<Option<_>>("prepare")?.unwrap_or_default(),
            background: open.get::<Option<_>>("background")?.unwrap_or_default(),
        };
        let path = open.get("path")?;
        if !open.get::<bool>("launch")? {
            self.emit(app.resolve(path, OpenIntent::Create(new)));
            return Ok(());
        }
        let done = open.get::<Option<Function>>("done")?;
        match (app.launch(path, new), done) {
            (Ok((token, effect)), done) => {
                if let Some(done) = done {
                    self.launching.insert(token, done);
                }
                self.emit(effect);
                Ok(())
            }
            (Err(reason), Some(done)) => self.call(app, done, (mlua::Value::Nil, reason)),
            (Err(reason), None) => {
                app.notify(reason);
                Ok(())
            }
        }
    }
}

pub(super) fn validate_terminal(argv: &[String]) -> mlua::Result<()> {
    if argv.iter().any(|s| s.contains('\0')) || argv.first().is_some_and(String::is_empty) {
        return Err(mlua::Error::runtime("Invalid terminal command"));
    }
    Ok(())
}
pub(super) fn project_path(spec: &Table) -> mlua::Result<Option<PathBuf>> {
    let project = spec.get::<Option<PathBuf>>("project")?;
    if project.as_ref().is_some_and(|path| !path.is_absolute()) {
        return Err(mlua::Error::runtime("A project needs an absolute path"));
    }
    Ok(project)
}

pub(super) fn move_project(spec: &Table) -> mlua::Result<naive_client::MoveProject> {
    match spec.get::<Value>("project")? {
        Value::Nil | Value::Boolean(false) => Ok(naive_client::MoveProject::Keep),
        Value::Boolean(true) => Ok(naive_client::MoveProject::Directory),
        Value::String(value) => {
            let path = PathBuf::from(value.to_str()?.as_ref());
            if !path.is_absolute() {
                return Err(mlua::Error::runtime("A project needs an absolute path"));
            }
            Ok(naive_client::MoveProject::Path(path))
        }
        _ => Err(mlua::Error::runtime(
            "Expected a boolean or an absolute project path",
        )),
    }
}
/// Lua counts sessions from one.
pub(crate) fn session_id(app: &App, id: usize) -> mlua::Result<SessionId> {
    id.checked_sub(1)
        .and_then(|i| app.sessions().get(i))
        .filter(|session| !session.deleted)
        .map(|session| session.id)
        .ok_or_else(|| mlua::Error::runtime("Unknown session"))
}

pub(super) fn session_error(error: naive_client::SessionError) -> String {
    use naive_client::SessionError::*;
    match error{
 PendingCheckout=>"Prepare the working directory first or use :here".into(),
 DaemonRequired=>"naive.sessions.place is only available in the daemon (current role: client); wrap in naive.on_daemon(...)".into(),
 Other(reason)=>reason,
 }
}
