use super::*;
use std::collections::BTreeMap;

/// Ordered client intents. Session slots are local, only UUIDs address daemon state.
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceCommand {
    CreateSession {
        uuid: Uuid,
        cwd: PathBuf,
        project: Option<PathBuf>,
        parent_uuid: Option<Uuid>,
        stage: Option<String>,
        backend: Option<String>,
        options: Settings,
        title: Option<String>,
        links: BTreeMap<String, String>,
        prepare: bool,
        conversation: Option<ConversationRef>,
    },
    PrepareCheckout {
        session: Uuid,
    },
    DeleteSession {
        session: Uuid,
    },
    SetTitle {
        session: Uuid,
        title: Option<String>,
    },
    PromoteSession {
        session: Uuid,
    },
    SetStage {
        session: Uuid,
        stage: Option<String>,
    },
    SetBackend {
        session: Uuid,
        backend: String,
        options: Settings,
        remember: bool,
    },
    MoveSession {
        session: Uuid,
        cwd: PathBuf,
    },
    SetLink {
        session: Uuid,
        key: String,
        value: Option<String>,
    },
    MarkRead {
        session: Uuid,
        completed_at: i64,
    },
    Submit {
        session: Uuid,
        run: RunId,
        text: String,
        origin: Option<Origin>,
    },
}

impl App {
    pub fn record_workspace_commands(&mut self, enabled: bool) {
        if enabled {
            self.commands.get_or_insert_default();
        } else {
            self.commands = None;
        }
    }

    pub fn take_workspace_commands(&mut self) -> Vec<WorkspaceCommand> {
        self.commands
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub(super) fn record(
        &mut self,
        id: SessionId,
        command: impl FnOnce(&Session) -> WorkspaceCommand,
    ) {
        if let Some(commands) = &mut self.commands
            && let Some(s) = self.projection.workspace.get(id)
        {
            commands.push(command(s));
        }
    }

    pub(super) fn record_creation(&mut self, id: SessionId) {
        let Some(commands) = &mut self.commands else {
            return;
        };
        let sessions = self.projection.workspace.sessions();
        let s = &sessions[id.index()];
        commands.push(WorkspaceCommand::CreateSession {
            uuid: s.uuid,
            cwd: s.directory.clone(),
            project: s.project.clone(),
            parent_uuid: s.parent.map(|parent| sessions[parent.index()].uuid),
            stage: s.stage.clone(),
            backend: s.backend.clone(),
            options: s.options.clone(),
            title: s.title.clone(),
            links: s.links.clone(),
            prepare: s.setup.is_some(),
            conversation: s.conversation.clone(),
        });
    }

    pub(super) fn record_backend(&mut self, id: SessionId, remember: bool) {
        let default = &self.default_backend;
        if let Some(commands) = &mut self.commands
            && let Some(s) = self.projection.workspace.get(id)
        {
            commands.push(WorkspaceCommand::SetBackend {
                session: s.uuid,
                backend: s.provider_or(default).to_owned(),
                options: s.options.clone(),
                remember,
            });
        }
    }

    pub(super) fn prepare_checkout(&mut self, id: SessionId) {
        if self.commands.is_some() && self.begin_setup(id) {
            self.record(id, |s| WorkspaceCommand::PrepareCheckout {
                session: s.uuid,
            });
        }
    }

    pub(super) fn queue_prompt(&mut self, id: SessionId, origin: Option<Origin>) -> bool {
        let first = self.commands.is_some() && self.sessions()[id.index()].turns.is_empty();
        let notify = self.projection.workspace.queue(id);
        if first && let Some(turn) = self.sessions()[id.index()].latest() {
            let run = turn.id;
            let text = turn.prompt.clone();
            self.record(id, |s| WorkspaceCommand::Submit {
                session: s.uuid,
                run,
                text,
                origin,
            });
        }
        if notify {
            self.setup_events.push(SetupEvent::Submitted(id));
        }
        notify
    }

    pub(super) fn submission(&mut self, submission: Submission) -> Effect {
        self.record(submission.run.session, |s| WorkspaceCommand::Submit {
            session: s.uuid,
            run: submission.run,
            text: submission.text.clone(),
            origin: submission.origin.clone(),
        });
        Effect::Agent(Action::Submit(submission))
    }
}

#[cfg(test)]
mod tests;
