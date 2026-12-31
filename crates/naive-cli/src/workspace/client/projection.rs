use super::*;
use naive_client::Setup;

impl Client {
    fn submitting(&self, id: SessionId) -> bool {
        self.pending
            .values()
            .any(|p| matches!(p, Pending::Submit(run) if run.session == id))
    }

    pub(super) fn summary(&mut self, app: &mut App, s: SessionSummary) -> SessionId {
        let record = naive_core::Record {
            draft: self.drafts.remove(&s.uuid).unwrap_or_default(),
            uuid: Some(s.uuid),
            meta: s.meta,
            pending: s.setup.is_some(),
            activity: s.activity,
            summary: s.summary,
            updated_at: s.updated_at,
            parent: s
                .parent_uuid
                .and_then(|uuid| app.session_by_uuid(uuid))
                .filter(|id| app.sessions()[id.index()].host == self.host),
            context: s.context,
            ..naive_core::Record::new()
        };
        let id = if let Some(id) = app.session_by_uuid(s.uuid) {
            app.workspace_mut().project(id, s.cwd.0, record);
            id
        } else {
            app.workspace_mut()
                .restore_on_host(self.host.clone(), s.cwd.0, record)
        };
        let advertised = s.active_turn;
        if advertised.is_none()
            && !self.subscriptions.contains(&s.uuid)
            && app.sessions()[id.index()].active_turn().is_some()
            && !self.submitting(id)
        {
            self.suspend_steer(app, id);
            self.runs.remove(&s.uuid);
            app.workspace_mut().discard_active_turn(id);
        }
        if matches!(s.setup, Some(Setup::Failed(_))) && app.sessions()[id.index()].queued() {
            app.workspace_mut().restore_queued(id);
        }
        app.workspace_mut()
            .advertise(id, advertised, s.setup, s.background);
        id
    }

    pub(super) fn snapshot(&mut self, app: &mut App, snapshot: SessionSnapshot) {
        let uuid = snapshot.session;
        let Some(id) = app.session_by_uuid(uuid) else {
            return;
        };
        let s = &app.sessions()[id.index()];
        if self.submitting(id) {
            if snapshot.live.is_none() && snapshot.queued_prompt.is_none() {
                return;
            }
            self.withdraw_pending(app, id);
        } else if s.queued()
            && let Some(prompt) = &snapshot.queued_prompt
            && s.latest().is_some_and(|turn| turn.prompt == *prompt)
        {
            return;
        }
        self.suspend_steer(app, id);
        self.runs.remove(&uuid);
        app.workspace_mut().replace_turns(
            id,
            snapshot.turns.into_iter().map(|turn| turn.into_turn(id)),
            snapshot.has_older,
        );
        if let Some(text) = snapshot.queued_prompt {
            app.workspace_mut().observe_queue(id, text);
        }
        if let Some(live) = snapshot.live {
            self.runs.insert(uuid, live.live().run().index);
            app.observe_turn(id, *live);
        }
    }
}
