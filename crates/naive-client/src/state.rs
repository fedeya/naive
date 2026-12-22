//! The complete durable subset of this local client's workspace. No running
//! tasks, command queues, pending approvals or copies of provider messages.
use std::path::PathBuf;

use naive_core::Record;

use super::{Anchor, App, Command, ConversationRef, Effect, ResourceId, SessionId, Settings};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct SavedState {
    /// Deleted sessions leave an empty slot. The index is local to this client.
    /// The store maps it to a durable ID.
    pub sessions: Vec<SavedSession>,
    pub active: Option<usize>,
    pub previous: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SavedSession {
    pub directory: PathBuf,
    /// Absent when the session runs in the project itself.
    pub project: Option<PathBuf>,
    /// The directory is not ready. Until then it names the project.
    pub pending: bool,
    pub title: Option<String>,
    pub draft: String,
    pub conversation: Option<ConversationRef>,
    pub anchor: Option<Anchor>,
    pub anchor_item_id: Option<String>,
    /// Finished turns across every client.
    pub activity: usize,
    pub updated_at: i64,
    pub options: Settings,
    pub backend: Option<String>,
    pub stage: Option<String>,
    pub deleted: bool,
}

/// Several clients can display a session, but only one can write to it. Calls
/// must return immediately because they run inside an update.
pub trait SessionLocks {
    /// Take ownership until this client exits. Return false if another has it.
    fn acquire(&self, session: usize) -> bool;
    fn owned(&self, session: usize) -> bool;
    /// Whether another client owns this session right now.
    fn busy(&self, session: usize) -> bool;
    /// Translate a durable ID to this client's index.
    fn find(&self, key: i64) -> Option<usize>;
    fn bind(&self, session: usize, key: i64);
}

pub(super) const IN_USE: &str = "Active in another Naive window · read only";

impl App {
    pub fn restore(state: SavedState) -> (Self, Command) {
        let mut app = Self::default();
        for record in state.sessions {
            app.add(record);
        }
        let id_at = |index: usize| {
            let session = app.sessions().get(index).filter(|s| !s.deleted);
            session.map(|s| s.id)
        };
        let previous = state.previous.and_then(id_at);
        app.active = state.active.and_then(id_at);
        app.previous = previous;
        if let Some(id) = previous {
            app.visit(id);
        }
        // Another client may have deleted the active one.
        let first = app.active.or_else(|| app.recent());
        let first = first.map_or(Command::NewSession, Command::Focus);
        (app, first)
    }

    fn add(&mut self, record: SavedSession) -> SessionId {
        let id = self.workspace.restore(
            record.directory,
            Record {
                project: record.project,
                pending: record.pending,
                draft: record.draft,
                conversation: record.conversation,
                title: record.title,
                activity: record.activity,
                updated_at: record.updated_at,
                options: record.options,
                backend: record.backend,
                stage: record.stage,
                deleted: record.deleted,
            },
        );
        if let Some(anchor) = record.anchor {
            self.anchors.insert(id, anchor);
            if let Some(item_id) = record.anchor_item_id {
                self.pending_anchor_ids.insert(id, item_id);
            }
        }
        id
    }

    /// Bring in sessions saved by other clients. This client's own sessions,
    /// reading positions and navigation stay as they are.
    pub(super) fn sync(&mut self, rows: Vec<(i64, SavedSession)>) -> bool {
        let Some(locks) = self.locks.take() else {
            return false;
        };
        let mut changed = false;
        for (key, record) in rows {
            if let Some(index) = locks.find(key) {
                let id = self.sessions().get(index).filter(|s| !s.deleted);
                let Some(id) = id.map(|s| s.id).filter(|_| !locks.owned(index)) else {
                    continue;
                };
                if record.deleted {
                    self.forget(id);
                    changed = true;
                } else if self.workspace.sync(
                    id,
                    record.directory,
                    Record {
                        project: record.project,
                        pending: record.pending,
                        draft: record.draft,
                        conversation: record.conversation,
                        title: record.title,
                        activity: record.activity,
                        updated_at: record.updated_at,
                        options: record.options,
                        backend: record.backend,
                        stage: record.stage,
                        deleted: false,
                    },
                ) {
                    self.prune_views(id);
                    changed = true;
                }
            } else {
                let id = self.add(record);
                locks.bind(id.index(), key);
                changed = true;
            }
        }
        self.locks = Some(locks);
        changed
    }

    /// Read turns that another client finished while this session was visible.
    pub(super) fn refresh_history(&mut self) -> Effect {
        self.active
            .filter(|&id| {
                self.workspace.get(id).is_some_and(|s| s.outdated())
                    && !self.offline.contains_key(self.backend(id))
            })
            .and_then(|id| self.workspace.load_history(id))
            .map_or(Effect::None, Effect::Agent)
    }

    /// Only the client that owns a session can edit its draft or start a turn.
    pub(super) fn claim(&mut self, session: SessionId) -> bool {
        let owned = self
            .locks
            .as_ref()
            .is_none_or(|locks| locks.acquire(session.index()));
        if !owned {
            self.notice = Some(IN_USE.into());
        }
        owned
    }

    /// Reloaded turns can hold fewer items than an interrupted live view.
    pub(super) fn prune_views(&mut self, session: SessionId) {
        let Some(session) = self.workspace.get(session) else {
            return;
        };
        let exists = |a: &Anchor| {
            a.item
                .checked_sub(1)
                .and_then(|item| session.turns.get(a.turn)?.items.get(item))
                .is_some_and(|item| item.info.is_tool())
        };
        let turn = |n: &usize| *n < session.turns.len();
        for view in self.panels.views_mut() {
            if view.resource == ResourceId::Conversation(session.id) {
                view.expanded.retain(exists);
                view.block = view.block.filter(|a| {
                    session
                        .turns
                        .get(a.turn)
                        .is_some_and(|t| a.item <= t.items.len())
                });
                view.cursor = view.cursor.filter(turn);
                view.selection = view.selection.filter(turn);
            }
        }
    }

    pub(super) fn resolve_anchor(&mut self, session: SessionId) {
        let id = self.pending_anchor_ids.remove(&session);
        let Some(anchor) = self.anchors.get_mut(&session) else {
            return;
        };
        let old = *anchor;
        if old.item == 0 {
            return;
        }
        let Some(turn) = self
            .workspace
            .get(session)
            .and_then(|s| s.turns.get(old.turn))
        else {
            return;
        };
        let position = match id {
            Some(id) => turn.items.iter().position(|item| item.id == id),
            // Older clients numbered only assistant messages.
            None => turn
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.info.kind == "message")
                .nth(old.item - 1)
                .map(|(index, _)| index),
        };
        if let Some(index) = position {
            anchor.item = index + 1;
        }
        // A split may already have mounted while the history request was in flight.
        for view in self.panels.views_mut() {
            if view.resource == super::ResourceId::Conversation(session) && view.anchor == Some(old)
            {
                view.anchor = Some(*anchor);
            }
        }
    }

    pub fn saved_state(&self) -> SavedState {
        SavedState {
            sessions: self
                .sessions()
                .iter()
                .map(|s| SavedSession {
                    directory: s.directory.clone(),
                    project: s.project.clone(),
                    pending: s.setup.is_some(),
                    title: s.title.clone(),
                    draft: s.draft.clone(),
                    conversation: s.conversation.clone(),
                    activity: s.activity,
                    updated_at: s.updated_at,
                    options: s.options.clone(),
                    backend: s.backend.clone(),
                    stage: s.stage.clone(),
                    deleted: s.deleted,
                    anchor: self.anchor(s.id),
                    anchor_item_id: self.anchor(s.id).and_then(|a| {
                        let index = a.item.checked_sub(1)?;
                        s.turns
                            .get(a.turn)
                            .and_then(|turn| turn.items.get(index))
                            .map(|item| &item.id)
                            .or_else(|| self.pending_anchor_ids.get(&s.id))
                            .cloned()
                    }),
                })
                .collect(),
            active: self.active.map(SessionId::index),
            previous: self.previous.map(SessionId::index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentEvent, Bounds, ItemStatus, Msg, Outcome};
    use naive_core::{HistoricalTurn, ItemInfo, ItemSnapshot};

    #[test]
    fn resolve_legacy_and_id_anchors_after_a_window_has_mounted() {
        for (saved_id, expected) in [(None, 2), (Some("last"), 3), (Some("missing"), 1)] {
            let conversation = ConversationRef {
                provider: "test".into(),
                native_id: "thread".into(),
            };
            let old = Anchor {
                turn: 0,
                item: 1,
                offset: 4,
            };
            let (mut app, first) = App::restore(SavedState {
                sessions: vec![SavedSession {
                    directory: "/work".into(),
                    project: None,
                    pending: false,
                    title: None,
                    draft: String::new(),
                    conversation: Some(conversation.clone()),
                    anchor: Some(old),
                    anchor_item_id: saved_id.map(String::from),
                    activity: 0,
                    updated_at: 0,
                    options: Settings::new(),
                    backend: None,
                    stage: None,
                    deleted: false,
                }],
                active: Some(0),
                previous: None,
            });
            app.dispatch(first);
            let session = app.current().unwrap().id;
            let window = app.mount_conversation(
                session,
                "chat".into(),
                "Chat".into(),
                None,
                Bounds {
                    x: 0,
                    y: 0,
                    width: 80,
                    height: 24,
                },
            )[0]
            .0;
            assert_eq!(app.view_anchor(window, session), Some(old));
            assert_eq!(
                app.saved_state().sessions[0].anchor_item_id.as_deref(),
                saved_id
            );
            let items = [
                ("read", "command"),
                ("reply", "message"),
                ("last", "message"),
            ]
            .into_iter()
            .map(|(id, kind)| ItemSnapshot {
                id: id.into(),
                text: Some("text".into()),
                info: ItemInfo {
                    kind: kind.into(),
                    ..ItemInfo::message(ItemStatus::Completed)
                },
            })
            .collect();
            app.update(Msg::Agent(AgentEvent::History {
                session,
                conversation,
                result: Ok(vec![HistoricalTurn {
                    prompt: "test".into(),
                    items,
                    outcome: Outcome::Completed,
                }]),
            }));
            let resolved = Some(Anchor {
                item: expected,
                ..old
            });
            assert_eq!(app.view_anchor(window, session), resolved);
            let saved = app.saved_state();
            assert_eq!(saved.sessions[0].anchor, resolved);
            assert_eq!(
                saved.sessions[0].anchor_item_id.as_deref(),
                Some(["read", "reply", "last"][expected - 1])
            );
        }
    }
}
