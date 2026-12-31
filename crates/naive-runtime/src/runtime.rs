//! UI callbacks stay on the UI thread. Workers exchange ordinary Rust values with the client.
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};

use mlua::{Function, Lua, Table};
use naive_client::{Effect, NetRequest, ProcessRequest, SessionId};

use crate::float::FloatSpec;
use crate::role::Role;
use crate::workspace::Scene;

mod apply;
mod bridge;
mod events;
mod frame;
mod history;
mod io;
mod keymaps;
mod load;
mod sessions;
mod submission;
mod tools;
mod update;

pub use bridge::OutboundPlugin;
pub use events::SessionEvent;
pub(crate) use frame::{FrameState, Terminals, rendering, with_client};
pub(crate) use history::{relation_request, turn_search};
use io::ProcessCallbacks;
pub use load::install_modules;
pub(crate) use sessions::session_id;
use tools::{HistoryLoad, ToolReader, ToolWait};

struct Timer {
    due: Instant,
    callback: Function,
    keep_alive: bool,
}

pub struct Update {
    pub effects: Vec<Effect>,
    pub redraw: bool,
    pub persist: bool,
}

pub struct Runtime {
    role: Role,
    bridge: Option<bridge::Bridge>,
    pub(crate) modal: std::rc::Rc<crate::modal::Grammar>,
    pub(crate) expressions: std::rc::Rc<crate::expression::Expressions>,
    pub(crate) started: Instant,
    pub(crate) theme: std::rc::Rc<std::cell::RefCell<std::rc::Rc<naive_ui::Theme>>>,
    pub(crate) lua: Lua,
    pub(crate) scene: Scene,
    /// Private host state shared with the Lua runtime.
    pub(crate) lent: Table,
    run: Function,
    session_event: Function,
    hooks: Table,
    callbacks: HashMap<usize, Function>,
    command_callbacks: HashMap<usize, String>,
    next_callback: usize,
    pub(crate) float: Option<FloatSpec>,
    pub(crate) passive_targets: Vec<Vec<crate::float::Target>>,
    /// Pixels per cell of the terminal in use.
    pub(crate) cell: Option<(u16, u16)>,
    pub(crate) had_pending_graphics: bool,
    discovery: Option<Function>,
    discoveries: HashMap<u64, Function>,
    lookups: HashMap<naive_client::Uuid, (Function, Option<ToolReader>)>,
    syncing: HashMap<SessionId, Function>,
    backfill: Option<Function>,
    /// Creation callbacks for conversations waiting for their directory.
    launching: HashMap<u64, Function>,
    moving: HashMap<u64, Function>,
    processes: HashMap<u64, ProcessCallbacks>,
    requested: Vec<ProcessRequest>,
    sockets: Vec<NetRequest>,
    clipboard: Option<String>,
    terminal_scrolls: Vec<(naive_client::PanelId, naive_client::TerminalScroll)>,
    workers: tokio::sync::mpsc::UnboundedReceiver<u64>,
    effects: Vec<Effect>,
    /// Callbacks waiting for a conversation to load.
    loads: Vec<HistoryLoad>,
    /// Children requested by tools, created during the next update.
    children: VecDeque<(Table, ToolReader)>,
    waits: Vec<ToolWait>,
    submissions: Vec<submission::Pending>,
    local_completions: VecDeque<naive_client::AgentEvent>,
}
