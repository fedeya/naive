//! The complete durable subset of this local client's workspace. No running
//! tasks, command queues, pending approvals or copies of provider messages.
use std::path::PathBuf;

use super::{Anchor, App, Command, ConversationRef, SessionId};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct SavedState {
    /// Sessions are append-only. The index is the durable local session ID.
    pub sessions: Vec<SavedSession>,
    pub active: Option<usize>,
    pub previous: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SavedSession {
    pub directory: PathBuf,
    pub title: Option<String>,
    pub draft: String,
    pub conversation: Option<ConversationRef>,
    pub anchor: Option<Anchor>,
}

impl App {
    pub fn restore(state: SavedState) -> (Self, Command) {
        let mut app = Self::default();
        for record in state.sessions {
            let id = app.workspace.restore(
                record.directory,
                record.draft,
                record.conversation,
                record.title,
            );
            if let Some(anchor) = record.anchor {
                app.anchors.insert(id, anchor);
            }
        }
        let id_at = |index: usize| app.sessions().get(index).map(|s| s.id);
        let previous = state.previous.and_then(id_at);
        app.active = state.active.and_then(id_at);
        app.previous = previous;
        let first = app.active.map_or(Command::NewSession, Command::Focus);
        (app, first)
    }

    pub fn saved_state(&self) -> SavedState {
        SavedState {
            sessions: self
                .sessions()
                .iter()
                .map(|s| SavedSession {
                    directory: s.directory.clone(),
                    title: s.title.clone(),
                    draft: s.draft.clone(),
                    conversation: s.conversation.clone(),
                    anchor: self.anchor(s.id),
                })
                .collect(),
            active: self.active.map(SessionId::index),
            previous: self.previous.map(SessionId::index),
        }
    }
}
