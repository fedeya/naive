//! Sessions own a durable conversation reference. Wire request IDs stay in the adapter.
use crate::{Session, SessionId};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunId {
    pub session: SessionId,
    pub index: usize,
}

/// The provider owns the transcript. This pair identifies it across processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationRef {
    pub provider: String,
    pub native_id: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum History {
    Unloaded,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct HistoricalTurn {
    pub prompt: String,
    pub messages: Vec<(String, String)>,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Submission {
    pub conversation: Option<ConversationRef>,
    pub run: RunId,
    pub directory: PathBuf,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub history: bool,
    pub interrupt: bool,
    pub respond: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    LoadHistory {
        session: SessionId,
        conversation: ConversationRef,
    },
    Submit(Submission),
    Interrupt(RunId),
    Respond(Response),
}

#[derive(Debug, PartialEq, Eq)]
pub enum AgentEvent {
    Turn {
        run: RunId,
        change: Change,
    },
    History {
        session: SessionId,
        conversation: ConversationRef,
        result: Result<Vec<HistoricalTurn>, String>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Started(ConversationRef),
    Delta { item: String, text: String },
    Final { item: String, text: String },
    Requested(Request),
    Resolved(String),
    ResponseFailed { request: String, reason: String },
    Notice(String),
    Finished(Outcome),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub actions: Vec<RequestAction>,
    pub responding: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RequestAction {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub run: RunId,
    pub request: String,
    pub action: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Interrupted,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Sending,
    Running,
    Finished(Outcome),
}

#[derive(Debug)]
pub struct Message {
    pub id: String,
    pub text: String,
    pub revision: u64,
    complete: bool,
}

#[derive(Debug)]
pub struct Turn {
    pub id: RunId,
    pub prompt: String,
    pub status: Status,
    pub messages: Vec<Message>,
    pub requests: Vec<Request>,
    pub notice: Option<String>,
    draft_revision: u64,
}

impl Turn {
    pub fn active(&self) -> bool {
        !matches!(self.status, Status::Finished(_))
    }

    pub(crate) fn historical(id: RunId, source: HistoricalTurn) -> Self {
        Self {
            id,
            prompt: source.prompt,
            status: Status::Finished(source.outcome),
            messages: source
                .messages
                .into_iter()
                .map(|(id, text)| Message {
                    id,
                    text,
                    revision: 1,
                    complete: true,
                })
                .collect(),
            requests: Vec::new(),
            notice: None,
            draft_revision: 0,
        }
    }

    fn write(&mut self, item: String, text: String, complete: bool) {
        if let Some(message) = self.messages.iter_mut().find(|m| m.id == item) {
            if message.complete {
                return;
            }
            if complete {
                message.text = text;
            } else {
                message.text.push_str(&text);
            }
            message.complete = complete;
            message.revision += 1;
        } else {
            self.messages.push(Message {
                id: item,
                text,
                complete,
                revision: 1,
            });
        }
    }
}

impl Action {
    pub fn session(&self) -> SessionId {
        match self {
            Self::LoadHistory { session, .. } => *session,
            Self::Submit(s) => s.run.session,
            Self::Interrupt(run) | Self::Respond(Response { run, .. }) => run.session,
        }
    }
}

impl Session {
    pub fn provider_or<'a>(&'a self, default: &'a str) -> &'a str {
        self.conversation
            .as_ref()
            .map_or(default, |r| r.provider.as_str())
    }

    pub fn latest(&self) -> Option<&Turn> {
        self.turns.last()
    }

    pub fn active_turn(&self) -> Option<&Turn> {
        self.latest().filter(|t| t.active())
    }

    pub(crate) fn submit(&mut self) -> Option<Submission> {
        if self.history != History::Ready
            || self.draft.trim().is_empty()
            || self.active_turn().is_some()
        {
            return None;
        }
        let run = RunId {
            session: self.id,
            index: self.turns.len(),
        };
        self.turns.push(Turn {
            id: run,
            prompt: self.draft.clone(),
            draft_revision: self.draft_revision,
            status: Status::Sending,
            messages: Vec::new(),
            requests: Vec::new(),
            notice: None,
        });
        Some(Submission {
            conversation: self.conversation.clone(),
            run,
            directory: self.directory.clone(),
            text: self.draft.clone(),
        })
    }

    pub(crate) fn apply(&mut self, run: RunId, change: Change) -> bool {
        let Some(turn) = self.turns.last_mut().filter(|t| t.id == run && t.active()) else {
            return false;
        };
        match change {
            Change::Started(reference) if turn.status == Status::Sending => {
                if self.title.is_none() {
                    self.title = crate::title_from_prompt(&turn.prompt);
                }
                self.conversation = Some(reference);
                turn.status = Status::Running;
                if self.draft_revision == turn.draft_revision {
                    self.draft.clear();
                }
            }
            Change::Started(_) => return false,
            Change::Delta { item, text } => turn.write(item, text, false),
            Change::Final { item, text } => turn.write(item, text, true),
            Change::Requested(request) => {
                if !turn.requests.iter().any(|r| r.id == request.id) {
                    turn.requests.push(request);
                }
            }
            Change::Resolved(id) => turn.requests.retain(|r| r.id != id),
            Change::ResponseFailed { request, reason } => {
                let Some(item) = turn
                    .requests
                    .iter_mut()
                    .find(|r| r.id == request && r.responding)
                else {
                    return false;
                };
                item.responding = false;
                turn.notice = Some(reason);
            }
            Change::Notice(message) => turn.notice = Some(message),
            Change::Finished(outcome) => {
                // Authentication or connection errors can also arrive after acknowledgment.
                if matches!(outcome, Outcome::Failed(_))
                    && self.draft_revision == turn.draft_revision
                {
                    self.draft.clone_from(&turn.prompt);
                }
                turn.status = Status::Finished(outcome);
                turn.requests.clear();
                turn.notice = None;
            }
        }
        true
    }
}
