//! Durable session metadata, anchors, and lock traits shared across core, client, protocol, and store.
use std::{
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

use crate::{ContextWindow, ConversationRef, Origin, RunId, Segment, Settings, Summary, Uuid};

/// Shared session metadata projected across persistence, client commands, and wire summaries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Absent when the session runs in the project itself.
    #[serde(default, with = "crate::path::option")]
    pub project: Option<PathBuf>,
    #[serde(default)]
    pub title: Option<String>,
    /// Where the session is in the user's workflow. Lua chooses the names and
    /// what they mean.
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    /// Selected provider for the next submission, including a pending switch.
    #[serde(default)]
    pub backend: Option<String>,
    /// Choices made for this session. The rest follow the defaults.
    #[serde(default)]
    pub options: Settings,
    #[serde(default)]
    pub conversation: Option<ConversationRef>,
}

/// A position in an append-only turn. Item zero is the prompt. Offset zero
/// marks the heading, followed by one-based byte offsets in the item's text.
/// Legacy non-text offsets are opaque and round-trip unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub turn: usize,
    pub item: usize,
    /// The same number on every system, whatever the size of its pointers.
    pub offset: u64,
}

impl Anchor {
    pub fn is_text(self) -> bool {
        self.offset < 1 << 61
    }
}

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
    pub meta: SessionMeta,
    /// The directory is not ready. Until then it names the project.
    pub pending: bool,
    pub draft: String,
    pub previous_conversations: Vec<Segment>,
    pub provider_options: BTreeMap<String, Settings>,
    pub anchor: Option<Anchor>,
    pub anchor_item_id: Option<String>,
    /// Finished turns across every client.
    pub activity: usize,
    pub summary: Summary,
    pub anchor_window: Option<usize>,
    pub updated_at: i64,
    pub context: Option<ContextWindow>,
    pub deleted: bool,
}

impl Deref for SavedSession {
    type Target = SessionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl DerefMut for SavedSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

/// Sessions whose turns are still held by an agent process from a previous
/// workspace stay read-only until that turn ends or this workspace adopts it.
pub trait SessionLocks {
    /// A host still has a turn for this session, even between workspaces.
    fn reserved(&self, uuid: Uuid) -> bool;
    /// This workspace adopted the surviving turn for this session.
    fn adopt(&self, uuid: Uuid);
    /// Whether any session still has an un-adopted turn reservation.
    fn has_reserved(&self) -> bool;
    /// Re-check all tracked reservations and clear any that have ended.
    fn refresh_reserved(&self);
}

/// Ordered client intents. Session slots are local, only UUIDs address daemon state.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceCommand {
    CreateSession {
        #[serde(skip)]
        host: Option<String>,
        uuid: Uuid,
        #[serde(with = "crate::path")]
        cwd: PathBuf,
        parent_uuid: Option<Uuid>,
        #[serde(flatten)]
        meta: Box<SessionMeta>,
        prepare: bool,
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
        #[serde(with = "crate::path")]
        cwd: PathBuf,
        #[serde(
            default,
            with = "crate::path::option",
            skip_serializing_if = "Option::is_none"
        )]
        project: Option<PathBuf>,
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
        #[serde(skip)]
        run: Option<RunId>,
        text: String,
        origin: Option<Origin>,
    },
}

#[derive(Debug, Default)]
pub struct SessionEdit {
    pub record: Option<Box<SavedSession>>,
    pub draft: Option<String>,
    pub position: Option<SavedPosition>,
}

#[derive(Debug)]
pub struct SavedPosition {
    pub anchor: Option<Anchor>,
    pub item_id: Option<String>,
    pub window: Option<usize>,
}

impl SessionEdit {
    pub fn merge(&mut self, newer: Self) {
        if newer.record.is_some() {
            *self = newer;
            return;
        }
        if newer.draft.is_some() {
            self.draft = newer.draft;
        }
        if newer.position.is_some() {
            self.position = newer.position;
        }
    }

    pub fn apply(self, record: &mut SavedSession) {
        if let Some(full) = self.record {
            *record = *full;
        }
        if let Some(draft) = self.draft {
            record.draft = draft;
        }
        if let Some(pos) = self.position {
            record.anchor = pos.anchor;
            record.anchor_item_id = pos.item_id;
            record.anchor_window = pos.window;
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Navigation {
    pub active: Option<Uuid>,
    pub previous: Option<Uuid>,
}
