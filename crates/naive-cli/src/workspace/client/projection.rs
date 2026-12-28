use super::*;
use naive_client::{AdvertisedTurn, LastResult, Setup, Summary};
use naive_protocol::SessionStatus as S;

impl Client {
    fn submitting(&self, id: SessionId) -> bool {
        self.pending
            .values()
            .any(|p| matches!(p, Pending::Submit(run) if run.session == id))
    }

    pub(super) fn summary(&mut self, app: &mut App, s: SessionSummary) -> SessionId {
        let summary = Summary {
            completed_at: s.completed_at,
            read_at: if s.unread { 0 } else { s.completed_at },
            result: match s.status {
                S::Completed => Some(LastResult::Completed),
                S::Interrupted => Some(LastResult::Interrupted),
                S::Failed => Some(LastResult::Failed),
                _ => None,
            },
        };
        let record = naive_core::Record {
            draft: self.drafts.remove(&s.uuid).unwrap_or_default(),
            uuid: Some(s.uuid),
            project: s.project.map(|p| p.0),
            pending: matches!(s.status, S::Pending | S::Preparing | S::Queued)
                || s.setup_error.is_some(),
            title: s.title,
            conversation: s.conversation,
            activity: s.activity,
            summary,
            updated_at: s.updated_at,
            options: s.options,
            backend: s.backend,
            stage: s.stage,
            links: s.links,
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
        let advertised = match s.status {
            S::Queued => Some(AdvertisedTurn::Queued),
            S::Sending => Some(AdvertisedTurn::Sending),
            S::Running if s.needs_input => Some(AdvertisedTurn::NeedsInput),
            S::Running => Some(AdvertisedTurn::Running),
            _ => None,
        };
        if advertised.is_none()
            && !self.subscriptions.contains(&s.uuid)
            && app.sessions()[id.index()].active_turn().is_some()
            && !self.submitting(id)
        {
            self.suspend_steer(app, id);
            self.runs.remove(&s.uuid);
            app.workspace_mut().discard_active_turn(id);
        }
        if s.setup_error.is_some() && app.sessions()[id.index()].queued() {
            app.workspace_mut().restore_queued(id);
        }
        let setup = match s.setup_error {
            Some(reason) => Some(Setup::Failed(reason)),
            None if matches!(s.status, S::Preparing | S::Queued) => Some(Setup::Running {
                since: std::time::Instant::now(),
                step: None,
            }),
            None if matches!(s.status, S::Pending) => Some(Setup::Deferred),
            _ => None,
        };
        app.workspace_mut()
            .advertise(id, advertised, setup, s.background);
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
