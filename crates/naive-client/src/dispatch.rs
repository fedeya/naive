use super::{
    Action, App, Command, Effect, FloatAction, History, InputAction, InputBuffer, Mode, ResourceId,
    Session, UiEvent,
};

impl App {
    pub fn dispatch(&mut self, command: Command) -> Effect {
        if !matches!(
            command,
            Command::Prefetch(_) | Command::FillHistory { .. } | Command::ScrollTerminal(..)
        ) {
            self.view.notice = None;
        }
        match command {
            Command::EnterTerminal(id) => self.enter_terminal(id),
            Command::ScrollTerminal(id, scroll) => {
                return Effect::Ui(UiEvent::ScrollTerminal(id, scroll));
            }
            Command::Quit => return Effect::Quit,
            Command::Normal
                if self.view.mode == Mode::Terminal
                    || (self.panel() == self.panels.prompt() && self.field_focused()) =>
            {
                self.view.mode = Mode::Normal
            }
            Command::Normal if self.focused_list().is_some() && self.visual_selection() => {
                self.panels.set_anchor(self.panel(), None);
            }
            Command::Normal => {
                self.view.mode = Mode::Normal;
                let owner = self.panels.owner(self.panel());
                let independent = self.panels.window(owner).is_some_and(|view| {
                    matches!(
                        view.resource,
                        ResourceId::Plugin(..) | ResourceId::Terminal(_)
                    )
                });
                if !independent {
                    self.focus_panel(self.panels.transcript());
                }
            }
            Command::FocusPanel(panel) => self.focus_panel(panel),
            Command::ScrollPanel {
                panel,
                step,
                height,
            } => self.panels.scroll(panel, step, height),
            Command::EditField(id) => {
                if self.panels.get(id).is_some_and(|p| p.input().is_some()) {
                    self.focus_panel(id);
                    self.view.mode = Mode::Insert;
                }
            }
            Command::SetField(id, text) => self.panels.edit(id, text),
            Command::ScrollList(panel, step) => {
                if let Some(list) = self.panels.list_mut(panel) {
                    list.wheel = Some(list.wheel.unwrap_or_default().saturating_add(step));
                }
            }
            Command::SelectText(text) if text.trim().is_empty() => {}
            Command::SelectText(text) => return Effect::Ui(UiEvent::Selected(text)),
            Command::SelectDocument(panel, range) => {
                if self.panel_available(panel)
                    && self.view.float.is_none()
                    && self
                        .panels
                        .get(panel)
                        .and_then(|p| p.list())
                        .is_some_and(|list| {
                            list.document == Some(range.generation)
                                && list.wheel.unwrap_or_default() == 0
                        })
                {
                    return Effect::Ui(UiEvent::SelectDocument(panel, range));
                }
            }
            Command::ReaderAction(panel, generation, ticket) => {
                if self.panel() == panel
                    && self.focused_list().is_some_and(|list| {
                        list.document == Some(generation) && list.wheel.unwrap_or_default() == 0
                    })
                {
                    return Effect::Ui(UiEvent::ReaderAction(ticket));
                }
            }
            Command::ListKey(panel, keys, document) => {
                if self.panel() == panel
                    && self.focused_list().is_some_and(|list| {
                        list.document == document
                            && (document.is_none() || list.wheel.unwrap_or_default() == 0)
                    })
                {
                    return Effect::Ui(UiEvent::ListKey(panel, keys));
                }
            }
            Command::Activate(panel, key) => {
                if self
                    .panels
                    .get(panel)
                    .and_then(|p| p.list())
                    .is_none_or(|l| l.document.is_none())
                {
                    self.panels.set_anchor(panel, None);
                }
                return Effect::Ui(UiEvent::Activate(panel, key, None));
            }
            Command::ClickItem(panel, key, column) => {
                if self
                    .panels
                    .get(panel)
                    .and_then(|p| p.list())
                    .is_none_or(|l| l.document.is_none())
                {
                    self.panels.set_anchor(panel, None);
                }
                return Effect::Ui(UiEvent::Activate(panel, Some(key), Some(column)));
            }
            Command::Float(id, action) => {
                let Some(float) = self.view.float.as_mut().filter(|float| float.id == id) else {
                    return Effect::None;
                };
                self.view.opening = None;
                match &action {
                    FloatAction::Close => self.close_float(),
                    FloatAction::Edit { text, mode } => {
                        float.mode = *mode;
                        if float.text == *text {
                            return Effect::None;
                        }
                        float.text.clone_from(text);
                    }
                    _ => {}
                }
                return Effect::Ui(UiEvent::Float(action));
            }
            Command::NewSession => return Effect::Ui(UiEvent::NewSession),
            Command::Callback(id) => return Effect::Ui(UiEvent::Callback(id)),
            Command::ModalError(error) => self.view.notice = Some(error),
            Command::Modal(cmd, text) => return Effect::Ui(UiEvent::Modal(cmd, text)),
            Command::Focus(id) => return self.focus(id),
            Command::FillHistory {
                session,
                revision,
                limit,
            } => {
                if self.current().is_some_and(|s| {
                    s.id == session && s.history_revision == revision && !s.pagination.older_failed
                }) && self.can_read_history(session)
                    && let Some(action) = self.projection.workspace.load_older_page(session, limit)
                {
                    return Effect::Agent(action);
                }
            }
            Command::Prefetch(id) => {
                if self.prefetch_target() == Some(id) {
                    self.view.prefetching = Some(id);
                    return self.load_history(id);
                }
            }
            Command::Alternate => {
                self.view.mode = Mode::Normal;
                if let Some(id) = self.view.previous {
                    return self.focus(id);
                } else {
                    self.view.notice = Some("No previous session".into());
                }
            }
            Command::Insert if self.view.active.is_some() => {
                self.focus_panel(self.panels.prompt());
                self.view.mode = Mode::Insert;
            }
            Command::Insert => return self.dispatch(Command::NewSession),
            Command::ChangeDraft {
                panel,
                session,
                text,
            } => {
                if self.panel() == panel
                    && self.view.active == Some(session)
                    && matches!(self.panels.get(panel).and_then(|p| p.input()), Some(InputBuffer::Draft(bound)) if *bound == session)
                    && self.claim(session)
                {
                    self.projection.workspace.set_draft(session, text);
                    self.view.mode = Mode::Insert;
                }
            }
            Command::SetDraft { session, text } => {
                if self.projection.workspace.get(session).is_none() {
                    self.view.notice = Some("Unknown session".into());
                } else if self.claim(session) {
                    self.projection.workspace.set_draft(session, text);
                }
            }
            Command::Input(id, action) => {
                if self.view.mode == Mode::Insert
                    && self.panel() == id
                    && self.field_focused()
                    && self.view.float.is_none()
                {
                    return Effect::Ui(UiEvent::Input(id, action));
                }
            }
            Command::PassiveFloat(index, action) => {
                if self.view.float.is_none() {
                    return Effect::Ui(UiEvent::PassiveFloat(index, action));
                }
            }
            Command::SetOption {
                session,
                option,
                value,
            } => {
                let offered = self.options(session).iter().any(|(spec, _)| {
                    spec.id == option && spec.choices.iter().any(|c| c.id == value)
                });
                if !offered {
                    self.view.notice = Some("This option is no longer available".into());
                } else if self.claim(session) {
                    self.projection.workspace.set_option(session, option, value);
                    self.record_backend(session, true);
                    if self
                        .projection
                        .workspace
                        .get(session)
                        .is_some_and(|s| s.active_turn().is_some())
                    {
                        self.view.notice = Some("Applies to the next prompt".into());
                    }
                }
            }
            Command::SetBackend {
                session,
                backend,
                remember,
                options,
            } => {
                return self
                    .change_backend(session, backend, remember, options)
                    .unwrap_or(Effect::None);
            }
            Command::Submit if self.field_focused() => {
                return self.dispatch(Command::Input(self.panel(), InputAction::Submit));
            }
            Command::SubmitDraft(id) if Some(id) != self.view.active => {
                self.view.notice = Some("Session changed · draft preserved".into());
            }
            Command::Submit | Command::SubmitDraft(_) => {
                if let Some(error) = self
                    .view
                    .active
                    .and_then(|id| self.catalog_for(id).offline.get(self.backend(id)))
                {
                    self.view.notice = Some(error.clone());
                } else if let Some(id) = self.view.active {
                    if let Some(action) = self.projection.workspace.load_history(id) {
                        self.view.notice = Some("Retrying history load · draft preserved".into());
                        return Effect::Agent(action);
                    }
                    if self
                        .current()
                        .is_some_and(|s| s.pagination.history == History::Loading)
                    {
                        self.view.notice = Some("Loading history · send again when ready".into());
                        return Effect::None;
                    }
                    if self.current().is_some_and(|s| !s.draft.trim().is_empty()) && !self.claim(id)
                    {
                        return Effect::None;
                    }
                    if self.current().is_some_and(|s| s.setup.is_some()) {
                        if self.queue_prompt(id, None) {
                            self.view.pending_terminal = None;
                        }
                        return Effect::None;
                    }
                    let effect = self.send(id);
                    if effect != Effect::None {
                        return effect;
                    }
                    if self.current().and_then(Session::active_turn).is_some() {
                        self.view.notice = Some("Turn in progress · draft preserved".into());
                    }
                }
            }
            Command::Interrupt(run) => {
                if self
                    .projection
                    .workspace
                    .get(run.session)
                    .and_then(Session::active_turn)
                    .is_some_and(|t| t.id == run)
                    && !self.read_only(run.session)
                {
                    self.workspace_mut().request_save();
                    return Effect::Agent(Action::Interrupt(run));
                }
            }
            Command::Respond(response) => {
                let session = response.run.session;
                let visible = self.view.active == Some(session)
                    || self
                        .view
                        .windows
                        .visible
                        .iter()
                        .any(|&id| self.window_session(id).is_some_and(|s| s.id == session));
                if visible
                    && self
                        .capabilities(response.run.session)
                        .is_none_or(|caps| caps.respond)
                    && let Some(action) = self.projection.workspace.respond(response)
                {
                    return Effect::Agent(action);
                }
                self.notify("Request or action is no longer available".into());
            }
            Command::Window(action) => {
                if let Err(reason) = self.window_action(action) {
                    self.view.notice = Some(reason.into());
                }
            }
            Command::Read {
                window,
                session,
                anchor,
            } => {
                self.read_window(window, session, anchor);
                return self.earlier(session, anchor);
            }
        }
        Effect::None
    }
}
