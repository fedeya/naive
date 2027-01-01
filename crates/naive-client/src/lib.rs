//! Modal client state shared by frontends. Commands are independent of input devices.
mod commands;
mod float;
mod keymap;
pub mod modal;
mod navigation;
mod net;
mod panels;
mod process;
mod state;
pub use state::{Edits, SavePoint, SaveTracker};
mod terminals;
mod windows;
pub use float::{Float, FloatAction, FloatId, KeyMatch, Pointer, project_name};
pub use keymap::{
    Binding, DEFAULT_LEADER, Expressions, InsertAction, Key, Keymap, PendingKeys, key_name,
    parse_keys,
};
pub use modal::{Modal, ModalAction, TextSelection};
pub use naive_core::WorkspaceCommand;
pub use net::{HttpHead, HttpResult, HttpSpec, NetAddress, NetEvent, NetRequest, NetSpec, UdpSpec};
pub use panels::{InputBuffer, ItemId, ListState, Panel, PanelId, PanelKey, Panels, WindowId};
pub use process::{ProcessEvent, ProcessInput, ProcessRequest, ProcessResult, ProcessSpec, Stream};
pub use terminals::{
    Foreground, LiveTerminal, TerminalAlert, TerminalEvent, TerminalPlacement, TerminalScroll,
    TerminalSpec, TerminalSplit,
};
use windows::Windows;
pub use windows::{
    Bounds, Divider, LayoutOverlay, LayoutSlot, ResourceError, SplitSize, ViewState, WindowAction,
    WindowLeaf,
};

#[cfg(test)]
use naive_core::Record;
use naive_core::Workspace;
pub use naive_core::{
    Action, AdvertisedTurn, AgentEvent, Anchor, Capabilities, Change, ContextWindow,
    ConversationRef, HistoricalTurn, History, HistoryCursor, Item, ItemInfo, ItemSnapshot,
    ItemStatus, LastResult, LiveTurn, NewRelation, OptionChoice, OptionSpec, Origin, Outcome,
    RelationDirection, RelationQuery, RelationRequest, Request, RequestAction, ResourceId,
    Response, RunId, SavedSession, SavedState, SearchHit, SearchPage, Segment, Session, SessionId,
    SessionLocks, SessionMeta, Settings, Setup, SharedLiveTurn, SharedValue, Status, StoredPage,
    Submission, Summary, Turn, TurnRelation, TurnSearch, Uuid, valid_title,
};
use std::{cell::RefCell, collections::HashMap, path::PathBuf};

mod catalog;
mod dispatch;
mod drafts;
mod events;
mod focus;
mod history;
mod projects;
mod sessions;
mod turns;
mod update;

pub use drafts::UNDO_LIMIT;
pub use events::{
    Command, Direction, DocumentPoint, DocumentSelection, Effect, Event, InputAction, Listener,
    Mode, Msg, SplitHandler, Startup, UiEvent, Update,
};
pub use projects::{OpenIntent, ProjectLabels};
pub use sessions::{
    ChildOptions, Move, MoveProject, NewSession, SessionError, SessionStart, SetupEvent,
};

use drafts::DraftEdits;

/// This client's projection of the workspace and its provider catalog.
/// Today the in-process Workspace also carries SessionLocal alongside each
/// slot. Only shared metadata and submitted turns cross the daemon boundary.
#[derive(Default)]
struct Catalog {
    default_backend: Option<String>,
    offline: HashMap<String, String>,
    capabilities: HashMap<String, Capabilities>,
    options: HashMap<String, Vec<OptionSpec>>,
}
#[derive(Default)]
struct WorkspaceProjection {
    local: Catalog,
    remote: HashMap<String, Catalog>,
    workspace: Workspace,
    read_only: std::collections::HashSet<SessionId>,

    /// Advances when a session changes stage or is deleted, even without focus.
    organized: u64,
}

/// Owned by one frontend. Windows holds the split trees and tab groups.
/// Draft undo history and anchors are indexed by this client's session slots.
#[derive(Default)]
struct ClientView {
    draft_edits: RefCell<HashMap<SessionId, DraftEdits>>,
    mode: Mode,
    float: Option<Float>,
    floats: u64,
    /// The latest project discovery still running.
    scan: Option<u64>,
    scans: HashMap<u64, String>,
    last_focused: HashMap<PathBuf, SessionId>,
    notice: Option<String>,
    active: Option<SessionId>,
    previous: Option<SessionId>,
    /// When each session last had focus, as a count of visits.
    visits: HashMap<SessionId, u64>,
    visit_serial: u64,
    history_cache: Vec<SessionId>,
    picker_target: Option<SessionId>,
    prefetch: Option<SessionId>,
    prefetching: Option<SessionId>,
    opening: Option<(u64, OpenIntent, Option<String>)>,
    pending_terminal: Option<(SessionId, Vec<String>)>,
    windows: Windows,
    /// Focus targets in the last frame.
    displayed: Vec<(PanelId, Bounds)>,
    anchors: HashMap<SessionId, Anchor>,
    pending_anchor_ids: HashMap<SessionId, String>,
}

/// Coordinates workspace effects and a single client's view. Public plugin
/// handles (including panels and keymap) remain directly accessible here.
/// Neither this facade nor the legacy SQLite SavedState is a wire snapshot.
#[derive(Default)]
pub struct App {
    projection: WorkspaceProjection,
    role: commands::Role,
    view: ClientView,
    pub keymap: Keymap,
    /// Whether an agent may replace the title taken from the first prompt.
    pub titles: bool,
    pub panels: Panels,
    serial: u64,
    setup_events: Vec<SetupEvent>,
    /// Finished setups whose directory the host is resolving.
    placing: HashMap<u64, (SessionId, Option<PathBuf>)>,
    /// Sessions waiting for their directory. Input does not cancel them.
    launching: HashMap<u64, NewSession>,
    launched: Vec<(u64, Result<SessionId, String>)>,
    /// Moves whose directory the host is resolving.
    moving: HashMap<u64, (SessionId, MoveProject, bool)>,
    moves: Vec<(u64, Result<Option<Move>, String>)>,
    terminals: Vec<LiveTerminal>,
    terminal_revision: u64,
    pub on_enter: Option<Startup>,
    pub listener: Option<Listener>,
    pub handles_split: Option<SplitHandler>,
    pub default_backend: String,
    /// Option values from init.lua, by backend.
    pub option_defaults: HashMap<String, naive_core::OptionDefaults>,
    storage_failed: bool,
    /// Absent when no other client can reach these sessions.
    pub locks: Option<Box<dyn SessionLocks>>,
}

#[cfg(test)]
fn dialog(app: &mut App) {
    app.open_float(Float::new(Mode::Insert, String::new(), Vec::new()));
}

#[cfg(test)]
fn dismiss(app: &mut App) {
    let id = app.float().unwrap().id();
    app.dispatch(Command::Float(id, FloatAction::Close));
}

#[cfg(test)]
mod async_tests;
#[cfg(test)]
mod tests;
