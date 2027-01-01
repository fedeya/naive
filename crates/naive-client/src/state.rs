//! The complete durable subset of this local client's workspace. No running
//! tasks, command queues, pending approvals or copies of provider messages.
use naive_core::{
    Navigation, Record, SavedPosition, SavedSession, SavedState, Session, SessionEdit, Uuid,
};

use super::{Anchor, App, Command, Effect, ResourceId, SessionId};

pub(super) const IN_USE: &str = "Agent in shared workspace · read only";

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
                meta: record.meta,
                pending: record.pending,
                draft: record.draft,
                previous_conversations: record.previous_conversations,
                provider_options: record.provider_options,
                activity: record.activity,
                summary: record.summary,
                updated_at: record.updated_at,
                parent,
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

    /// Read turns that a session has not loaded yet.
    pub(super) fn refresh_history(&mut self) -> Effect {
        self.view
            .active
            .filter(|&id| {
                self.projection
                    .workspace
                    .get(id)
                    .is_some_and(|s| s.outdated())
                    && self.can_read_history(id)
            })
            .and_then(|id| self.projection.workspace.load_history(id))
            .map_or(Effect::None, Effect::Agent)
    }

    /// Only the owner of a session can edit its draft or start a turn.
    pub(super) fn reserved(&self, id: SessionId) -> bool {
        self.projection.read_only.contains(&id)
            || self.locks.as_ref().is_some_and(|locks| {
                self.projection
                    .workspace
                    .get(id)
                    .is_some_and(|s| s.host.is_none() && locks.reserved(s.uuid))
            })
    }

    pub(super) fn claim(&mut self, session: SessionId) -> bool {
        if self.reserved(session) {
            self.view.notice = Some(IN_USE.into());
            return false;
        }
        true
    }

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
            }
        }
    }

    pub(super) fn resolve_anchor(&mut self, session: SessionId) {
        let id = self.view.pending_anchor_ids.remove(&session);
        let Some(anchor) = self.view.anchors.get_mut(&session) else {
            return;
        };
        let old = *anchor;
        if old.item == 0 {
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
        for view in self.panels.views_mut() {
            if view.resource == super::ResourceId::Conversation(session) && view.anchor == Some(old)
            {
                view.anchor = Some(*anchor);
            }
        }
    }

    fn position(&self, s: &Session) -> SavedPosition {
        let anchor = self.anchor(s.id);
        SavedPosition {
            anchor,
            window: anchor.and_then(|_| {
                if s.has_older() {
                    Some(s.turns.len())
                } else {
                    s.restore_limit.filter(|&n| n > 0)
                }
            }),
            item_id: anchor.and_then(|a| {
                let index = a.item.checked_sub(1)?;
                s.turns
                    .get(a.turn)
                    .and_then(|turn| turn.items.get(index))
                    .map(|item| &item.id)
                    .or_else(|| self.view.pending_anchor_ids.get(&s.id))
                    .cloned()
            }),
        }
    }

    fn save_session(&self, s: &Session) -> SavedSession {
        let position = self.position(s);
        SavedSession {
            directory: s.directory.clone(),
            meta: s.meta.clone(),
            pending: s.setup.is_some(),
            draft: s.draft_for_save(),
            previous_conversations: s.previous_conversations.clone(),
            provider_options: s.provider_options.clone(),
            activity: s.activity,
            summary: s.summary,
            anchor_window: position.window,
            updated_at: s.updated_at,
            uuid: s.uuid,
            parent_uuid: s
                .parent
                .and_then(|id| self.sessions().get(id.index()))
                .filter(|parent| parent.host.is_none())
                .map(|parent| parent.uuid),
            context: s.context,
            deleted: s.deleted,
            anchor: position.anchor,
            anchor_item_id: position.item_id,
        }
    }

    pub fn saved_state(&self) -> SavedState {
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
                .map(|s| self.save_session(s))
                .collect(),
            active: self.view.active.and_then(saved_index),
            previous: self.view.previous.and_then(saved_index),
        }
    }
}

/// A constant-time checkpoint for a batch of client and Lua actions.
#[derive(PartialEq, Eq)]
pub struct SavePoint {
    revision: u64,
    pub active: Option<SessionId>,
    previous: Option<SessionId>,
    anchor: Option<Anchor>,
}

impl App {
    pub fn save_point(&self) -> SavePoint {
        SavePoint {
            revision: self.workspace().save_revision(),
            active: self.view.active,
            previous: self.view.previous,
            anchor: self.view.active.and_then(|id| self.anchor(id)),
        }
    }
}

#[derive(Default)]
pub struct SaveTracker {
    slots: Vec<Stamp>,
    navigation: Navigation,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    summary: u64,
    options: u64,
    draft: u64,
    revision: u64,
    anchor: Option<Anchor>,
    window: Option<usize>,
}

#[derive(Default)]
pub struct Edits {
    pub sessions: std::collections::BTreeMap<usize, (Uuid, SessionEdit)>,
    pub navigation: Option<Navigation>,
}

impl Edits {
    pub fn merge(&mut self, newer: Self) {
        self.navigation = newer.navigation.or(self.navigation);
        for (id, (uuid, edit)) in newer.sessions {
            self.sessions
                .entry(id)
                .or_insert_with(|| (uuid, SessionEdit::default()))
                .1
                .merge(edit);
        }
    }
}

impl SaveTracker {
    pub fn new(app: &App) -> Self {
        let mut tracker = Self::default();
        tracker.capture(app, false);
        tracker
    }

    pub fn changes(&mut self, app: &App) -> Edits {
        self.capture(app, true)
    }

    fn capture(&mut self, app: &App, emit: bool) -> Edits {
        let mut edits = Edits::default();
        for (index, s) in app
            .sessions()
            .iter()
            .filter(|s| s.host.is_none())
            .enumerate()
        {
            let anchor = app.anchor(s.id);
            let stamp = Stamp {
                summary: s.summary_revision,
                options: s.options_revision,
                draft: s.draft_revision(),
                revision: s.revision,
                anchor,
                window: s.restore_limit,
            };
            let old = if let Some(slot) = self.slots.get_mut(index) {
                if *slot == stamp {
                    continue;
                }
                Some(std::mem::replace(slot, stamp))
            } else {
                self.slots.push(stamp);
                None
            };
            if !emit {
                continue;
            }
            let edit = match old {
                Some(old)
                    if old.summary == s.summary_revision && old.options == s.options_revision =>
                {
                    let position = old.anchor != anchor
                        || anchor.is_some()
                            && (old.revision != s.revision || old.window != s.restore_limit);
                    let draft = old.draft != s.draft_revision() || old.revision != s.revision;
                    if !draft && !position {
                        continue;
                    }
                    SessionEdit {
                        record: None,
                        draft: draft.then(|| s.draft_for_save()),
                        position: position.then(|| app.position(s)),
                    }
                }
                _ => SessionEdit {
                    record: Some(Box::new(app.save_session(s))),
                    ..Default::default()
                },
            };
            edits.sessions.insert(s.id.index(), (s.uuid, edit));
        }
        let uuid = |id: SessionId| {
            app.workspace()
                .get(id)
                .filter(|s| s.host.is_none())
                .map(|s| s.uuid)
        };
        let nav = Navigation {
            active: app.view.active.and_then(uuid),
            previous: app.view.previous.and_then(uuid),
        };
        if self.navigation != nav {
            edits.navigation = Some(nav);
            self.navigation = nav;
        }
        edits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentEvent, Bounds, ConversationRef, ItemStatus, Msg, Outcome, SessionMeta};
    use naive_core::{HistoricalTurn, ItemInfo, ItemSnapshot};

    #[test]
    fn coalescing_keeps_independent_updates_and_omits_unchanged_slots() {
        let mut app = App::default();
        let first = app.workspace_mut().create("/one".into());
        let second = app.workspace_mut().create("/two".into());
        let mut restored = app.saved_state();
        let mut tracker = SaveTracker::new(&app);
        app.workspace_mut().set_draft(first, "café".into());
        let mut batch = tracker.changes(&app);
        assert_eq!(batch.sessions.len(), 1);
        let edit = &batch.sessions[&first.index()].1;
        assert!(edit.record.is_none() && edit.position.is_none());
        assert_eq!(edit.draft.as_deref(), Some("café"));
        app.view.active = Some(second);
        let nav = tracker.changes(&app);
        assert!(nav.sessions.is_empty());
        batch.merge(nav);
        app.workspace_mut()
            .set_option(second, "model".into(), "fast".into());
        batch.merge(tracker.changes(&app));
        app.view.anchors.insert(
            first,
            Anchor {
                turn: 0,
                item: 0,
                offset: 3,
            },
        );
        app.workspace_mut().set_draft(second, "pending".into());
        batch.merge(tracker.changes(&app));
        assert!(tracker.changes(&app).sessions.is_empty());
        let current = app.saved_state();
        assert_eq!(
            batch.navigation.unwrap().active,
            Some(current.sessions[1].uuid)
        );
        assert_eq!(batch.sessions.len(), 2);
        let mut entries = batch.sessions.into_values();
        let (_, edit) = entries.next().unwrap();
        assert_eq!(edit.draft.as_deref(), Some("café"));
        assert_eq!(edit.position.unwrap().anchor, current.sessions[0].anchor);
        let (_, edit) = entries.next().unwrap();
        edit.apply(&mut restored.sessions[1]);
        assert_eq!(restored.sessions[1], current.sessions[1]);
    }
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
                    meta: SessionMeta {
                        conversation: Some(conversation.clone()),
                        ..Default::default()
                    },
                    pending: false,
                    draft: String::new(),
                    previous_conversations: vec![],
                    provider_options: Default::default(),
                    anchor: Some(old),
                    anchor_item_id: saved_id.map(String::from),
                    activity: 0,
                    summary: Default::default(),
                    anchor_window: None,
                    updated_at: 0,
                    uuid: Uuid::now_v7(),
                    parent_uuid: None,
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
                    Default::default(),
                )
                .unwrap();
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
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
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
