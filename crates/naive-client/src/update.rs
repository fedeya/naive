use super::{
    AgentEvent, App, Change, Command, Effect, History, Move, MoveProject, Msg, OpenIntent, Session,
    SessionId, TerminalSpec, UiEvent, Update, WorkspaceCommand,
};
use naive_core::Workspace;

impl App {
    pub fn storage_failed(&self) -> bool {
        self.storage_failed
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.view.notice.take()
    }
    pub fn notice(&self) -> Option<&str> {
        if self.storage_failed {
            return Some("SQLite error · changes won't be saved");
        }
        self.view.notice.as_deref()
    }

    pub fn update(&mut self, msg: Msg) -> Update {
        let before = self.save_point();
        let (effect, redraw) = self.apply_message(msg);
        Update {
            effect,
            redraw,
            persist: before != self.save_point(),
        }
    }

    fn apply_message(&mut self, msg: Msg) -> (Effect, bool) {
        let ignore = match &msg {
            Msg::Command(Command::FocusPanel(to)) => {
                *to == self.panel() || !self.panel_available(*to)
            }
            Msg::Command(Command::ScrollPanel { panel, .. }) => self.panels.get(*panel).is_none(),
            _ => false,
        };
        if ignore {
            return (Effect::None, false);
        }
        let effect = match msg {
            Msg::Command(command) => self.dispatch(command),
            Msg::Discovered(id, paths) if self.view.scans.remove(&id).is_some() => {
                Effect::Ui(UiEvent::HostDiscovered(id, paths))
            }
            Msg::Discovered(id, paths) if self.view.scan == Some(id) => {
                self.view.scan = None;
                Effect::Ui(UiEvent::Discovered(paths))
            }
            Msg::HistorySynced(id, result) => {
                if matches!(result, Ok(1..)) {
                    self.workspace_mut().request_save();
                }
                self.workspace_mut().set_syncing(id, false);
                self.refresh_history()
            }
            Msg::Searched(..)
            | Msg::Related(..)
            | Msg::Incomplete(_)
            | Msg::Backfilled(_)
            | Msg::Worker(_)
            | Msg::Wake
            | Msg::Terminal(_) => Effect::None,
            Msg::Timer => Effect::Ui(UiEvent::Timer),
            Msg::Process(id, event) => Effect::Ui(UiEvent::Process(id, event)),
            Msg::Net(id, event) => Effect::Ui(UiEvent::Net(id, event)),
            Msg::Resolved(id, result) => {
                if let Some((session, project)) = self.placing.remove(&id) {
                    match result {
                        Ok(directory) => {
                            self.projection.workspace.place(session, directory, project);
                            if self.view.active == Some(session) && self.awaiting_terminal(session)
                            {
                                self.start_terminal(session)
                            } else {
                                self.send_queued(session)
                            }
                        }
                        Err(reason) => {
                            self.fail_setup(session, reason);
                            Effect::None
                        }
                    }
                } else if let Some(new) = self.launching.remove(&id) {
                    let result = result
                        .map_err(|reason| format!("Could not open directory · {reason}"))
                        .and_then(|directory| self.create_at(directory, new));
                    let (result, effect) = match result {
                        Ok((session, effect)) => (Ok(session), effect),
                        Err(reason) => (Err(reason), Effect::None),
                    };
                    self.launched.push((id, result));
                    effect
                } else if let Some((session, project, followed)) = self.moving.remove(&id) {
                    let result = result.map(|directory| {
                        let target_project = match project {
                            MoveProject::Keep => None,
                            MoveProject::Directory => Some(directory.clone()),
                            MoveProject::Path(path) => Some(path),
                        };
                        let (from, from_root) = self.projection.workspace.relocate(
                            session,
                            directory,
                            target_project.clone(),
                        )?;
                        self.record(session, |s| WorkspaceCommand::MoveSession {
                            session: s.uuid,
                            cwd: s.directory.clone(),
                            project: target_project,
                        });
                        Some(Move {
                            session,
                            from,
                            from_root,
                            followed,
                        })
                    });
                    self.moves.push((id, result));
                    Effect::None
                } else if let Some((_, intent, host)) =
                    self.view.opening.take_if(|(pending, ..)| *pending == id)
                {
                    match (result, intent) {
                        (Ok(cwd), OpenIntent::Terminal(argv, split)) => {
                            return (
                                Effect::Terminal(TerminalSpec { host, cwd, argv }, split),
                                true,
                            );
                        }
                        (Ok(path), OpenIntent::Create(new)) => match self.create_at(path, new) {
                            Ok((_, effect)) => effect,
                            Err(reason) => {
                                self.view.notice = Some(reason);
                                Effect::None
                            }
                        },
                        (Ok(path), OpenIntent::Resume) => match host {
                            Some(host) => Effect::Ui(UiEvent::ProjectResolved(host, path)),
                            None => self.open(path),
                        },
                        (Err(reason), _) => {
                            self.view.notice = Some(format!("Could not open directory · {reason}"));
                            Effect::None
                        }
                    }
                } else {
                    return (Effect::None, false);
                }
            }
            Msg::Agent(event) => {
                let (session, content) = match &event {
                    AgentEvent::Title { .. } => {
                        return (
                            Effect::None,
                            self.titles && self.projection.workspace.apply(event),
                        );
                    }
                    AgentEvent::Directory { .. } | AgentEvent::Signal { .. } => {
                        return (Effect::None, false);
                    }
                    AgentEvent::Background { .. }
                    | AgentEvent::Context { .. }
                    | AgentEvent::Options { .. } => {
                        return (Effect::None, self.projection.workspace.apply(event));
                    }
                    AgentEvent::Turn { run, change, .. } => (
                        run.session,
                        matches!(
                            change,
                            Change::Item(_) | Change::Delta { .. } | Change::Final { .. }
                        ),
                    ),
                    AgentEvent::History { session, .. } => (*session, false),
                };
                let finished = matches!(
                    &event,
                    AgentEvent::Turn {
                        change: Change::Finished(_),
                        ..
                    }
                );
                let failure = match &event {
                    AgentEvent::History { result, .. } => Some(result.as_ref().err().cloned()),
                    _ => None,
                };
                return self
                    .apply_content(session, content, finished, failure, |ws| ws.apply(event));
            }
            Msg::Stored(page) => {
                let failure = page.failed.as_ref().map(|error| match error {
                    naive_core::PageFailure::Read(reason)
                    | naive_core::PageFailure::Unsupported(reason) => reason.clone(),
                });
                return self.apply_content(page.session, false, false, Some(failure), |ws| {
                    ws.apply_stored(page)
                });
            }
            Msg::StorageFailed => {
                self.storage_failed = true;
                self.workspace_mut().set_local_history(false);
                for i in 0..self.sessions().len() {
                    let s = &self.sessions()[i];
                    if s.syncing {
                        let id = s.id;
                        self.workspace_mut().set_syncing(id, false)
                    }
                }
                self.refresh_history()
            }
            Msg::BackendCapabilities(provider, capabilities) => {
                self.projection
                    .local
                    .capabilities
                    .insert(provider, capabilities);
                Effect::None
            }
            Msg::BackendOptions(provider, options) => {
                let unknown = self.option_defaults.get(&provider).and_then(|defaults| {
                    defaults.values.iter().find(|(id, value)| {
                        !naive_core::accepts(&options, id, value)
                            && (!defaults.inherited.contains(*id)
                                || naive_core::offers(&options, id))
                    })
                });
                if let Some((id, _)) = unknown.filter(|(id, _)| !naive_core::offers(&options, id)) {
                    self.view.notice = Some(format!("{provider} has no option \"{id}\""));
                } else if let Some((id, value)) = unknown {
                    self.view.notice = Some(format!("{provider} has no {id} \"{value}\""));
                }
                self.projection.local.options.insert(provider, options);
                Effect::None
            }
            Msg::Disconnected(provider, reason) => {
                self.projection
                    .workspace
                    .disconnected(&provider, &self.default_backend, &reason);
                if self
                    .view
                    .active
                    .is_some_and(|id| self.backend(id) == provider)
                {
                    self.view.notice = Some(reason.clone());
                }
                self.mark_current_read();
                self.projection.local.offline.insert(provider, reason);
                Effect::None
            }
            Msg::Discovered(..) => {
                return (Effect::None, false);
            }
        };
        (effect, true)
    }

    fn apply_content(
        &mut self,
        session: SessionId,
        content: bool,
        finished: bool,
        history: Option<Option<String>>,
        apply: impl FnOnce(&mut Workspace) -> bool,
    ) -> (Effect, bool) {
        let history_event = history.is_some();
        let failure = history.flatten();
        let visible = self.view.float.is_some()
            || self.view.active == Some(session)
            || self
                .view
                .windows
                .visible
                .iter()
                .any(|&id| self.window_session(id).is_some_and(|s| s.id == session));
        let older = self
            .projection
            .workspace
            .get(session)
            .is_some_and(|s| s.pagination.loading_older);
        let before = self
            .projection
            .workspace
            .get(session)
            .map_or(0, |s| s.turns.len());
        let empty = self
            .projection
            .workspace
            .get(session)
            .is_none_or(|s| s.turns.len() == usize::from(s.active_turn().is_some()));
        if history_event {
            if self.view.prefetching == Some(session) {
                self.view.prefetching = None;
            }
            if older
                && self.view.active == Some(session)
                && let Some(reason) = &failure
            {
                self.notify(format!("Could not load older turns · {reason}"))
            }
        }
        let applied = apply(&mut self.projection.workspace);
        if applied
            && history_event
            && let Some(action) = self
                .projection
                .workspace
                .get(session)
                .and_then(Session::remaining_history)
        {
            return (Effect::Agent(action), false);
        }
        let loaded = history_event
            && self.projection.workspace.get(session).is_some_and(|s| {
                s.pagination.history == History::Ready && (!older || !s.pagination.older_failed)
            });
        if applied
            && loaded
            && self.view.active == Some(session)
            && self.current().is_some_and(|s| s.pagination.older_failed)
        {
            self.notify(failure.unwrap_or_else(|| "Some earlier turns are unavailable".into()));
        }
        if applied && self.view.active == Some(session) && (finished || loaded) {
            self.mark_current_read();
        }
        if applied && loaded {
            if older {
                self.prepend_positions(
                    session,
                    self.sessions()[session.index()].turns.len() - before,
                );
            } else if empty {
                self.resolve_anchor(session);
            }
        }
        if applied && (finished || loaded) {
            self.touch_history(session);
        }
        let redraw = applied && (visible || !content);
        let effect = if applied && loaded {
            self.refresh_history()
        } else {
            Effect::None
        };
        (effect, redraw)
    }
    pub fn notify(&mut self, message: String) {
        self.view.notice = Some(message);
    }
}
