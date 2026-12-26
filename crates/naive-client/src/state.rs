//! The complete durable subset of this local client's workspace. No running
//! tasks, command queues, pending approvals or copies of provider messages.
use std::path::PathBuf;

use naive_core::{Record, Segment, Uuid};

use super::{
    Anchor, App, Command, ContextWindow, ConversationRef, Effect, ResourceId, SessionId, Settings,
};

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
    pub uuid: Uuid,
    pub parent_uuid: Option<Uuid>,
    pub directory: PathBuf,
    /// Absent when the session runs in the project itself.
    pub project: Option<PathBuf>,
    /// The directory is not ready. Until then it names the project.
    pub pending: bool,
    pub title: Option<String>,
    pub draft: String,
    pub conversation: Option<ConversationRef>,
    pub previous_conversations: Vec<Segment>,
    pub provider_options: std::collections::BTreeMap<String, Settings>,
    pub anchor: Option<Anchor>,
    pub anchor_item_id: Option<String>,
    /// Finished turns across every client.
    pub activity: usize,
    pub summary: super::Summary,
    pub anchor_window: Option<usize>,
    pub updated_at: i64,
    pub options: Settings,
    pub backend: Option<String>,
    pub stage: Option<String>,
    pub links: std::collections::BTreeMap<String, String>,
    pub context: Option<ContextWindow>,
    pub deleted: bool,
}

/// Several clients can display a session, but only one can write to it. Calls
/// must return immediately because they run inside an update.
pub trait SessionLocks {
    /// A host still has a turn for this session, even between workspaces.
    fn reserved(&self, uuid: Uuid) -> bool;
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
        app.view.active = state.active.and_then(id_at);
        app.view.previous = previous;
        if let Some(id) = previous {
            app.visit(id);
        }
        // Another client may have deleted the active one.
        let first = app.view.active.or_else(|| app.recent());
        let first = first.map_or(Command::NewSession, Command::Focus);
        (app, first)
    }

    pub fn session_by_uuid(&self, uuid: Uuid) -> Option<SessionId> {
        self.live_sessions().find(|s| s.uuid == uuid).map(|s| s.id)
    }

    fn add(&mut self, record: SavedSession) -> SessionId {
        let parent = record
            .parent_uuid
            .and_then(|uuid| self.session_by_uuid(uuid));
        let id = self.projection.workspace.restore(
            record.directory,
            Record {
                uuid: Some(record.uuid),
                project: record.project,
                pending: record.pending,
                draft: record.draft,
                conversation: record.conversation,
                previous_conversations: record.previous_conversations,
                provider_options: record.provider_options,
                title: record.title,
                activity: record.activity,
                summary: record.summary,
                updated_at: record.updated_at,
                options: record.options,
                backend: record.backend,
                parent,
                stage: record.stage,
                links: record.links,
                context: record.context,
                deleted: record.deleted,
            },
        );
        if let Some(anchor) = record.anchor {
            self.projection
                .workspace
                .restore_window(id, record.anchor_window.unwrap_or_default());
            self.view.anchors.insert(id, anchor);
            if let Some(item_id) = record.anchor_item_id {
                self.view.pending_anchor_ids.insert(id, item_id);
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
                let Some(s) = self.sessions().get(index).filter(|s| !s.deleted) else {
                    continue;
                };
                let id = s.id;
                if locks.owned(index) {
                    // A read-only viewer can acknowledge our latest result.
                    if record.summary.read_at > s.summary.read_at {
                        self.projection
                            .workspace
                            .mark_read(id, record.summary.read_at);
                        changed = true;
                    }
                    continue;
                }
                if record.deleted {
                    self.forget(id);
                    changed = true;
                } else if self.projection.workspace.sync(
                    id,
                    record.directory,
                    Record {
                        project: record.project,
                        pending: record.pending,
                        draft: record.draft,
                        conversation: record.conversation,
                        previous_conversations: record.previous_conversations,
                        provider_options: record.provider_options,
                        title: record.title,
                        activity: record.activity,
                        summary: record.summary,
                        updated_at: record.updated_at,
                        options: record.options,
                        backend: record.backend,
                        uuid: Some(record.uuid),
                        parent: record
                            .parent_uuid
                            .and_then(|uuid| self.session_by_uuid(uuid)),
                        stage: record.stage,
                        links: record.links,
                        context: record.context,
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
        self.view
            .active
            .filter(|&id| {
                self.projection
                    .workspace
                    .get(id)
                    .is_some_and(|s| s.outdated())
                    && !self.projection.offline.contains_key(self.backend(id))
            })
            .and_then(|id| self.projection.workspace.load_history(id))
            .map_or(Effect::None, Effect::Agent)
    }

    /// Only the client that owns a session can edit its draft or start a turn.
    pub(super) fn reserved(&self, id: SessionId) -> bool {
        self.locks.as_ref().is_some_and(|locks| {
            !locks.owned(id.index())
                && self
                    .projection
                    .workspace
                    .get(id)
                    .is_some_and(|s| locks.reserved(s.uuid))
        })
    }

    pub(super) fn claim(&mut self, session: SessionId) -> bool {
        if self.reserved(session) {
            self.view.notice = Some(IN_USE.into());
            return false;
        }
        self.claim_row(session)
    }

    pub(super) fn claim_row(&mut self, session: SessionId) -> bool {
        let owned = self
            .locks
            .as_ref()
            .is_none_or(|locks| locks.acquire(session.index()));
        if !owned {
            self.view.notice = Some(IN_USE.into());
        }
        owned
    }

    /// Reloaded turns can hold fewer items than an interrupted live view.
    pub(super) fn prune_views(&mut self, session: SessionId) {
        let Some(session) = self.projection.workspace.get(session) else {
            return;
        };
        let exists = |a: &Anchor| {
            if a.is_display() {
                return a.turn < session.turns.len();
            }
            a.item
                .checked_sub(1)
                .and_then(|item| session.turns.get(a.turn)?.items.get(item))
                .is_some_and(|item| item.is_foldable())
        };
        let turn = |n: &usize| *n < session.turns.len();
        for view in self.panels.views_mut() {
            if view.resource == ResourceId::Conversation(session.id) {
                view.expanded.retain(exists);
                view.block = view.block.filter(|a| {
                    session
                        .turns
                        .get(a.turn)
                        .is_some_and(|t| a.is_display() || a.item <= t.items.len())
                });
                view.cursor = view.cursor.filter(turn);
                view.selection = view.selection.filter(turn);
            }
        }
    }

    // Prepending a page shifts all positions, including independent split views.
    pub(super) fn prepend_positions(&mut self, session: SessionId, count: usize) {
        let shift = |a: Anchor| Anchor {
            turn: a.turn + count,
            ..a
        };
        if let Some(a) = self.view.anchors.get_mut(&session) {
            *a = shift(*a);
        }
        for view in self.panels.views_mut() {
            if view.resource == ResourceId::Conversation(session) {
                view.anchor = view.anchor.map(shift);
                view.block = view.block.map(shift);
                view.expanded = view.expanded.iter().copied().map(shift).collect();
                view.cursor = view.cursor.map(|i| i + count);
                view.selection = view.selection.map(|i| i + count);
            }
        }
    }

    pub(super) fn resolve_anchor(&mut self, session: SessionId) {
        let id = self.view.pending_anchor_ids.remove(&session);
        let Some(anchor) = self.view.anchors.get_mut(&session) else {
            return;
        };
        let old = *anchor;
        if old.item == 0 || old.is_display() {
            return;
        }
        let Some(turn) = self
            .projection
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
        // Focus indices refer to the compacted local list, not workspace slots.
        let saved_index = |id| {
            self.sessions()
                .iter()
                .filter(|s| s.host.is_none())
                .position(|s| s.id == id)
        };
        SavedState {
            sessions: self
                .sessions()
                .iter()
                .filter(|s| s.host.is_none())
                .map(|s| SavedSession {
                    directory: s.directory.clone(),
                    project: s.project.clone(),
                    pending: s.setup.is_some(),
                    title: s.title.clone(),
                    draft: s.draft_for_save(),
                    conversation: s.conversation.clone(),
                    previous_conversations: s.previous_conversations.clone(),
                    provider_options: s.provider_options.clone(),
                    activity: s.activity,
                    summary: s.summary,
                    anchor_window: self.anchor(s.id).and_then(|_| {
                        if s.has_older() {
                            Some(s.turns.len())
                        } else {
                            s.restore_limit.filter(|&n| n > 0)
                        }
                    }),
                    updated_at: s.updated_at,
                    options: s.options.clone(),
                    backend: s.backend.clone(),
                    uuid: s.uuid,
                    parent_uuid: s
                        .parent
                        .map(|id| &self.sessions()[id.index()])
                        .filter(|parent| parent.host.is_none())
                        .map(|parent| parent.uuid),
                    stage: s.stage.clone(),
                    links: s.links.clone(),
                    context: s.context,
                    deleted: s.deleted,
                    anchor: self.anchor(s.id),
                    anchor_item_id: self.anchor(s.id).and_then(|a| {
                        let index = a.item.checked_sub(1)?;
                        s.turns
                            .get(a.turn)
                            .and_then(|turn| turn.items.get(index))
                            .map(|item| &item.id)
                            .or_else(|| self.view.pending_anchor_ids.get(&s.id))
                            .cloned()
                    }),
                })
                .collect(),
            active: self.view.active.and_then(saved_index),
            previous: self.view.previous.and_then(saved_index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentEvent, Bounds, ItemStatus, Msg, Outcome};
    use naive_core::{HistoricalTurn, ItemInfo, ItemSnapshot};

    #[test]
    fn saved_state_skips_remote_slots_and_remaps_focus() {
        let mut app = App::default();
        let remote = app.projection.workspace.restore_on_host(
            Some("lab".into()),
            "/work".into(),
            Record::default(),
        );
        let local = app.projection.workspace.create("/work".into());
        app.view.active = Some(local);
        app.view.previous = Some(remote);
        let saved = app.saved_state();
        assert_eq!(saved.sessions.len(), 1);
        assert_eq!(saved.sessions[0].uuid, app.sessions()[local.index()].uuid);
        assert_eq!(saved.active, Some(0));
        assert_eq!(saved.previous, None);
        app.view.active = Some(remote);
        app.view.previous = Some(local);
        let saved = app.saved_state();
        assert_eq!(saved.active, None);
        assert_eq!(saved.previous, Some(0));
    }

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
                    previous_conversations: vec![],
                    provider_options: Default::default(),
                    conversation: Some(conversation.clone()),
                    anchor: Some(old),
                    anchor_item_id: saved_id.map(String::from),
                    activity: 0,
                    summary: Default::default(),
                    anchor_window: None,
                    updated_at: 0,
                    options: Settings::new(),
                    backend: None,
                    uuid: Uuid::now_v7(),
                    parent_uuid: None,
                    stage: None,
                    links: Default::default(),
                    context: None,
                    deleted: false,
                }],
                active: Some(0),
                previous: None,
            });
            app.dispatch(first);
            let session = app.current().unwrap().id;
            let window = app
                .mount_group(
                    crate::ResourceId::Conversation(session),
                    "chat".into(),
                    "Chat".into(),
                    None,
                    Bounds {
                        x: 0,
                        y: 0,
                        width: 80,
                        height: 24,
                    },
                )
                .unwrap()
                .windows[0]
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
                older: None,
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
