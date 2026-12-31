use super::{App, Effect, History, LiveTurn, Origin, RunId, Session, SessionId, SharedLiveTurn};

impl App {
    fn needs_title(&self, id: SessionId) -> bool {
        self.titles
            && self
                .projection
                .workspace
                .get(id)
                .is_some_and(|s| s.meta.conversation.is_none() && s.meta.title.is_none())
    }

    /// Continue a turn that kept running while no client was attached.
    pub fn adopt(&mut self, id: SessionId, live: LiveTurn) -> Option<RunId> {
        let uuid = self.workspace().get(id)?.uuid;
        let run = self.projection.workspace.adopt(id, live)?;
        if let Some(locks) = &self.locks {
            locks.adopt(uuid);
        }
        Some(run)
    }

    /// Project a daemon turn without claiming the SQLite row or taking this
    /// client's draft. Readdress subsequent agent events to the returned run.
    pub fn observe_turn(&mut self, id: SessionId, live: SharedLiveTurn) -> Option<RunId> {
        live.adopt(&mut self.projection.workspace, id)
    }

    /// Apply a broadcast follow-up to the local run returned by observe_turn.
    /// The daemon already sent it, so no agent effect is dispatched.
    pub fn observe_steer(&mut self, run: RunId, text: String, origin: Option<Origin>) -> bool {
        let workspace = &mut self.projection.workspace;
        if !workspace
            .get(run.session)
            .is_some_and(|s| s.is_latest_run(run))
        {
            return false;
        }
        workspace.steer(run.session, Some(text), origin).is_some()
    }
    /// The active turn available to interrupt through a key or a click.
    pub fn interrupt_target(&self) -> Option<RunId> {
        self.interruptible(self.view.active?)
    }

    /// The active turn of any session, unless its provider cannot stop it.
    pub fn interruptible(&self, id: SessionId) -> Option<RunId> {
        let run = self.projection.workspace.get(id)?.active_turn()?.id;
        self.capabilities(run.session)
            .is_none_or(|c| c.interrupt)
            .then_some(run)
    }
    pub(super) fn send_queued(&mut self, id: SessionId) -> Effect {
        if !self
            .projection
            .workspace
            .get(id)
            .is_some_and(Session::queued)
        {
            return Effect::None;
        }
        if let Some(error) = self.catalog_for(id).offline.get(self.backend(id)) {
            self.view.notice = Some(error.clone());
            self.projection.workspace.restore_queued(id);
            return Effect::None;
        }
        self.send(id)
    }

    /// Send to an existing conversation without focusing it or consuming its draft.
    pub fn follow_up(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if self.projection.workspace.get(id).is_none_or(|s| {
            s.deleted
                || s.meta.conversation.is_none()
                || s.busy()
                || s.pagination.history != History::Ready
        }) || self.catalog_for(id).offline.contains_key(self.backend(id))
            || !self.claim(id)
        {
            return Effect::None;
        }
        let Some(mut submission) = self.projection.workspace.follow_up(id, text, origin) else {
            return Effect::None;
        };
        submission.options = self.settings(id);
        self.submission(submission)
    }

    /// Whether another message can join this session's running turn.
    pub fn steerable(&self, id: SessionId) -> bool {
        self.projection
            .workspace
            .get(id)
            .is_some_and(Session::steerable)
            && self.capabilities(id).is_some_and(|c| c.steer)
            && !self.read_only(id)
    }

    /// Add to a running turn without focusing it or consuming its draft.
    pub fn steer(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if !self.steerable(id) {
            return Effect::None;
        }
        self.projection
            .workspace
            .steer(id, Some(text), origin)
            .map_or(Effect::None, Effect::Agent)
    }
    pub fn submit_shared(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if !self.claim(id) {
            return Effect::None;
        }
        if self.sessions()[id.index()].setup.is_some() {
            if self.sessions()[id.index()].queued() {
                return Effect::None;
            }
            self.projection.workspace.set_draft(id, text);
            self.queue_prompt(id, origin);
            return Effect::None;
        }
        let Some(mut submission) = self.projection.workspace.follow_up(id, text, origin) else {
            return Effect::None;
        };
        if self.needs_title(id) {
            submission.title_seed = naive_core::title_from_prompt(&submission.text);
        }
        submission.options = self.settings(id);
        self.submission(submission)
    }
    pub(super) fn send(&mut self, id: SessionId) -> Effect {
        if self.capabilities(id).is_some_and(|c| c.steer)
            && let Some(action) = self.projection.workspace.steer(id, None, None)
        {
            return Effect::Agent(action);
        }
        let Some(mut submission) = self.projection.workspace.submit(id) else {
            return Effect::None;
        };
        if self.needs_title(id) {
            submission.title_seed = naive_core::title_from_prompt(&submission.text);
        }
        submission.options = self.settings(id);
        self.submission(submission)
    }
}
