use super::Runtime;
use crate::agent::ToolStep;
use mlua::{Function, Table};
use naive_client::{App, Effect, History, SessionId};
use std::time::{Duration, Instant};

/// Shorter than the timeout of the MCP server, so that the agent gets a reason.
const TOOL_DEADLINE: Duration = Duration::from_secs(48);

pub(super) struct ToolReader {
    run: naive_client::RunId,
    deadline: Instant,
    pub(super) reply: Box<dyn FnOnce(Result<serde_json::Value, String>)>,
}

impl ToolReader {
    pub(super) fn expired(&self, app: &App) -> bool {
        crate::agent::tool_run(app, self.run.session) != Some(self.run)
            || Instant::now() >= self.deadline
    }
}

pub(super) struct ToolWait {
    pub(super) due: Instant,
    done: Function,
    tool: ToolReader,
}

pub(super) struct HistoryLoad {
    tool: Option<ToolReader>,
    session: SessionId,
    done: Function,
    /// For pagination, only a new history page counts as progress.
    older_revision: Option<u64>,
}

impl Runtime {
    /// Answer a tool once its history, child or delay is ready.
    pub fn finish_tool(
        &mut self,
        app: &mut App,
        request: crate::ToolRequest,
        reply: impl FnOnce(Result<serde_json::Value, String>) + 'static,
    ) {
        let tool = ToolReader {
            run: request.run,
            deadline: Instant::now() + TOOL_DEADLINE,
            reply: Box::new(reply),
        };
        self.tool_step(app, request.step, tool);
    }

    fn tool_step(&mut self, app: &mut App, step: ToolStep, tool: ToolReader) {
        match step {
            ToolStep::Search(query, done) => self.queue_search(app, query, done, Some(tool)),
            ToolStep::Relations(query, done) => {
                let find = naive_client::RelationRequest::Find(query);
                self.queue_relations(app, find, done, Some(tool));
            }
            ToolStep::History {
                session,
                older,
                done,
            } => {
                let load = (session, done, older);
                let effect = self.queue_history(app, load, Some(tool), Effect::None);
                self.deferred.push_back(effect);
            }
            ToolStep::Wait { ms, done } => {
                let due = Instant::now() + Duration::from_millis(ms);
                self.waits.push(ToolWait { due, done, tool });
            }
            ToolStep::Child(open) => self.children.push_back((open, tool)),
        }
    }

    /// One finished request at a time, because each can stage an effect.
    pub(super) fn tool_ready(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        self.loaded(app)
            .or_else(|| self.tool_child(app))
            .or_else(|| self.tool_wait(app))
    }

    /// Continue with what a read-only callback staged or returned.
    pub(super) fn continue_tool(
        &mut self,
        app: &mut App,
        pending: mlua::Result<Table>,
        tool: ToolReader,
    ) {
        let result = pending.and_then(|pending| self.read_reply(app, tool.run, pending));
        match result {
            Ok(crate::ToolReply::Later(next)) => self.tool_step(app, next.step, tool),
            Ok(crate::ToolReply::Value(value)) => (tool.reply)(Ok(value)),
            Ok(crate::ToolReply::Program(_)) => unreachable!(),
            Err(error) => (tool.reply)(Err(error.to_string())),
        }
    }

    pub(super) fn wait_due(&self) -> bool {
        let now = Instant::now();
        self.waits.iter().any(|wait| wait.due <= now)
    }

    fn tool_wait(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let now = Instant::now();
        let index = self
            .waits
            .iter()
            .position(|wait| wait.due <= now || wait.tool.expired(app))?;
        let wait = self.waits.remove(index);
        if wait.tool.expired(app) {
            (wait.tool.reply)(Err("The calling turn has ended".into()));
        } else {
            let pending = self.invoke(app, wait.done, true, ());
            self.continue_tool(app, pending, wait.tool);
        }
        Some(Ok(Effect::None))
    }

    /// Create the child inside an update, so that it runs the same events and
    /// saves as one created from the keyboard.
    fn tool_child(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let (open, tool) = self.children.pop_front()?;
        if tool.expired(app) {
            (tool.reply)(Err("The calling turn has ended".into()));
            return Some(Ok(Effect::None));
        }
        let result = self.create_child(app, &open).and_then(|(result, effect)| {
            self.deferred.push_back(effect);
            let pending = self.invoke(app, open.get("done")?, true, result)?;
            self.tool_value(pending)
        });
        (tool.reply)(result.map_err(|error| error.to_string()));
        Some(Ok(Effect::None))
    }
    pub(super) fn queue_history(
        &mut self,
        app: &mut App,
        (session, done, older): (SessionId, Function, Option<usize>),
        tool: Option<ToolReader>,
        effect: Effect,
    ) -> Effect {
        self.loads.push(HistoryLoad {
            session,
            done,
            tool,
            older_revision: older.map(|_| app.sessions()[session.index()].history_revision),
        });
        if effect != Effect::None {
            return effect;
        }
        match older {
            Some(limit) => app.load_older(session, limit),
            None => app.load_history(session),
        }
    }

    /// Resume one history reader at a time. Each callback can request another page.
    fn loaded(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let index = self.loads.iter().position(|load| {
            let session = &app.sessions()[load.session.index()];
            if load
                .tool
                .as_ref()
                .is_some_and(|t| session.deleted || t.expired(app))
            {
                return true;
            }
            if load.older_revision.is_some() {
                !session.pagination.loading_older
            } else {
                session.pagination.history != History::Loading
            }
        })?;
        let mut load = self.loads.remove(index);
        let session = &app.sessions()[load.session.index()];
        let args = load.older_revision.map(|before| {
            (
                session.history_revision != before && !session.pagination.older_failed,
                session.has_older(),
            )
        });
        if let Some(tool) = load
            .tool
            .take_if(|tool| session.deleted || tool.expired(app))
        {
            (tool.reply)(Err("Session history request expired".into()));
            return Some(Ok(Effect::None));
        }
        let pending = match args {
            Some(args) => self.invoke(app, load.done, load.tool.is_some(), args),
            None => self.invoke(app, load.done, load.tool.is_some(), ()),
        };
        let Some(tool) = load.tool else {
            return Some(pending.and_then(|pending| self.apply(app, pending)));
        };
        self.continue_tool(app, pending, tool);
        Some(Ok(Effect::None))
    }
}
