//! Workspace daemon protocol. One ordered stream per client. Send Hello first,
//! reject incompatible peers before exchanging state, then correlate replies by
//! connection-local ID. Unsolicited events can interleave with replies.
//!
//! Route sessions by (daemon_id, UUID). Slot numbers inside core events belong
//! to the sender: readdress them using the enclosing UUID before applying them.
//! Resolve all paths on the issuing daemon. A remote connection supplies its
//! host label even when the daemon sees its own sessions as local.
//!
//! This protocol is independent of the private agents host and terminal paint
//! streams. Bump VERSION for incompatible changes, including nested core types.
pub mod frame;

use naive_core::{
    AdvertisedTurn, AgentEvent, Capabilities, ContextWindow, OptionSpec, Origin, Session,
    SessionMeta, Setup, SharedHistoryTurn, Status, Summary, Workspace,
};
pub use naive_core::{ImageHeader, SharedLiveTurn, Uuid, WorkspaceCommand};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    ops::{Deref, DerefMut},
    path::PathBuf,
};

pub const VERSION: u32 = 4;

pub const fn compatible(version: u32) -> bool {
    version == VERSION
}

/// A path in the daemon's filesystem, including non-Unicode Unix paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPath(#[serde(with = "naive_core::path")] pub PathBuf);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provider {
    pub name: String,
    pub offline: Option<String>,
    pub capabilities: Capabilities,
    pub options: Vec<OptionSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceCapabilities {
    pub control: Option<HostPath>,
    pub remote: bool,
    pub sync_history: bool,
    pub search_turns: bool,
    pub turn_relations: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub uuid: Uuid,
    pub host: Option<String>,
    pub cwd: HostPath,
    #[serde(flatten)]
    pub meta: SessionMeta,
    pub setup: Option<Setup>,
    pub active_turn: Option<AdvertisedTurn>,
    pub summary: Summary,
    pub background: usize,
    pub context: Option<ContextWindow>,
    pub activity: usize,
    pub updated_at: i64,
    pub parent_uuid: Option<Uuid>,
}

impl Deref for SessionSummary {
    type Target = SessionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl DerefMut for SessionSummary {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

impl SessionSummary {
    /// Acknowledge the completion in this snapshot, even if a later turn has finished.
    pub fn mark_read(&self) -> ClientRequest {
        ClientRequest::Session(WorkspaceCommand::MarkRead {
            session: self.uuid,
            completed_at: self.summary.completed_at,
        })
    }

    /// Build without loading history or copying any items, draft or view state.
    pub fn from_session(workspace: &Workspace, session: &Session) -> Self {
        let active_turn = session.latest().and_then(|turn| match turn.status {
            Status::Queued => Some(AdvertisedTurn::Queued),
            Status::Sending => Some(AdvertisedTurn::Sending),
            Status::Running if !turn.requests.is_empty() => Some(AdvertisedTurn::NeedsInput),
            Status::Running => Some(AdvertisedTurn::Running),
            Status::Finished(_) => None,
        });
        Self {
            uuid: session.uuid,
            host: session.host.clone(),
            cwd: HostPath(session.directory.clone()),
            meta: session.meta.clone(),
            setup: session.setup.clone(),
            active_turn,
            summary: session.summary,
            background: session.background(),
            context: session.context,
            activity: session.activity,
            updated_at: session.updated_at,
            parent_uuid: session
                .parent
                .and_then(|id| workspace.get(id))
                .map(|s| s.uuid),
        }
    }
}

/// Completed history in chronological order, excluding the live turn.
/// LoadOlder advances only this subscription.
#[derive(Debug, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session: Uuid,
    pub turns: Vec<SharedHistoryTurn>,
    /// Submitted prompt awaiting checkout, visible only to subscribers.
    pub queued_prompt: Option<String>,
    pub live: Option<Box<SharedLiveTurn>>,
    pub has_older: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Terminal {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    pub id: u64,
    pub cwd: HostPath,
    pub title: String,
    #[serde(flatten)]
    pub size: TerminalSize,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalExit {
    Code(u32),
    Signal(String),
}

/// Queue PTY events before taking this snapshot. Output, resize and exit
/// share one increasing sequence per terminal. Apply the Ghostty snapshot once,
/// then skip queued events below next_seq.
#[derive(Debug, Serialize, Deserialize)]
pub struct TerminalSnapshot {
    pub terminal: Terminal,
    /// Raw ghostty-vt snapshot bytes following TerminalOpened or TerminalReset.
    /// Zero starts a blank grid when the renderable state cannot be sent.
    #[serde(deserialize_with = "TerminalSnapshot::checked")]
    pub len: u32,
    pub next_seq: u64,
    /// An exit can have no known status. In that case exited is still true.
    pub exited: bool,
    pub status: Option<TerminalExit>,
}

impl TerminalSnapshot {
    pub const MAX_REPLAY: u32 = frame::LIMIT;

    fn checked<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u32, D::Error> {
        let len = u32::deserialize(input)?;
        if len > Self::MAX_REPLAY {
            return Err(serde::de::Error::custom("invalid terminal snapshot length"));
        }
        Ok(len)
    }

    pub fn includes_event(&self, event: &DaemonEvent) -> bool {
        match event {
            DaemonEvent::TerminalOutput { id, seq, .. }
            | DaemonEvent::TerminalResized { id, seq, .. }
            | DaemonEvent::TerminalExited { id, seq, .. } => {
                *id == self.terminal.id && *seq < self.next_seq
            }
            _ => false,
        }
    }
}

fn present_payload<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(de).map(Some)
}

#[derive(Debug, Serialize, Deserialize)]
pub enum PluginResult {
    Ok(Value),
    /// Binary strings replace null placeholders at the given Lua key paths.
    Binary {
        payload: Value,
        bytes: Vec<PluginBytes>,
    },
    Empty,
    Err(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PluginBytes {
    pub path: Vec<Value>,
    pub base64: String,
}

/// Either side can initiate an RPC. IDs are scoped to the initiating peer.
/// Plugins own method names, topics and their JSON schemas.
#[derive(Debug, Serialize, Deserialize)]
pub enum PluginMessage {
    PluginEvent {
        topic: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present_payload"
        )]
        payload: Option<Value>,
    },
    PluginRequest {
        id: u64,
        method: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present_payload"
        )]
        payload: Option<Value>,
    },
    PluginReply {
        id: u64,
        result: PluginResult,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unhandled: bool,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ClientFrame {
    Request { id: u64, request: ClientRequest },
    Plugin(PluginMessage),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ClientRequest {
    Hello(u32),
    Connect(String),
    WindowResult {
        token: u64,
        accepted: bool,
    },
    Stop {
        force: bool,
    },
    Restart {
        force: bool,
        data: Option<String>,
    },
    Detach,

    /// Replace this connection's focus, independently of its subscriptions.
    SetFocus {
        session: Option<Uuid>,
    },
    SubscribeSession {
        session: Uuid,
        follow: bool,
    },
    UnsubscribeSession(Uuid),
    /// One reply to each CheckImages, in order, listing cache hits.
    CachedImages(Vec<String>),
    /// The daemon tracks a separate cursor for each subscription.
    LoadOlder(Uuid),
    SyncHistory(Uuid),
    SearchTurns(naive_core::TurnSearch),
    TurnRelations(naive_core::RelationRequest),
    Session(WorkspaceCommand),
    /// Run indices refer to the live turn advertised by the daemon.
    Steer {
        session: Uuid,
        run: usize,
        text: String,
        origin: Option<Origin>,
    },
    Interrupt {
        session: Uuid,
        run: usize,
    },
    RespondRequest {
        session: Uuid,
        run: usize,
        request: String,
        action: String,
        text: Option<String>,
    },
    ListProjects,
    ResolvePath(HostPath),

    TerminalColors([Option<[u8; 3]>; 2]),
    OpenTerminal {
        cwd: HostPath,
        argv: Vec<String>,
        #[serde(flatten)]
        size: TerminalSize,
    },
    AttachTerminal(u64),
    DetachTerminal(u64),
    TerminalInput {
        id: u64,
        len: u32,
    },
    TerminalResize {
        id: u64,
        #[serde(flatten)]
        size: TerminalSize,
    },
    CloseTerminal(u64),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum DaemonReply {
    Welcome {
        version: u32,
        daemon_id: Uuid,
        #[serde(default)]
        storage_failed: bool,
        host_label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_backend: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        backends: Vec<String>,
        capabilities: WorkspaceCapabilities,
        providers: Vec<Provider>,
        sessions: Vec<SessionSummary>,
        terminals: Vec<Terminal>,
    },
    Ok,
    HistorySynced(usize),
    SearchResults(naive_core::SearchPage),
    TurnRelations(Vec<naive_core::TurnRelation>),
    SessionCreated(Uuid),
    SessionSnapshot(SessionSnapshot),
    Older {
        session: Uuid,
        turns: Vec<SharedHistoryTurn>,
        has_older: bool,
    },
    Projects(Vec<HostPath>),
    ResolvedPath(HostPath),
    /// OpenTerminal and AttachTerminal both establish an output subscription.
    TerminalOpened(TerminalSnapshot),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum DaemonEvent {
    Window {
        token: u64,
        message: Value,
    },
    ReadOnly(Uuid, bool),
    Bye(String),
    Restart(HostPath, Option<String>),
    Notice(String),
    StorageFailed,
    SessionReset(Box<SessionSnapshot>),
    TerminalAlert(u64, naive_core::TerminalAlert),
    Reply {
        id: u64,
        result: Result<DaemonReply, String>,
    },
    /// All connected clients receive summary updates and deletions.
    SessionUpdated(Box<SessionSummary>),
    SessionDeleted(Uuid),
    ProviderUpdated(Provider),
    /// Subscribers receive the initial snapshot before live events.
    TurnStarted(Uuid, Box<SharedLiveTurn>),
    /// Broadcast the submitted follow-up before the provider acknowledges
    /// it. Change::Steered carries only the result.
    TurnSteered {
        session: Uuid,
        run: usize,
        text: String,
        origin: Option<Origin>,
    },
    AgentEvent(Uuid, AgentEvent),
    CheckImages(Vec<String>),
    Image(ImageHeader),
    TerminalOpened(Terminal),
    TerminalReset(TerminalSnapshot),
    TerminalOutput {
        id: u64,
        seq: u64,
        len: u32,
    },
    TerminalResized {
        id: u64,
        seq: u64,
        #[serde(flatten)]
        size: TerminalSize,
    },
    TerminalTitle {
        id: u64,
        title: String,
    },
    TerminalExited {
        id: u64,
        seq: u64,
        status: Option<TerminalExit>,
    },
    Plugin(PluginMessage),
}
