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
    AgentEvent, Capabilities, ContextWindow, ConversationRef, LastResult, OptionSpec, Origin,
    Session, Settings, Setup, SharedHistoryTurn, Status, Workspace,
};
pub use naive_core::{SharedLiveTurn, Uuid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

pub const VERSION: u32 = 1;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SessionStatus {
    Idle,
    Pending,
    Preparing,
    Queued,
    Sending,
    Running,
    Completed,
    Interrupted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub uuid: Uuid,
    pub host: Option<String>,
    pub cwd: HostPath,
    pub project: Option<HostPath>,
    pub title: Option<String>,
    pub stage: Option<String>,
    pub links: BTreeMap<String, String>,
    pub status: SessionStatus,
    pub needs_input: bool,
    pub unread: bool,
    pub completed_at: i64,
    pub background: usize,
    pub context: Option<ContextWindow>,
    pub conversation: Option<ConversationRef>,
    pub setup_error: Option<String>,
    pub activity: usize,
    pub updated_at: i64,
    pub backend: Option<String>,
    pub options: Settings,
    pub parent_uuid: Option<Uuid>,
}

impl SessionSummary {
    /// Acknowledge the completion in this snapshot, even if a later turn has finished.
    pub fn mark_read(&self) -> ClientRequest {
        ClientRequest::MarkRead {
            session: self.uuid,
            through: self.completed_at,
        }
    }

    /// Build without loading history or copying any items, draft or view state.
    pub fn from_session(workspace: &Workspace, session: &Session) -> Self {
        let latest = session.latest();
        let status = match (&session.setup, latest.map(|turn| &turn.status)) {
            (_, Some(Status::Queued)) => SessionStatus::Queued,
            (Some(Setup::Deferred), _) => SessionStatus::Pending,
            (Some(Setup::Running { .. }), _) => SessionStatus::Preparing,
            (Some(Setup::Failed(_)), _) => SessionStatus::Failed,
            (_, Some(Status::Sending)) => SessionStatus::Sending,
            (_, Some(Status::Running)) => SessionStatus::Running,
            _ => match session.summary.result {
                Some(LastResult::Completed) => SessionStatus::Completed,
                Some(LastResult::Interrupted) => SessionStatus::Interrupted,
                Some(LastResult::Failed) => SessionStatus::Failed,
                None => SessionStatus::Idle,
            },
        };
        Self {
            uuid: session.uuid,
            host: session.host.clone(),
            cwd: HostPath(session.directory.clone()),
            project: session.project.clone().map(HostPath),
            title: session.title.clone(),
            stage: session.stage.clone(),
            links: session.links.clone(),
            status,
            needs_input: session
                .active_turn()
                .is_some_and(|turn| !turn.requests.is_empty()),
            unread: session.summary.unread(),
            completed_at: session.summary.completed_at,
            background: session.background(),
            context: session.context,
            conversation: session.conversation.clone(),
            setup_error: match &session.setup {
                Some(Setup::Failed(reason)) => Some(reason.clone()),
                _ => None,
            },
            activity: session.activity,
            updated_at: session.updated_at,
            backend: session.backend.clone(),
            options: session.options.clone(),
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

/// Same metadata as an agents image transfer. Immediately followed by png
/// bytes then source bytes, outside the JSON frame.
#[derive(Debug, Serialize, Deserialize)]
pub struct ImageHeader {
    pub key: String,
    pub original: (u32, u32),
    pub size: (u32, u32),
    pub rgba: String,
    pub dimensions: (u32, u32),
    pub png: u32,
    pub source: u32,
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

#[derive(Debug, Serialize, Deserialize)]
pub struct Importable {
    pub conversation: ConversationRef,
    pub cwd: HostPath,
    pub title: Option<String>,
    pub updated_at: i64,
}

fn present_payload<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(de).map(Some)
}

#[derive(Debug, Serialize, Deserialize)]
pub enum PluginResult {
    Ok(Value),
    Empty,
    Err(String),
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
    /// Acknowledge only the completed_at value the reader has seen.
    MarkRead {
        session: Uuid,
        through: i64,
    },
    CreateSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uuid: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<ConversationRef>,
        cwd: HostPath,
        project: Option<HostPath>,
        parent_uuid: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<String>,
        backend: Option<String>,
        options: Settings,
        title: Option<String>,
        links: BTreeMap<String, String>,
        prepare: bool,
    },
    Submit {
        session: Uuid,
        text: String,
        origin: Option<Origin>,
    },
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
    SetOption {
        session: Uuid,
        option: String,
        value: String,
    },
    SetBackend {
        session: Uuid,
        remember: bool,
        backend: String,
        options: Settings,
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
    SetLink {
        session: Uuid,
        key: String,
        value: Option<String>,
    },
    MoveSession {
        session: Uuid,
        cwd: HostPath,
    },
    DeleteSession(Uuid),
    PrepareCheckout(Uuid),

    ListProjects,
    ResolvePath(HostPath),
    ListFiles {
        cwd: HostPath,
        query: String,
        limit: u32,
    },
    ReadFile {
        path: HostPath,
        offset: u64,
        limit: u32,
    },
    GitStatus(HostPath),
    ListImportable {
        cwd: HostPath,
        provider: String,
    },
    ImportSession {
        cwd: HostPath,
        conversation: ConversationRef,
    },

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
        capabilities: Vec<String>,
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
    Files(Vec<HostPath>),
    File {
        len: u32,
        eof: bool,
    },
    /// Git porcelain v1, NUL-delimited, preserving arbitrary path bytes.
    GitStatus(Vec<u8>),
    Importable(Vec<Importable>),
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
