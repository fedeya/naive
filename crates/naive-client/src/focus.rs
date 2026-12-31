use super::{
    Anchor, App, Effect, Event, Float, FloatId, InputBuffer, ListState, Mode, PanelId, ResourceId,
    Session, SessionId, SessionStart, WorkspaceCommand, state,
};

impl App {
    pub fn mode(&self) -> Mode {
        self.view.mode
    }

    pub fn visual_selection(&self) -> bool {
        self.focused_list()
            .is_some_and(|list| list.anchor.is_some())
    }

    pub fn focused_list(&self) -> Option<&ListState> {
        self.panels.get(self.panel())?.list.as_ref()
    }

    pub fn panel(&self) -> PanelId {
        self.panels.focused()
    }

    pub fn panel_available(&self, id: PanelId) -> bool {
        let owner = self.panels.owner(id);
        self.panels.get(id).is_some()
            && (self.panels.window(owner).is_none() || self.view.windows.visible.contains(&owner))
    }

    pub(super) fn focus_panel(&mut self, panel: PanelId) {
        if !self.panels.focus(panel) {
            return;
        }
        self.sync_focus(panel);
    }

    pub(super) fn sync_focus(&mut self, panel: PanelId) {
        let owner = self.panels.owner(panel);
        let target = match self.panels.get(panel).and_then(|p| p.input.as_ref()) {
            Some(InputBuffer::Draft(session)) => Some(*session),
            _ => self
                .panels
                .window(owner)
                .and_then(|v| v.resource.session())
                .or_else(|| self.view.windows.group_session(owner)),
        };
        if let Some(id) = target
            && self.view.active != Some(id)
            && self.projection.workspace.get(id).is_some()
        {
            let closing =
                self.commands.is_some() && self.view.active.is_some() && self.current().is_none();
            self.view.active = Some(id);
            self.panels.select_draft(id);
            self.touch_history(id);
            self.visit(id);
            if !closing {
                self.mark_focused_read();
            }
        }
        if owner != panel
            && let Some(view) = self.panels.window_mut(owner)
        {
            view.child = Some(panel);
        }
        self.remember_window(owner);
        self.view.mode = Mode::Normal;
    }

    /// Resolve focus before rendering so a hidden field cannot consume input.
    pub fn reconcile_focus(&mut self, visible: impl Iterator<Item = PanelId>) {
        let visible: Vec<_> = visible.collect();
        let previous = std::mem::take(&mut self.view.windows.visible);
        self.view.windows.visible = visible
            .iter()
            .copied()
            .map(|id| self.panels.owner(id))
            .filter(|&id| self.panels.window(id).is_some())
            .collect();
        self.view.windows.visible.dedup();
        let preferred = self
            .last_conversation_window()
            .filter(|id| self.view.windows.visible.contains(id))
            .or_else(|| {
                self.view.windows.visible.iter().copied().find(|&id| {
                    self.window_session(id)
                        .is_some_and(|s| Some(s.id) == self.view.active)
                })
            });
        self.panels.set_transcript(preferred);
        if let (Some(session), Some(id)) = (self.view.active, preferred) {
            self.view.windows.last.insert(session, id);
        }
        self.restore_focus(&visible, &previous);
        let owner = self.panels.owner(self.panel());
        if !visible.contains(&self.panel()) && self.view.windows.visible.contains(&owner) {
            let saved = self.panels.window(owner).and_then(|view| view.child);
            if let Some(id) = visible
                .iter()
                .copied()
                .filter(|&id| self.panels.owner(id) == owner && self.panels.focusable(id))
                .min_by_key(|&id| {
                    let passive = self.panels.get(id).is_none_or(|panel| {
                        panel.input.is_none() && panel.list.is_none() && !panel.scrollable
                    });
                    (Some(id) != saved, passive)
                })
            {
                self.focus_panel(id);
            }
        }
        if !visible.contains(&self.panel())
            && let Some(id) = visible
                .into_iter()
                .filter(|&id| self.panels.focusable(id))
                .min_by_key(|&id| {
                    (
                        id != self.panels.transcript(),
                        !self.view.windows.visible.contains(&id),
                    )
                })
        {
            self.focus_panel(id);
        }
        if self.view.mode == Mode::Insert
            && self.panel() != self.panels.prompt()
            && !self.field_focused()
        {
            self.view.mode = Mode::Normal;
        }
    }

    pub fn field_focused(&self) -> bool {
        self.panels
            .get(self.panel())
            .is_some_and(|p| p.input.is_some())
    }

    pub fn float(&self) -> Option<&Float> {
        self.view.float.as_ref()
    }

    pub fn anchor(&self, session: SessionId) -> Option<Anchor> {
        self.view.windows.last.get(&session).map_or_else(
            || self.view.anchors.get(&session).copied(),
            |&id| self.view_anchor(id, session),
        )
    }
    pub fn clear_focus(&mut self) {
        self.view.active = None;
    }
    pub fn visible_sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.view
            .windows
            .visible
            .iter()
            .filter_map(|&id| self.window_session(id).map(|s| s.id))
            .chain(self.current().map(|s| s.id))
    }
    pub(super) fn recent(&self) -> Option<SessionId> {
        self.live_sessions()
            .max_by_key(|s| (self.visited(s.id), s.updated_at, s.id.index()))
            .map(|s| s.id)
    }

    /// Return to the last session used, after the active one is gone.
    pub fn focus_recent(&mut self) -> Effect {
        self.recent().map_or(Effect::None, |id| self.focus(id))
    }
    pub fn current(&self) -> Option<&Session> {
        self.projection.workspace.get(self.view.active?)
    }

    /// A second conversation can be mounted alongside the focused one.
    pub fn window_session(&self, id: PanelId) -> Option<&Session> {
        match self.panels.window(id).map(|view| view.resource) {
            Some(ResourceId::Conversation(session)) => self.projection.workspace.get(session),
            Some(_) => None,
            None => self.current(),
        }
    }

    pub fn adjacent_session(&self, step: isize) -> Option<SessionId> {
        let sessions: Vec<_> = self.live_sessions().map(|s| s.id).collect();
        let index = sessions
            .iter()
            .position(|id| Some(*id) == self.view.active)?;
        let offset = step.rem_euclid(sessions.len() as isize) as usize;
        Some(sessions[(index + offset) % sessions.len()])
    }
    pub fn close_float(&mut self) {
        self.view.opening = None;
        self.view.scan = None;
        self.view.float = None;
        self.view.picker_target = None;
    }

    pub fn open_float(&mut self, mut float: Float) {
        self.close_float();
        self.view.floats += 1;
        float.id = FloatId(self.view.floats);
        self.view.float = Some(float);
    }
    pub(crate) fn visit(&mut self, id: SessionId) {
        self.view.visit_serial += 1;
        self.view.visits.insert(id, self.view.visit_serial);
    }

    /// Higher for sessions used more recently. Zero before the first visit.
    pub fn visited(&self, id: SessionId) -> u64 {
        self.view.visits.get(&id).copied().unwrap_or_default()
    }

    pub fn mark_focused_read(&mut self) {
        if let Some(s) = self
            .current()
            .filter(|s| s.advertised.is_none() && s.summary.unread())
        {
            self.record(s.id, |s| WorkspaceCommand::MarkRead {
                session: s.uuid,
                completed_at: s.summary.completed_at,
            });
        }
        self.mark_current_read();
    }

    pub(super) fn mark_current_read(&mut self) {
        if let Some(s) = self.current() {
            self.projection
                .workspace
                .mark_read(s.id, s.summary.completed_at);
        }
    }

    pub(super) fn focus(&mut self, id: SessionId) -> Effect {
        let Some(session) = self.projection.workspace.get(id) else {
            return Effect::None;
        };
        if session.host.is_none() {
            self.view
                .last_focused
                .insert(session.project().to_owned(), id);
        }
        self.remember_capture();
        self.close_float();
        self.panels.select_draft(id);
        if self.view.active != Some(id) {
            let left = self.view.active.replace(id).or(self.view.previous);
            self.view.previous = left.filter(|left| *left != id);
        }
        self.visit(id);
        self.touch_history(id);
        self.mark_focused_read();
        self.view.windows.visible.clear();
        self.view.windows.pending_prompt = false;
        self.panels.set_transcript(None);
        self.focus_panel(self.panels.native_transcript());
        self.view.mode = Mode::Normal;
        self.view.notice = self.reserved(id).then(|| state::IN_USE.into());
        let start = self
            .on_enter
            .as_ref()
            .zip(self.current())
            .map(|(enter, session)| enter(session));
        self.view.pending_terminal = None;
        match start {
            Some(Ok(SessionStart::Terminal(argv))) => {
                if !self.prepare_terminal(id) {
                    return Effect::None;
                }
                self.view.pending_terminal = Some((id, argv));
                self.focus_panel(self.panels.prompt());
                self.view.mode = Mode::Insert;
                self.start_terminal(id)
            }
            Some(Ok(SessionStart::Idle)) => Effect::None,
            Some(Err(error)) => {
                self.notify(error);
                self.connect_agent(id)
            }
            _ => self.connect_agent(id),
        }
    }

    pub(super) fn lifecycle(&mut self, event: Event) {
        self.terminal_revision += 1;
        if let Some(listener) = &self.listener {
            match listener(event) {
                Ok(released) => {
                    for key in released {
                        let _ = self.release_window(&key);
                    }
                }
                Err(error) => self.notify(error),
            }
        }
    }

    pub fn edit_session(&mut self) -> Effect {
        let Some(id) = self.view.active else {
            return Effect::None;
        };
        self.view.pending_terminal = None;
        self.focus_panel(self.panels.prompt());
        self.view.mode = Mode::Insert;
        self.connect_agent(id)
    }
}
