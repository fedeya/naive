//! A submission stays local until the before-submit listeners have returned.
use super::Runtime;
use mlua::{Result, Table};
use naive_client::{
    Action, AgentEvent, App, Change, Effect, Msg, Outcome, RunId, Submission, Update,
};

pub(super) struct Pending {
    submit: Submission,
    event: Table,
    state: Table,
}

impl Pending {
    pub(super) fn ready(&self) -> bool {
        self.state.raw_get("done").unwrap_or(false)
    }

    fn finish(mut self, app: &App) -> Result<Option<Submission>> {
        if let Some(error) = self.state.get::<Option<String>>("error")? {
            return Err(mlua::Error::runtime(error));
        }
        if self.event.get::<bool>("cancelled")? {
            return Ok(None);
        }
        let text: String = self.event.get("text")?;
        if text.trim().is_empty() {
            return Err(mlua::Error::runtime("Expected a nonempty prompt"));
        }
        self.submit.text = text;
        if let Some(context) = self.event.get::<Option<String>>("context")?
            && !context.is_empty()
        {
            self.submit.attach_context(&context);
        }
        match self.event.get::<Option<bool>>("resume")? {
            Some(false) => self.submit.conversation = None,
            Some(true) if self.submit.conversation.is_none() => {
                let session = &app.sessions()[self.submit.run.session.index()];
                let segment = session
                    .previous_segment()
                    .ok_or_else(|| mlua::Error::runtime("No previous thread for this agent"))?;
                self.submit.conversation = Some(segment.conversation.clone());
            }
            _ => {}
        }
        Ok(Some(self.submit))
    }
}

impl Runtime {
    pub(super) fn begin_submit(&mut self, app: &mut App, submit: Submission) -> Result<Effect> {
        let session = &app.sessions()[submit.run.session.index()];
        let event = self.lua.create_table()?;
        event.set(
            "session",
            crate::workspace::session_item(&self.lua, app, session, &app.label(session))?,
        )?;
        event.set("text", submit.text.as_str())?;
        let state = self.lua.create_table()?;
        let effect = self.call(app, self.hooks.get("before_submit")?, (&event, &state))?;
        self.submissions.push(Pending {
            submit,
            event,
            state,
        });
        Ok(effect)
    }

    fn cancel_submit(&mut self, app: &mut App, index: usize) {
        let pending = self.submissions.remove(index);
        let result = self
            .hooks
            .get("cancel_submit")
            .and_then(|callback| self.call(app, callback, pending.state));
        if let Err(error) = result {
            app.notify(format!("Lua · {error}"));
        }
    }

    pub fn next_local_completion(&mut self) -> Option<AgentEvent> {
        self.local_completions.pop_front()
    }

    pub(super) fn finish_locally(
        &mut self,
        app: &mut App,
        mut update: Update,
        run: RunId,
        error: Option<mlua::Error>,
    ) -> Update {
        let outcome = match error {
            Some(error) => Outcome::Failed(format!("Lua · {error}")),
            None => Outcome::Interrupted,
        };
        let event = AgentEvent::turn(run, Change::Finished(outcome));
        if self.role == crate::Role::Daemon {
            self.local_completions.push_back(event);
            update.effect = Effect::None;
            return update;
        }
        let finished = self.update(app, Msg::Agent(event));
        update.effect = finished.effect;
        update.redraw |= finished.redraw;
        update.persist |= finished.persist;
        update
    }

    pub(super) fn process_submissions(&mut self, app: &mut App, mut update: Update) -> Update {
        for index in (0..self.submissions.len()).rev() {
            let run = self.submissions[index].submit.run;
            if app.sessions()[run.session.index()]
                .active_turn()
                .is_none_or(|t| t.id != run)
            {
                self.cancel_submit(app, index);
            }
        }
        if let Effect::Agent(Action::Interrupt(run)) = update.effect
            && let Some(index) = self.submissions.iter().position(|p| p.submit.run == run)
        {
            self.cancel_submit(app, index);
            return self.finish_locally(app, update, run, None);
        }
        if update.effect == Effect::None
            && let Some(index) = self.submissions.iter().position(Pending::ready)
        {
            let pending = self.submissions.remove(index);
            let run = pending.submit.run;
            match pending.finish(app) {
                Ok(Some(submit)) => {
                    app.workspace_mut().record_handoff(&submit);
                    update.effect = Effect::Agent(Action::Submit(submit));
                }
                Ok(None) => return self.finish_locally(app, update, run, None),
                Err(error) => return self.finish_locally(app, update, run, Some(error)),
            }
        }
        update
    }
}
