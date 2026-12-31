use super::{App, Command, Effect, Session, SessionId};

pub const UNDO_LIMIT: usize = 100;

pub(super) struct DraftEdits {
    revision: u64,
    before: Vec<String>,
    after: String,
}

impl DraftEdits {
    fn matches(&self, session: &Session) -> bool {
        self.revision == session.draft_revision() && self.after == session.draft
    }
}

impl App {
    /// Keep undo boundaries for plugin edits without treating external replacements as typing.
    pub fn edit_draft(&mut self, session: SessionId, text: String) -> Effect {
        let Some(current) = self.projection.workspace.get(session) else {
            return self.dispatch(Command::SetDraft { session, text });
        };
        let mut before = self.take_draft_edits(current);
        let previous = current.draft.clone();
        let effect = self.dispatch(Command::SetDraft { session, text });
        let Some(current) = self.projection.workspace.get(session) else {
            return effect;
        };
        if current.draft != previous {
            if before.len() == UNDO_LIMIT {
                before.remove(0);
            }
            before.push(previous);
        }
        if !before.is_empty() {
            self.view.draft_edits.get_mut().insert(
                session,
                DraftEdits {
                    revision: current.draft_revision(),
                    before,
                    after: current.draft.clone(),
                },
            );
        }
        effect
    }

    /// Only the editor for this exact revision may consume the pending undo history.
    pub fn take_draft_edits(&self, session: &Session) -> Vec<String> {
        self.view
            .draft_edits
            .borrow_mut()
            .remove(&session.id)
            .filter(|edits| edits.matches(session))
            .map(|edits| edits.before)
            .unwrap_or_default()
    }
}
