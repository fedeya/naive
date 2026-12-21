//! Sessions owned by Naive. Paths are resolved by the host before they reach the workspace.
mod turn;
use std::path::PathBuf;
pub use turn::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(usize);

/// Stable workspace slots, including the conversation before a backend assigns a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceId {
    Conversation(SessionId),
    Draft(SessionId),
    /// A live PTY in this client. A new process always gets a fresh identity.
    Terminal(u64),
}

impl SessionId {
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug)]
pub struct Session {
    pub id: SessionId,
    pub directory: PathBuf,
    pub title: Option<String>,
    pub draft: String,
    // Only user edits advance this counter. An acknowledgment can clear a draft
    // and a later connection failure can restore it until the next edit.
    draft_revision: u64,
    pub turns: Vec<Turn>,
    pub conversation: Option<ConversationRef>,
    pub history: History,
}

impl Session {
    /// Track edits made by action callbacks without cloning or comparing draft text.
    pub fn draft_revision(&self) -> u64 {
        self.draft_revision
    }
}

/// Keep a short, single-line label independent of the current sidebar width.
fn title_from_prompt(prompt: &str) -> Option<String> {
    let title: String = prompt
        .trim_start()
        .chars()
        .take_while(|c| !matches!(c, '\n' | '\r'))
        .take(80)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let title = title.trim_end();
    (!title.is_empty()).then(|| title.to_owned())
}

#[derive(Default)]
pub struct Workspace {
    // Append-only for now. The ID is independent of display order and client focus.
    sessions: Vec<Session>,
}

impl Workspace {
    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn get(&self, id: SessionId) -> Option<&Session> {
        self.sessions.get(id.0)
    }

    /// Open the newest session in this directory, or create its first session.
    pub fn open(&mut self, directory: PathBuf) -> SessionId {
        if let Some(session) = self.sessions.iter().rfind(|s| s.directory == directory) {
            return session.id;
        }
        self.create(directory)
    }

    pub fn create(&mut self, directory: PathBuf) -> SessionId {
        self.restore(directory, String::new(), None, None)
    }

    /// Restore in durable ID order. No directory lookup or agent request here.
    pub fn restore(
        &mut self,
        directory: PathBuf,
        draft: String,
        conversation: Option<ConversationRef>,
        title: Option<String>,
    ) -> SessionId {
        let id = SessionId(self.sessions.len());
        self.sessions.push(Session {
            id,
            directory,
            title,
            draft,
            history: if conversation.is_some() {
                History::Unloaded
            } else {
                History::Ready
            },
            conversation,
            draft_revision: 0,
            turns: Vec::new(),
        });
        id
    }

    pub fn set_draft(&mut self, id: SessionId, text: String) -> Option<()> {
        let session = self.sessions.get_mut(id.0)?;
        session.draft_revision += 1;
        session.draft = text;
        Some(())
    }

    /// A late suggestion must never replace a rename or follow a provider switch.
    pub fn replace_title(
        &mut self,
        id: SessionId,
        conversation: &ConversationRef,
        expected: &str,
        title: String,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(id.0) else {
            return false;
        };
        if session.conversation.as_ref() != Some(conversation)
            || session.title.as_deref() != Some(expected)
            || title == expected
            || title.trim().is_empty()
        {
            return false;
        }
        session.title = Some(title);
        true
    }

    pub fn submit(&mut self, id: SessionId) -> Option<Submission> {
        self.sessions.get_mut(id.0)?.submit()
    }

    /// Reserve a single reply until the provider resolves it or dispatch fails.
    pub fn respond(&mut self, response: Response) -> Option<Action> {
        let turn = self
            .sessions
            .get_mut(response.run.session.0)?
            .turns
            .last_mut()?;
        if turn.id != response.run || !turn.active() {
            return None;
        }
        let request = turn
            .requests
            .iter_mut()
            .find(|r| r.id == response.request)?;
        if request.responding || !request.actions.iter().any(|a| a.id == response.action) {
            return None;
        }
        request.responding = true;
        Some(Action::Respond(response))
    }

    pub fn load_history(&mut self, id: SessionId) -> Option<Action> {
        let session = self.sessions.get_mut(id.0)?;
        if !matches!(session.history, History::Unloaded | History::Failed(_)) {
            return None;
        }
        let conversation = session.conversation.clone()?;
        session.history = History::Loading;
        Some(Action::LoadHistory {
            session: id,
            conversation,
        })
    }

    pub fn apply(&mut self, event: AgentEvent) -> bool {
        match event {
            AgentEvent::Turn { run, change } => self
                .sessions
                .get_mut(run.session.0)
                .is_some_and(|s| s.apply(run, change)),
            AgentEvent::History {
                session,
                conversation,
                result,
            } => {
                let Some(s) = self.sessions.get_mut(session.0) else {
                    return false;
                };
                if s.history != History::Loading || s.conversation.as_ref() != Some(&conversation) {
                    return false;
                }
                match result {
                    Ok(history) => {
                        // Older databases only have a thread reference. Backfill when
                        // that thread is first opened, without reading hidden threads.
                        if s.title.is_none() {
                            s.title = history.iter().find_map(|t| title_from_prompt(&t.prompt));
                        }
                        s.turns = history
                            .into_iter()
                            .enumerate()
                            .map(|(index, turn)| Turn::historical(RunId { session, index }, turn))
                            .collect();
                        s.history = History::Ready;
                    }
                    Err(reason) => s.history = History::Failed(reason),
                }
                true
            }
        }
    }

    pub fn disconnected(&mut self, provider: &str, default: &str, reason: &str) {
        for session in &mut self.sessions {
            if session.provider_or(default) != provider {
                continue;
            }
            if session.history == History::Loading {
                session.history = History::Failed(reason.into());
            }
            if let Some(run) = session.active_turn().map(|t| t.id) {
                session.apply(run, Change::Finished(Outcome::Failed(reason.into())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_identify_projects_even_when_names_match() {
        let mut workspace = Workspace::default();
        let first = workspace.open("/a/app".into());
        let other = workspace.open("/b/app".into());
        assert_ne!(first, other);
        workspace.set_draft(first, "hello".into()).unwrap();
        assert_eq!(workspace.open("/a/app".into()), first);
        assert_eq!(workspace.sessions().len(), 2);
        assert_eq!(workspace.get(first).unwrap().draft, "hello");
        assert!(workspace.get(other).unwrap().draft.is_empty());
    }
}
