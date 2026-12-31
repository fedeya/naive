use super::{Action, Anchor, App, ConversationRef, Effect, History, ResourceId, SessionId};

impl App {
    /// A live snapshot can replace only the history of a single writable thread.
    pub fn focus_live(&mut self, id: SessionId) -> Effect {
        self.resume_thread(id, self.view.active != Some(id))
    }

    pub fn history_unsupported(&self, provider: &str) -> bool {
        self.projection
            .local
            .capabilities
            .get(provider)
            .is_some_and(|c| !c.history)
    }

    pub fn history_available(&self, provider: &str) -> Result<(), String> {
        let catalog = &self.projection.local;
        if let Some(reason) = catalog.offline.get(provider) {
            return Err(reason.clone());
        }
        if self.history_unsupported(provider) {
            return Err(format!("{provider} does not support history"));
        }
        Ok(())
    }

    pub fn sync_target(&self, id: SessionId) -> Result<&ConversationRef, String> {
        let s = self.workspace().get(id).ok_or("Unknown session")?;
        if s.host.is_some() {
            return Err("Sync is only available for local sessions".into());
        }
        if s.busy()
            || s.queued()
            || s.pagination.loading_older
            || s.pagination.history == History::Loading
        {
            return Err("Session is busy".into());
        }
        let conversation = s
            .meta
            .conversation
            .as_ref()
            .filter(|c| !c.native_id.is_empty())
            .ok_or("Session has no saved conversation")?;
        if self.storage_failed() {
            return Err("Local history storage is unavailable".into());
        }
        if self.read_only(id) {
            return Err("Session is read-only in this window".into());
        }
        self.history_available(&conversation.provider)?;
        Ok(conversation)
    }

    pub fn begin_sync(&mut self, id: SessionId) -> Result<ConversationRef, String> {
        let conversation = self.sync_target(id)?.clone();
        if !self.claim(id) {
            return Err("Session is read-only in this window".into());
        }
        self.workspace_mut().set_syncing(id, true);
        Ok(conversation)
    }

    pub fn follow_history(&mut self, id: SessionId) -> Effect {
        self.resume_thread(id, false)
    }

    fn resume_thread(&mut self, id: SessionId, focus: bool) -> Effect {
        let Some(s) = self.projection.workspace.get(id) else {
            return Effect::None;
        };
        if s.busy()
            || s.queued()
            || !s.previous_conversations.is_empty()
            || s.meta
                .conversation
                .as_ref()
                .is_none_or(|r| r.provider != self.backend(id))
            || self.catalog_for(id).offline.contains_key(self.backend(id))
        {
            return if focus { self.focus(id) } else { Effect::None };
        }
        if self.capabilities(id).is_some_and(|c| !c.history) {
            let reason = format!("{} does not support history", self.backend(id));
            let effect = if focus { self.focus(id) } else { Effect::None };
            self.notify(reason);
            return effect;
        }
        if !self.claim(id) {
            return if focus { self.focus(id) } else { Effect::None };
        }
        self.projection.workspace.unload_history(id, false);
        let mut effect = if focus {
            self.focus(id)
        } else {
            self.projection
                .workspace
                .load_history(id)
                .map_or(Effect::None, Effect::Agent)
        };
        if let Effect::Agent(Action::LoadHistory { follow, .. }) = &mut effect {
            *follow = true;
        }
        effect
    }
    pub fn load_older(&mut self, id: SessionId, limit: usize) -> Effect {
        self.projection
            .workspace
            .load_older_page(id, limit)
            .map_or(Effect::None, Effect::Agent)
    }
    /// The session to preload. A dialog has its own, dropped when it closes.
    pub fn set_prefetch(&mut self, session: Option<SessionId>) {
        if self.view.float.is_some() {
            self.view.picker_target = session;
        } else {
            self.view.prefetch = session;
        }
    }

    pub fn prefetching(&self) -> Option<SessionId> {
        self.view.prefetching
    }

    pub fn cancel_prefetch(&mut self, id: SessionId) {
        if self.view.prefetching == Some(id) {
            self.view.prefetching = None;
        }
        self.projection.workspace.cancel_history(id);
    }

    pub fn prefetch_candidate(&self) -> Option<SessionId> {
        if self.view.float.is_some() {
            self.view.picker_target
        } else {
            self.view.prefetch
        }
    }

    pub(super) fn can_read_history(&self, id: SessionId) -> bool {
        (self.locks.is_some() && self.workspace().get(id).is_some_and(|s| s.host.is_none()))
            || !self.catalog_for(id).offline.contains_key(self.backend(id))
    }

    pub fn prefetch_target(&self) -> Option<SessionId> {
        let id = self.prefetch_candidate()?;
        let s = self.projection.workspace.get(id)?;
        (self.view.active != Some(id)
            && s.outdated()
            && self.can_read_history(id)
            && !self
                .view
                .prefetching
                .and_then(|id| self.projection.workspace.get(id))
                .is_some_and(|s| s.pagination.history == History::Loading))
        .then_some(id)
    }

    /// Keep recent conversations hot. Live sessions and the one on screen are pinned.
    pub(super) fn touch_history(&mut self, id: SessionId) {
        const CAPACITY: usize = 8;
        self.view.history_cache.retain(|&key| key != id);
        self.view.history_cache.push(id);
        while self.view.history_cache.len() > CAPACITY {
            let Some(i) = self.view.history_cache.iter().position(|&key| {
                key != id
                    && Some(key) != self.view.active
                    && !self
                        .view
                        .windows
                        .visible
                        .iter()
                        .any(|&id| self.window_session(id).is_some_and(|s| s.id == key))
                    && self.projection.workspace.get(key).is_none_or(|s| {
                        !s.busy()
                            && !s.pagination.loading_older
                            && s.pagination.history != History::Loading
                    })
            }) else {
                break;
            };
            let key = self.view.history_cache.remove(i);
            let anchor = self.anchor(key);
            let item = anchor
                .and_then(|a| {
                    self.projection
                        .workspace
                        .get(key)?
                        .turns
                        .get(a.turn)?
                        .items
                        .get(a.item.checked_sub(1)?)
                })
                .map(|i| i.id.clone());
            let positioned = anchor.is_some()
                || self
                    .panels
                    .views_mut()
                    .any(|v| v.resource == ResourceId::Conversation(key) && v.anchor.is_some());
            if self.projection.workspace.unload_history(key, positioned)
                && let Some(item) = item
            {
                self.view.pending_anchor_ids.insert(key, item);
            }
        }
    }

    pub(super) fn earlier(&mut self, id: SessionId, anchor: Option<Anchor>) -> Effect {
        if self.view.active == Some(id)
            && anchor.is_some_and(|a| a.turn < 3)
            && self.can_read_history(id)
            && let Some(action) = self.projection.workspace.load_older(id)
        {
            return Effect::Agent(action);
        }
        Effect::None
    }

    /// Read a conversation without focusing its session.
    pub fn load_history(&mut self, id: SessionId) -> Effect {
        if !self.can_read_history(id) {
            return Effect::None;
        }
        self.projection
            .workspace
            .load_recent(id, 4)
            .map_or(Effect::None, Effect::Agent)
    }
}
