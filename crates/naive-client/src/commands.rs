use super::*;

#[derive(Default)]
pub(super) enum Role {
    #[default]
    Local,
    Client(Vec<WorkspaceCommand>),
}

impl App {
    pub fn record_workspace_commands(&mut self, enabled: bool) {
        if !enabled {
            self.role = Role::Local;
        } else if !self.is_client() {
            self.role = Role::Client(Vec::new());
        }
    }

    pub(super) fn is_client(&self) -> bool {
        matches!(self.role, Role::Client(_))
    }

    pub fn take_workspace_commands(&mut self) -> Vec<WorkspaceCommand> {
        match &mut self.role {
            Role::Local => vec![],
            Role::Client(out) => std::mem::take(out),
        }
    }

    pub(super) fn record(
        &mut self,
        id: SessionId,
        command: impl FnOnce(&Session) -> WorkspaceCommand,
    ) {
        if let Role::Client(commands) = &mut self.role
            && let Some(s) = self.projection.workspace.get(id)
        {
            commands.push(command(s));
        }
    }

    pub(super) fn record_creation(&mut self, id: SessionId) {
        let Role::Client(commands) = &mut self.role else {
            return;
        };
        let sessions = self.projection.workspace.sessions();
        let Some(s) = sessions.get(id.index()) else {
            return;
        };
        commands.push(WorkspaceCommand::CreateSession {
            host: s.host.clone(),
            uuid: s.uuid,
            cwd: s.directory.clone(),
            parent_uuid: s
                .parent
                .and_then(|parent| sessions.get(parent.index()))
                .map(|parent| parent.uuid),
            meta: Box::new(s.meta.clone()),
            prepare: s.setup.is_some(),
        });
    }

    pub(super) fn record_backend(&mut self, id: SessionId, remember: bool) {
        if !self.is_client() {
            return;
        }
        let backend = self.backend(id).to_owned();
        if let Role::Client(commands) = &mut self.role
            && let Some(s) = self.projection.workspace.get(id)
        {
            commands.push(WorkspaceCommand::SetBackend {
                session: s.uuid,
                backend,
                options: s.meta.options.clone(),
                remember,
            });
        }
    }

    pub(super) fn prepare_terminal(&mut self, id: SessionId) -> bool {
        let Some(s) = self.sessions().get(id.index()) else {
            return false;
        };
        if !self.is_client() || s.setup.is_none() {
            return true;
        }
        if s.queued() || !s.draft.trim().is_empty() || matches!(s.setup, Some(Setup::Failed(_))) {
            return false;
        }
        if self.begin_setup(id) {
            self.record(id, |s| WorkspaceCommand::PrepareCheckout {
                session: s.uuid,
            });
        }
        true
    }

    pub(super) fn queue_prompt(&mut self, id: SessionId, origin: Option<Origin>) -> bool {
        let first = self.is_client()
            && self
                .sessions()
                .get(id.index())
                .is_some_and(|s| s.turns.is_empty());
        let notify = self.projection.workspace.queue(id);
        if first && let Some(turn) = self.sessions().get(id.index()).and_then(Session::latest) {
            let run = turn.id;
            let text = turn.prompt.clone();
            self.record(id, |s| WorkspaceCommand::Submit {
                session: s.uuid,
                run: Some(run),
                text,
                origin,
            });
            if self.awaiting_terminal(id) {
                self.view.pending_terminal = None;
            }
        }
        if notify {
            self.setup_events.push(SetupEvent::Submitted(id));
        }
        notify
    }

    pub(super) fn submission(&mut self, submission: Submission) -> Effect {
        self.record(submission.run.session, |s| WorkspaceCommand::Submit {
            session: s.uuid,
            run: Some(submission.run),
            text: submission.text.clone(),
            origin: submission.origin.clone(),
        });
        Effect::Agent(Action::Submit(submission))
    }
}

#[cfg(test)]
mod tests;
