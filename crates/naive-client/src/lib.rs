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
mod terminals;
mod windows;
pub use commands::WorkspaceCommand;
pub use float::{
    Float, FloatAction, FloatId, KeyMatch, Pointer, key_name, parse_keys, project_name,
};
pub use keymap::{Binding, DEFAULT_LEADER, Expressions, InsertAction, Key, Keymap, PendingKeys};
pub use modal::{Modal, ModalAction, TextSelection};
pub use net::{HttpHead, HttpResult, HttpSpec, NetAddress, NetEvent, NetRequest, NetSpec, UdpSpec};
pub use panels::{InputBuffer, ItemId, ListState, Panel, PanelId, Panels, WindowId};
pub use process::{ProcessEvent, ProcessInput, ProcessRequest, ProcessResult, ProcessSpec, Stream};
pub use state::{SavedSession, SavedState, SessionLocks};
pub use terminals::{
    Foreground, LiveTerminal, TerminalAlert, TerminalEvent, TerminalPlacement, TerminalScroll,
    TerminalSpec, TerminalSplit,
};
use windows::Windows;
pub use windows::{
    Bounds, Divider, LayoutOverlay, LayoutSlot, SplitSize, ViewState, WindowAction, WindowLayout,
    WindowLeaf,
};

pub use naive_core::{
    Action, AdvertisedTurn, AgentEvent, Capabilities, Change, ContextWindow, ConversationRef,
    HistoricalTurn, History, HistoryCursor, Item, ItemInfo, ItemSnapshot, ItemStatus, LastResult,
    LiveTurn, NewRelation, OptionChoice, OptionSpec, Origin, Outcome, RelationDirection,
    RelationQuery, RelationRequest, Request, RequestAction, ResourceId, Response, RunId, SearchHit,
    SearchPage, Segment, Session, SessionId, Settings, Setup, SharedLiveTurn, SharedValue, Status,
    StoredPage, Submission, Summary, Turn, TurnRelation, TurnSearch, Uuid, valid_title,
};
use naive_core::{Record, Workspace};
use std::{cell::RefCell, collections::HashMap, path::PathBuf};

/// Names of the open projects by host and path.
pub type ProjectLabels<'a> =
    HashMap<(Option<&'a str>, &'a std::path::Path), std::borrow::Cow<'a, str>>;

#[derive(Default)]
pub struct ChildOptions {
    pub native_id: Option<String>,
    pub title: Option<String>,
    pub links: std::collections::BTreeMap<String, String>,
    pub backend: Option<String>,
    /// Choices that replace the inherited ones.
    pub options: Settings,
    pub prompt: Option<String>,
    pub consume: Option<String>,
    pub background: bool,
    /// Wait for Lua to choose a directory instead of sharing the parent's.
    pub prepare: bool,
    /// Take the parent's directory and options without staying linked to it.
    pub detached: bool,
}

/// A session with a directory of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewSession {
    pub host: Option<String>,
    /// One that an agent already has, to continue here.
    pub conversation: Option<ConversationRef>,
    pub stage: Option<String>,
    pub title: Option<String>,
    pub links: std::collections::BTreeMap<String, String>,
    pub parent: Option<SessionId>,
    /// What the session belongs to, when it runs somewhere else.
    pub project: Option<PathBuf>,
    /// Use the default backend unless another one is named.
    pub backend: Option<String>,
    pub options: Settings,
    pub prompt: Option<String>,
    /// Leave the working directory for Lua to assign.
    pub prepare: bool,
    pub background: bool,
}

pub enum SessionStart {
    Connect,
    Terminal(Vec<String>),
    Idle,
}

pub enum Event {
    WindowOpened {
        session: Option<SessionId>,
        key: String,
        startup: bool,
        split: Option<(String, bool)>,
    },
    WindowClosed(String),
    TerminalToggle(Option<SessionId>),
    SessionClosed(SessionId),
}

pub type Startup = Box<dyn Fn(&Session) -> Result<SessionStart, String>>;
pub type SplitHandler = Box<dyn Fn(&str, Option<&str>) -> bool>;
pub type Listener = Box<dyn Fn(Event) -> Result<Vec<String>, String>>;

/// A position in an append-only turn. Item zero is the prompt. Offset zero
/// marks the heading, followed by one-based byte offsets in the item's text.
/// Rows without text, such as gaps and images, use `Anchor::before`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub turn: usize,
    pub item: usize,
    /// The same number on every system, whatever the size of its pointers.
    pub offset: u64,
}

impl Anchor {
    const DISPLAY: usize = 1 << (usize::BITS - 2);

    pub fn is_display(self) -> bool {
        self.item & Self::DISPLAY != 0
    }

    /// SQLite stores a 45-bit byte position and a 16-bit row index below this flag.
    const FILLER: u64 = 1 << 61;
    const FILLER_ROWS: u32 = 16;

    /// The offset after everything in an item, and the last one SQLite can keep.
    pub const END: u64 = i64::MAX as u64;

    /// The offset of a row without text. It comes before this byte and after
    /// all the earlier ones, so it never takes the place of any text. Values
    /// that do not fit stop at the last one.
    pub fn before(byte: usize, row: usize) -> u64 {
        let byte = (byte as u64).min((Self::FILLER - 1) >> Self::FILLER_ROWS);
        let row = (row as u64).min((1 << Self::FILLER_ROWS) - 1);
        Self::FILLER | byte << Self::FILLER_ROWS | row
    }

    /// Whether this is the position of a row without text.
    pub fn is_filler(self) -> bool {
        self.offset & !(Self::FILLER - 1) == Self::FILLER
    }

    /// Whether this is the heading or a byte of the text.
    pub fn is_text(self) -> bool {
        self.offset < Self::FILLER
    }

    /// Reading order.
    fn key(self) -> (usize, usize, u64, bool, u64) {
        let (byte, row) = if self.is_filler() {
            let place = self.offset & (Self::FILLER - 1);
            let rows = (1 << Self::FILLER_ROWS) - 1;
            (place >> Self::FILLER_ROWS, place & rows)
        } else {
            (self.offset, 0)
        };
        (self.turn, self.item, byte, !self.is_filler(), row)
    }
}

impl Ord for Anchor {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Anchor {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Terminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    Submit,
    Control(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentPoint {
    pub item: String,
    pub line: String,
    pub byte: usize,
    pub row_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSelection {
    pub generation: i64,
    pub revision: u64,
    pub anchor: DocumentPoint,
    pub cursor: DocumentPoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    SelectDocument(PanelId, Box<DocumentSelection>),
    ModalError(String),
    ToggleTerminal,
    EnterTerminal(WindowId),
    /// Handled by the frontend that owns the terminal.
    ScrollTerminal(WindowId, TerminalScroll),
    Quit,
    Normal,
    Pick,
    NewSession,
    Float(FloatId, FloatAction),
    Callback(usize),
    /// Text selected on screen. Empty when the selection was abandoned.
    SelectText(String),
    Modal(ModalAction, Option<TextSelection>),
    Focus(SessionId),
    Prefetch(SessionId),
    FillHistory {
        session: SessionId,
        revision: u64,
        limit: usize,
    },
    FocusPanel(PanelId),
    ScrollPanel {
        panel: PanelId,
        step: isize,
        height: usize,
    },
    EditField(PanelId),
    ChangeDraft {
        panel: PanelId,
        session: SessionId,
        text: String,
    },
    SetField(PanelId, String),
    ClickItem(PanelId, ItemId, u16),
    ScrollList(PanelId, isize),
    Activate(PanelId, Option<ItemId>),
    ListKey(PanelId, String, Option<i64>),
    ReaderAction(PanelId, i64, u64),
    Input(PanelId, InputAction),
    Alternate,
    Insert,
    SetDraft {
        session: SessionId,
        text: String,
    },
    SetOption {
        session: SessionId,
        option: String,
        value: String,
    },
    SetBackend {
        options: Settings,
        remember: bool,
        session: SessionId,
        backend: String,
    },
    Submit,
    SubmitDraft(SessionId),
    Interrupt(RunId),
    Respond(Response),
    Window(WindowAction),
    Read {
        window: WindowId,
        session: SessionId,
        anchor: Option<Anchor>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum UiEvent {
    SelectDocument(PanelId, Box<DocumentSelection>),
    Selected(String),
    Activate(PanelId, Option<ItemId>, Option<u16>),
    ListKey(PanelId, String),
    ReaderAction(u64),
    Input(PanelId, InputAction),
    Projects,
    NewSession,
    Callback(usize),
    Modal(ModalAction, Option<TextSelection>),
    Float(FloatAction),
    Discovered(Vec<PathBuf>),
    HostDiscovered(u64, Vec<PathBuf>),
    ProjectResolved(String, PathBuf),
    Process(u64, ProcessEvent),
    Net(u64, NetEvent),
    Timer,
}

/// A session that now works in another directory.
pub struct Move {
    pub session: SessionId,
    pub from: PathBuf,
    /// Its agent was already there.
    pub followed: bool,
}

/// Events for sessions still waiting for a working directory.
pub enum SetupEvent {
    Created(SessionId),
    Submitted(SessionId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenIntent {
    Resume,
    Create(NewSession),
    Terminal(Vec<String>, TerminalPlacement),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Ui(UiEvent),
    None,
    Quit,
    Restart {
        force: bool,
        data: Option<String>,
    },
    /// Start this backend early, so its options are known before the first prompt.
    Connect(String, Option<String>),
    Sync(SessionId),
    Search(Uuid, TurnSearch),
    Relations(Uuid, RelationRequest),
    Backfill(Option<SessionId>),
    Discover(u64),
    Open(u64, PathBuf),
    Terminal(TerminalSpec, TerminalPlacement),
    Agent(Action),
}

pub enum Msg {
    /// Drain work queued by a host callback.
    Wake,
    Command(Command),
    Searched(Uuid, Result<SearchPage, String>),
    /// The saved relation, or those that a query found.
    Related(Uuid, Result<Vec<TurnRelation>, String>),
    HistorySynced(SessionId, Result<usize, String>),
    Incomplete(Result<Vec<(Uuid, String)>, String>),
    Backfilled(Result<bool, String>),
    Discovered(u64, Vec<PathBuf>),
    /// From a process that Lua started.
    Process(u64, ProcessEvent),
    /// From a socket that Lua opened.
    Net(u64, NetEvent),
    Timer,
    /// Programs asked for attention.
    Terminal(Vec<TerminalEvent>),
    Resolved(u64, Result<PathBuf, String>),
    Agent(AgentEvent),
    Stored(StoredPage),
    BackendCapabilities(String, Capabilities),
    BackendOptions(String, Vec<OptionSpec>),
    Disconnected(String, String),
    StorageFailed,
    /// Every saved session with its durable ID, after another client wrote.
    Synced(Vec<(i64, SavedSession)>),
}

pub struct Update {
    pub effect: Effect,
    pub redraw: bool,
    pub persist: bool,
}

pub const UNDO_LIMIT: usize = 100;

struct DraftEdits {
    revision: u64,
    before: Vec<String>,
    after: String,
}

impl DraftEdits {
    fn matches(&self, session: &Session) -> bool {
        self.revision == session.draft_revision() && self.after == session.draft
    }
}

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
    commands: Option<Vec<WorkspaceCommand>>,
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
    moving: HashMap<u64, (SessionId, bool)>,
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

impl App {
    pub fn mode(&self) -> Mode {
        self.view.mode
    }

    pub fn visual_selection(&self) -> bool {
        self.focused_list()
            .is_some_and(|list| list.anchor.is_some())
    }

    pub fn focused_list(&self) -> Option<&ListState> {
        self.panels.get(self.panel())?.list.as_ref()
    }

    pub fn panel(&self) -> PanelId {
        self.panels.focused()
    }

    pub fn panel_available(&self, id: PanelId) -> bool {
        let owner = self.panels.owner(id);
        self.panels.get(id).is_some()
            && (self.panels.window(owner).is_none() || self.view.windows.visible.contains(&owner))
    }

    fn focus_panel(&mut self, panel: PanelId) {
        if !self.panels.focus(panel) {
            return;
        }
        self.sync_focus(panel);
    }

    fn sync_focus(&mut self, panel: PanelId) {
        let owner = self.panels.owner(panel);
        let target = match self.panels.get(panel).and_then(|p| p.input.as_ref()) {
            Some(InputBuffer::Draft(session)) => Some(*session),
            _ => self
                .panels
                .window(owner)
                .and_then(|v| v.resource.session())
                .or_else(|| self.view.windows.group_session(owner)),
        };
        if let Some(id) = target
            && self.view.active != Some(id)
            && self.projection.workspace.get(id).is_some()
        {
            let closing =
                self.commands.is_some() && self.view.active.is_some() && self.current().is_none();
            self.view.active = Some(id);
            self.panels.select_draft(id);
            self.touch_history(id);
            self.visit(id);
            if !closing {
                self.mark_focused_read();
            }
        }
        if owner != panel
            && let Some(view) = self.panels.window_mut(owner)
        {
            view.child = Some(panel);
        }
        self.remember_window(owner);
        self.view.mode = Mode::Normal;
    }

    /// Resolve focus before rendering so a hidden field cannot consume input.
    pub fn reconcile_focus(&mut self, visible: impl Iterator<Item = PanelId>) {
        let visible: Vec<_> = visible.collect();
        let previous = std::mem::take(&mut self.view.windows.visible);
        self.view.windows.visible = visible
            .iter()
            .copied()
            .map(|id| self.panels.owner(id))
            .filter(|&id| self.panels.window(id).is_some())
            .collect();
        self.view.windows.visible.dedup();
        let preferred = self
            .last_conversation_window()
            .filter(|id| self.view.windows.visible.contains(id))
            .or_else(|| {
                self.view.windows.visible.iter().copied().find(|&id| {
                    self.window_session(id)
                        .is_some_and(|s| Some(s.id) == self.view.active)
                })
            });
        self.panels.set_transcript(preferred);
        if let (Some(session), Some(id)) = (self.view.active, preferred) {
            self.view.windows.last.insert(session, id);
        }
        self.restore_focus(&visible, &previous);
        let owner = self.panels.owner(self.panel());
        if !visible.contains(&self.panel()) && self.view.windows.visible.contains(&owner) {
            let saved = self.panels.window(owner).and_then(|view| view.child);
            if let Some(id) = visible
                .iter()
                .copied()
                .filter(|&id| self.panels.owner(id) == owner && self.panels.focusable(id))
                .min_by_key(|&id| {
                    let panel = self.panels.get(id).unwrap();
                    (
                        Some(id) != saved,
                        panel.input.is_none() && panel.list.is_none() && !panel.scrollable,
                    )
                })
            {
                self.focus_panel(id);
            }
        }
        if !visible.contains(&self.panel())
            && let Some(id) = visible
                .into_iter()
                .filter(|&id| self.panels.focusable(id))
                .min_by_key(|&id| {
                    (
                        id != self.panels.transcript(),
                        !self.view.windows.visible.contains(&id),
                    )
                })
        {
            self.focus_panel(id);
        }
        if self.view.mode == Mode::Insert
            && self.panel() != self.panels.prompt()
            && !self.field_focused()
        {
            self.view.mode = Mode::Normal;
        }
    }

    pub fn field_focused(&self) -> bool {
        self.panels
            .get(self.panel())
            .is_some_and(|p| p.input.is_some())
    }

    pub fn float(&self) -> Option<&Float> {
        self.view.float.as_ref()
    }

    pub fn anchor(&self, session: SessionId) -> Option<Anchor> {
        self.view.windows.last.get(&session).map_or_else(
            || self.view.anchors.get(&session).copied(),
            |&id| self.view_anchor(id, session),
        )
    }

    pub fn storage_failed(&self) -> bool {
        self.storage_failed
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.view.notice.take()
    }
    pub fn notice(&self) -> Option<&str> {
        if self.storage_failed {
            return Some("SQLite error · changes won't be saved");
        }
        self.view.notice.as_deref()
    }

    pub fn update(&mut self, msg: Msg) -> Update {
        let ignore = match &msg {
            Msg::Command(Command::FocusPanel(to)) => {
                *to == self.panel() || !self.panel_available(*to)
            }
            Msg::Command(Command::ScrollPanel { panel, .. }) => self.panels.get(*panel).is_none(),
            _ => false,
        };
        if ignore {
            return Update {
                effect: Effect::None,
                redraw: false,
                persist: false,
            };
        }
        let mut redraw = true;
        let persist = matches!(&msg, Msg::Command(Command::Read { window, session, .. })
            if self.view.active == Some(*session) && *window == self.panels.transcript())
            || matches!(
                &msg,
                Msg::Command(
                    Command::Interrupt(_)
                        | Command::SetDraft { .. }
                        | Command::ChangeDraft { .. }
                        | Command::SetOption { .. }
                        | Command::SetBackend { .. }
                        | Command::Focus(_)
                        | Command::Alternate
                ) | Msg::Resolved(_, Ok(_))
                    | Msg::Agent(AgentEvent::Turn {
                        change: Change::Started(_) | Change::Steered(Ok(())) | Change::Finished(_),
                        ..
                    })
                    | Msg::Agent(AgentEvent::History { result: Ok(_), .. })
                    | Msg::HistorySynced(_, Ok(1..))
                    | Msg::Stored(_)
                    | Msg::Disconnected(..)
            );
        let effect = match msg {
            Msg::Command(command) => self.dispatch(command),
            Msg::Discovered(id, paths) if self.view.scans.remove(&id).is_some() => {
                Effect::Ui(UiEvent::HostDiscovered(id, paths))
            }
            Msg::Discovered(id, paths) if self.view.scan == Some(id) => {
                self.view.scan = None;
                Effect::Ui(UiEvent::Discovered(paths))
            }
            Msg::HistorySynced(id, _) => {
                self.workspace_mut().set_syncing(id, false);
                self.refresh_history()
            }
            Msg::Searched(..)
            | Msg::Related(..)
            | Msg::Incomplete(_)
            | Msg::Backfilled(_)
            | Msg::Wake
            | Msg::Terminal(_) => Effect::None,
            Msg::Timer => Effect::Ui(UiEvent::Timer),
            Msg::Process(id, event) => Effect::Ui(UiEvent::Process(id, event)),
            Msg::Net(id, event) => Effect::Ui(UiEvent::Net(id, event)),
            Msg::Resolved(id, result) if self.placing.contains_key(&id) => {
                let (session, project) = self.placing.remove(&id).unwrap();
                match result {
                    Ok(directory) => {
                        self.projection.workspace.place(session, directory, project);
                        if self.view.active == Some(session) && self.awaiting_terminal(session) {
                            self.start_terminal(session)
                        } else {
                            self.send_queued(session)
                        }
                    }
                    Err(reason) => {
                        self.fail_setup(session, reason);
                        Effect::None
                    }
                }
            }
            Msg::Resolved(id, result) if self.launching.contains_key(&id) => {
                let new = self.launching.remove(&id).unwrap();
                let result = result
                    .map_err(|reason| format!("Could not open directory · {reason}"))
                    .and_then(|directory| self.create_at(directory, new));
                let (result, effect) = match result {
                    Ok((session, effect)) => (Ok(session), effect),
                    Err(reason) => (Err(reason), Effect::None),
                };
                self.launched.push((id, result));
                effect
            }
            Msg::Resolved(id, result) if self.moving.contains_key(&id) => {
                let (session, followed) = self.moving.remove(&id).unwrap();
                let result = result.map(|directory| {
                    let from = self.projection.workspace.relocate(session, directory)?;
                    self.record(session, |s| WorkspaceCommand::MoveSession {
                        session: s.uuid,
                        cwd: s.directory.clone(),
                    });
                    Some(Move {
                        session,
                        from,
                        followed,
                    })
                });
                self.moves.push((id, result));
                Effect::None
            }
            Msg::Resolved(id, result)
                if self
                    .view
                    .opening
                    .as_ref()
                    .is_some_and(|(pending, ..)| *pending == id) =>
            {
                let (_, intent, host) = self.view.opening.take().unwrap();
                match (result, intent) {
                    (Ok(cwd), OpenIntent::Terminal(argv, split)) => {
                        return Update {
                            effect: Effect::Terminal(TerminalSpec { host, cwd, argv }, split),
                            persist: false,
                            redraw: true,
                        };
                    }
                    (Ok(path), OpenIntent::Create(new)) => match self.create_at(path, new) {
                        Ok((_, effect)) => effect,
                        Err(reason) => {
                            self.view.notice = Some(reason);
                            Effect::None
                        }
                    },
                    (Ok(path), OpenIntent::Resume) => match host {
                        Some(host) => Effect::Ui(UiEvent::ProjectResolved(host, path)),
                        None => self.open(path),
                    },
                    (Err(reason), _) => {
                        self.view.notice = Some(format!("Could not open directory · {reason}"));
                        Effect::None
                    }
                }
            }
            Msg::Agent(event) => {
                let (session, content) = match &event {
                    AgentEvent::Title { .. } => {
                        let changed = self.titles && self.projection.workspace.apply(event);
                        return Update {
                            effect: Effect::None,
                            redraw: changed,
                            persist: changed,
                        };
                    }
                    AgentEvent::Directory { .. } | AgentEvent::Signal { .. } => {
                        return Update {
                            effect: Effect::None,
                            redraw: false,
                            persist: false,
                        };
                    }
                    AgentEvent::Background { .. }
                    | AgentEvent::Context { .. }
                    | AgentEvent::Options { .. } => {
                        let saved = matches!(
                            event,
                            AgentEvent::Context { .. } | AgentEvent::Options { .. }
                        );
                        let changed = self.projection.workspace.apply(event);
                        return Update {
                            effect: Effect::None,
                            redraw: changed,
                            persist: changed && saved,
                        };
                    }
                    AgentEvent::Turn { run, change, .. } => (
                        run.session,
                        matches!(
                            change,
                            Change::Item(_) | Change::Delta { .. } | Change::Final { .. }
                        ),
                    ),
                    AgentEvent::History { session, .. } => (*session, false),
                };
                let finished = matches!(
                    &event,
                    AgentEvent::Turn {
                        change: Change::Finished(_),
                        ..
                    }
                );
                let failure = match &event {
                    AgentEvent::History { result, .. } => Some(result.as_ref().err().cloned()),
                    _ => None,
                };
                return self.apply_content(session, content, finished, failure, persist, |ws| {
                    ws.apply(event)
                });
            }
            Msg::Stored(page) => {
                let failure = page.failed.as_ref().map(|error| match error {
                    naive_core::PageFailure::Read(reason)
                    | naive_core::PageFailure::Unsupported(reason) => reason.clone(),
                });
                return self.apply_content(
                    page.session,
                    false,
                    false,
                    Some(failure),
                    persist,
                    |ws| ws.apply_stored(page),
                );
            }
            Msg::Synced(rows) => {
                let had_focus = self.view.active.is_some();
                redraw = self.sync(rows);
                if had_focus && self.view.active.is_none() {
                    let effect = self.focus_recent();
                    self.notify("Session deleted in another Naive window".into());
                    effect
                } else {
                    self.refresh_history()
                }
            }
            Msg::StorageFailed => {
                self.storage_failed = true;
                self.workspace_mut().set_local_history(false);
                for i in 0..self.sessions().len() {
                    let s = &self.sessions()[i];
                    if s.syncing {
                        let id = s.id;
                        self.workspace_mut().set_syncing(id, false)
                    }
                }
                self.refresh_history()
            }
            Msg::BackendCapabilities(provider, capabilities) => {
                self.projection
                    .local
                    .capabilities
                    .insert(provider, capabilities);
                Effect::None
            }
            Msg::BackendOptions(provider, options) => {
                let unknown = self.option_defaults.get(&provider).and_then(|defaults| {
                    defaults.values.iter().find(|(id, value)| {
                        !naive_core::accepts(&options, id, value)
                            && (!defaults.inherited.contains(*id)
                                || naive_core::offers(&options, id))
                    })
                });
                if let Some((id, _)) = unknown.filter(|(id, _)| !naive_core::offers(&options, id)) {
                    self.view.notice = Some(format!("{provider} has no option \"{id}\""));
                } else if let Some((id, value)) = unknown {
                    self.view.notice = Some(format!("{provider} has no {id} \"{value}\""));
                }
                self.projection.local.options.insert(provider, options);
                Effect::None
            }
            Msg::Disconnected(provider, reason) => {
                self.projection
                    .workspace
                    .disconnected(&provider, &self.default_backend, &reason);
                if self
                    .view
                    .active
                    .is_some_and(|id| self.backend(id) == provider)
                {
                    self.view.notice = Some(reason.clone());
                }
                self.mark_current_read();
                self.projection.local.offline.insert(provider, reason);
                Effect::None
            }
            Msg::Discovered(..) | Msg::Resolved(..) => {
                return Update {
                    effect: Effect::None,
                    redraw: false,
                    persist: false,
                };
            }
        };
        Update {
            effect,
            redraw,
            persist,
        }
    }

    fn apply_content(
        &mut self,
        session: SessionId,
        content: bool,
        finished: bool,
        history: Option<Option<String>>,
        persist: bool,
        apply: impl FnOnce(&mut Workspace) -> bool,
    ) -> Update {
        let history_event = history.is_some();
        let failure = history.flatten();
        let visible = self.view.float.is_some()
            || self.view.active == Some(session)
            || self
                .view
                .windows
                .visible
                .iter()
                .any(|&id| self.window_session(id).is_some_and(|s| s.id == session));
        let older = self
            .projection
            .workspace
            .get(session)
            .is_some_and(|s| s.loading_older);
        let before = self
            .projection
            .workspace
            .get(session)
            .map_or(0, |s| s.turns.len());
        let empty = self
            .projection
            .workspace
            .get(session)
            .is_none_or(|s| s.turns.len() == usize::from(s.active_turn().is_some()));
        if history_event {
            if self.view.prefetching == Some(session) {
                self.view.prefetching = None;
            }
            if older
                && self.view.active == Some(session)
                && let Some(reason) = &failure
            {
                self.notify(format!("Could not load older turns · {reason}"))
            }
        }
        let applied = apply(&mut self.projection.workspace);
        if applied
            && history_event
            && let Some(action) = self
                .projection
                .workspace
                .get(session)
                .and_then(Session::remaining_history)
        {
            return Update {
                effect: Effect::Agent(action),
                redraw: false,
                persist: false,
            };
        }
        let loaded = history_event
            && self
                .projection
                .workspace
                .get(session)
                .is_some_and(|s| s.history == History::Ready && (!older || !s.older_failed));
        if applied
            && loaded
            && self.view.active == Some(session)
            && self.current().is_some_and(|s| s.older_failed)
        {
            self.notify(failure.unwrap_or_else(|| "Some earlier turns are unavailable".into()));
        }
        if applied && self.view.active == Some(session) && (finished || loaded) {
            self.mark_current_read();
        }
        if applied && loaded {
            if older {
                self.prepend_positions(
                    session,
                    self.sessions()[session.index()].turns.len() - before,
                );
            } else if empty {
                self.resolve_anchor(session);
            }
        }
        if applied && (finished || loaded) {
            self.touch_history(session);
        }
        let redraw = applied && (visible || !content);
        let effect = if applied && loaded {
            self.refresh_history()
        } else {
            Effect::None
        };
        Update {
            effect,
            persist,
            redraw,
        }
    }
    fn needs_title(&self, id: SessionId) -> bool {
        self.titles
            && self
                .projection
                .workspace
                .get(id)
                .is_some_and(|s| s.conversation.is_none() && s.title.is_none())
    }

    /// Continue a turn that kept running while no client was attached.
    pub fn adopt(&mut self, id: SessionId, live: LiveTurn) -> Option<RunId> {
        if !self.claim_row(id) {
            return None;
        }
        self.projection.workspace.adopt(id, live)
    }

    /// Project a daemon turn without claiming the SQLite row or taking this
    /// client's draft. Readdress subsequent agent events to the returned run.
    pub fn observe_turn(&mut self, id: SessionId, live: SharedLiveTurn) -> Option<RunId> {
        live.adopt(&mut self.projection.workspace, id)
    }

    /// Apply a broadcast follow-up to the local run returned by observe_turn.
    /// The daemon already sent it, so no agent effect is dispatched.
    pub fn observe_steer(&mut self, run: RunId, text: String, origin: Option<Origin>) -> bool {
        let workspace = &mut self.projection.workspace;
        if !workspace
            .get(run.session)
            .is_some_and(|s| s.is_latest_run(run))
        {
            return false;
        }
        workspace.steer(run.session, Some(text), origin).is_some()
    }

    /// Every slot by index, including those of deleted sessions.
    pub fn sessions(&self) -> &[Session] {
        self.projection.workspace.sessions()
    }

    pub fn live_sessions(&self) -> impl DoubleEndedIterator<Item = &Session> {
        self.sessions().iter().filter(|s| !s.deleted)
    }

    fn focus_new(&mut self, id: SessionId) -> Effect {
        let effect = self.focus(id);
        self.focus_panel(self.panels.prompt());
        self.view.mode = Mode::Insert;
        effect
    }

    /// A thread belongs to one session, even after a backend switch.
    fn unowned(&self, reference: &ConversationRef, host: Option<&str>) -> Result<(), String> {
        let id = &reference.native_id;
        if id.trim().is_empty() || id.contains(char::is_control) {
            return Err("Expected a conversation ID".into());
        }
        let owned = self
            .live_sessions()
            .filter(|s| s.host.as_deref() == host)
            .any(|s| {
                s.conversation.as_ref() == Some(reference)
                    || s.previous_conversations
                        .iter()
                        .any(|old| &old.conversation == reference)
            });
        if owned {
            return Err("Conversation already belongs to a session".into());
        }
        Ok(())
    }

    /// Create a session that further input cannot cancel. The result arrives
    /// through `take_launched` under the returned token.
    pub fn launch(&mut self, path: PathBuf, new: NewSession) -> Result<(u64, Effect), String> {
        if let Some(reference) = &new.conversation {
            self.unowned(reference, new.host.as_deref())?;
        }
        self.serial += 1;
        self.launching.insert(self.serial, new);
        Ok((self.serial, Effect::Open(self.serial, path)))
    }

    pub fn take_launched(&mut self) -> Vec<(u64, Result<SessionId, String>)> {
        std::mem::take(&mut self.launched)
    }

    pub fn clear_focus(&mut self) {
        self.view.active = None;
    }
    pub fn workspace(&self) -> &Workspace {
        &self.projection.workspace
    }
    /// For host state and incoming projections. UI actions go through App to record intent.
    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.projection.workspace
    }
    pub fn visible_sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.view
            .windows
            .visible
            .iter()
            .filter_map(|&id| self.window_session(id).map(|s| s.id))
            .chain(self.current().map(|s| s.id))
    }
    fn create_at(
        &mut self,
        directory: PathBuf,
        new: NewSession,
    ) -> Result<(SessionId, Effect), String> {
        self.create_shared(directory, new, None)
    }
    pub fn create_shared(
        &mut self,
        directory: PathBuf,
        new: NewSession,
        uuid: Option<Uuid>,
    ) -> Result<(SessionId, Effect), String> {
        if let Some(reference) = &new.conversation {
            self.unowned(reference, new.host.as_deref())?;
        }
        let backend = new
            .backend
            .as_deref()
            .unwrap_or_else(|| self.default_for(new.host.as_deref()));
        if !self.valid_options(
            self.catalog(new.host.as_deref()),
            backend,
            None,
            &new.options,
        ) {
            return Err("These options are no longer available".into());
        }
        let draft = new.prompt.unwrap_or_default();
        if !draft.trim().is_empty()
            && let Some(reason) = self.catalog(new.host.as_deref()).offline.get(backend)
        {
            return Err(reason.clone());
        }
        let existing_thread = new.conversation.is_some();
        if let Some(parent) = new.parent
            && self
                .workspace()
                .get(parent)
                .is_none_or(|s| s.host != new.host)
        {
            return Err("Parent belongs to another host".into());
        }
        let id = self.projection.workspace.restore_on_host(
            new.host,
            directory.clone(),
            Record {
                uuid,
                conversation: new.conversation,
                stage: new.stage,
                title: new.title,
                links: new.links,
                parent: new.parent,
                project: new.project.filter(|project| *project != directory),
                backend: new.backend,
                options: new.options,
                pending: new.prepare,
                draft,
                ..Record::new()
            },
        );
        self.record_creation(id);
        if new.prepare {
            self.setup_events.push(SetupEvent::Created(id));
        }
        let effect = match (existing_thread, new.background) {
            (true, true) => Effect::None,
            (true, false) => self.focus(id),
            (false, background) => self.start(id, background),
        };
        Ok((id, effect))
    }

    /// Show a new session unless it belongs in the background, and send its prompt.
    fn start(&mut self, id: SessionId, background: bool) -> Effect {
        let session = &self.projection.workspace.sessions()[id.index()];
        let (send, prepare) = (!session.draft.trim().is_empty(), session.setup.is_some());
        if !background {
            let effect = self.focus_new(id);
            return if send {
                self.dispatch(Command::SubmitDraft(id))
            } else {
                effect
            };
        }
        if !send || !self.claim(id) {
            return Effect::None;
        }
        if !prepare {
            return self.send(id);
        }
        self.queue_prompt(id, None);
        Effect::None
    }

    /// Reuse a resolved checkout. Only consume the exact draft that invoked
    /// the action, and only once creation is certain to succeed.
    pub fn create_child(
        &mut self,
        parent: SessionId,
        opts: ChildOptions,
    ) -> Result<(SessionId, Effect), String> {
        let source = self
            .projection
            .workspace
            .get(parent)
            .ok_or("Unknown session")?;
        if source.setup.is_some() {
            return Err("Prepare the working directory first or use :here".into());
        }
        let backend = opts
            .backend
            .as_deref()
            .unwrap_or_else(|| self.backend(parent));
        let conversation = opts.native_id.map(|native_id| ConversationRef {
            provider: backend.to_owned(),
            native_id,
        });
        if let Some(reference) = &conversation {
            if opts.prompt.is_some() || opts.consume.is_some() || opts.prepare {
                return Err("Open an existing conversation without a new prompt".into());
            }
            self.unowned(reference, source.host.as_deref())?;
        }
        let draft = opts.prompt.unwrap_or_default();
        if !draft.trim().is_empty()
            && let Some(reason) = self.catalog_for(parent).offline.get(backend)
        {
            return Err(reason.clone());
        }
        let mut options = if backend == self.backend(parent) {
            source.options.clone()
        } else {
            Settings::default()
        };
        options.extend(opts.options.clone());
        let resolved = self.preview_in(self.catalog_for(parent), backend, None, &options);
        if opts.options.iter().any(|(key, value)| {
            !resolved
                .iter()
                .any(|(spec, choice)| &spec.id == key && &choice.id == value)
        }) {
            return Err("These options are no longer available".into());
        }
        let (directory, project) = if opts.prepare {
            (source.project().to_owned(), None)
        } else {
            (source.directory.clone(), source.project.clone())
        };
        let host = source.host.clone();
        let existing_thread = conversation.is_some();
        let record = Record {
            conversation,
            title: opts.title,
            links: opts.links,
            parent: (!opts.detached).then_some(parent),
            project,
            pending: opts.prepare,
            backend: Some(backend.to_owned()),
            options,
            draft,
            ..Record::new()
        };
        if let Some(text) = opts.consume {
            if self.view.active != Some(parent) || source.draft != text {
                return Err("Session changed · draft preserved".into());
            }
            if !self.claim(parent) {
                return Err(self.view.notice.clone().unwrap_or_default());
            }
            self.projection.workspace.set_draft(parent, String::new());
        }
        let child = self
            .projection
            .workspace
            .restore_on_host(host, directory, record);
        self.record_creation(child);
        if opts.prepare {
            self.setup_events.push(SetupEvent::Created(child));
        }
        if existing_thread {
            let effect = if opts.background {
                self.follow_history(child)
            } else {
                self.focus_live(child)
            };
            return Ok((child, effect));
        }
        let effect = self.start(child, opts.background);
        Ok((child, effect))
    }

    /// A live snapshot can replace only the history of a single writable thread.
    pub fn focus_live(&mut self, id: SessionId) -> Effect {
        self.resume_thread(id, self.view.active != Some(id))
    }

    pub fn history_unsupported(&self, provider: &str) -> bool {
        self.projection
            .local
            .capabilities
            .get(provider)
            .is_some_and(|c| !c.history)
    }

    pub fn history_available(&self, provider: &str) -> Result<(), String> {
        let catalog = &self.projection.local;
        if let Some(reason) = catalog.offline.get(provider) {
            return Err(reason.clone());
        }
        if self.history_unsupported(provider) {
            return Err(format!("{provider} does not support history"));
        }
        Ok(())
    }

    pub fn sync_target(&self, id: SessionId) -> Result<&ConversationRef, String> {
        let s = self.workspace().get(id).ok_or("Unknown session")?;
        if s.host.is_some() {
            return Err("Sync is only available for local sessions".into());
        }
        if s.busy() || s.queued() || s.loading_older || s.history == History::Loading {
            return Err("Session is busy".into());
        }
        let conversation = s
            .conversation
            .as_ref()
            .filter(|c| !c.native_id.is_empty())
            .ok_or("Session has no saved conversation")?;
        if self.storage_failed() {
            return Err("Local history storage is unavailable".into());
        }
        if self.read_only(id) {
            return Err("Session is read-only in this window".into());
        }
        self.history_available(&conversation.provider)?;
        Ok(conversation)
    }

    pub fn begin_sync(&mut self, id: SessionId) -> Result<ConversationRef, String> {
        let conversation = self.sync_target(id)?.clone();
        if !self.claim(id) {
            return Err("Session is read-only in this window".into());
        }
        self.workspace_mut().set_syncing(id, true);
        Ok(conversation)
    }

    pub fn follow_history(&mut self, id: SessionId) -> Effect {
        self.resume_thread(id, false)
    }

    fn resume_thread(&mut self, id: SessionId, focus: bool) -> Effect {
        let Some(s) = self.projection.workspace.get(id) else {
            return Effect::None;
        };
        if s.busy()
            || s.queued()
            || !s.previous_conversations.is_empty()
            || s.conversation
                .as_ref()
                .is_none_or(|r| r.provider != self.backend(id))
            || self.catalog_for(id).offline.contains_key(self.backend(id))
        {
            return if focus { self.focus(id) } else { Effect::None };
        }
        if self.capabilities(id).is_some_and(|c| !c.history) {
            let reason = format!("{} does not support history", self.backend(id));
            let effect = if focus { self.focus(id) } else { Effect::None };
            self.notify(reason);
            return effect;
        }
        if !self.claim(id) {
            return if focus { self.focus(id) } else { Effect::None };
        }
        self.projection.workspace.unload_history(id, false);
        let mut effect = if focus {
            self.focus(id)
        } else {
            self.projection
                .workspace
                .load_history(id)
                .map_or(Effect::None, Effect::Agent)
        };
        if let Effect::Agent(Action::LoadHistory { follow, .. }) = &mut effect {
            *follow = true;
        }
        effect
    }

    pub fn promote(&mut self, id: SessionId) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.promote(id);
        self.record(id, |s| WorkspaceCommand::PromoteSession { session: s.uuid });
        self.projection.organized += 1;
        true
    }

    pub fn set_read_only(&mut self, id: SessionId, locked: bool) {
        if locked {
            self.projection.read_only.insert(id);
            if self.current().is_some_and(|s| s.id == id) {
                self.notify(state::IN_USE.into());
            }
        } else {
            self.projection.read_only.remove(&id);
        }
    }
    pub fn clear_title(&mut self, id: SessionId) -> bool {
        if self.claim(id) {
            self.projection.workspace.clear_title(id);
            self.record(id, |s| WorkspaceCommand::SetTitle {
                session: s.uuid,
                title: None,
            });
            self.projection.organized += 1;
            return true;
        }
        false
    }
    pub fn read_only(&self, id: SessionId) -> bool {
        self.reserved(id)
            || self.locks.as_ref().is_some_and(|locks| {
                self.workspace()
                    .get(id)
                    .is_some_and(|s| s.host.is_none() && locks.busy(s.uuid))
            })
    }

    pub fn set_link(&mut self, id: SessionId, key: String, state: Option<String>) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.record(id, |s| WorkspaceCommand::SetLink {
            session: s.uuid,
            key: key.clone(),
            value: state.clone(),
        });
        self.projection.workspace.set_link(id, key, state);
        self.projection.organized += 1;
        true
    }

    /// Return false and explain why if another client owns the session.
    pub fn set_stage(&mut self, id: SessionId, stage: Option<String>) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.set_stage(id, stage);
        self.record(id, |s| WorkspaceCommand::SetStage {
            session: s.uuid,
            stage: s.stage.clone(),
        });
        self.projection.organized += 1;
        true
    }

    /// Rename a session. The caller checks the title first.
    pub fn set_title(&mut self, id: SessionId, title: String) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.set_title(id, title);
        self.record(id, |s| WorkspaceCommand::SetTitle {
            session: s.uuid,
            title: s.title.clone(),
        });
        self.projection.organized += 1;
        true
    }

    /// Return false and explain why if the session has to stay. The caller
    /// decides where the focus goes next.
    pub fn delete(&mut self, id: SessionId) -> bool {
        let Some(session) = self.projection.workspace.get(id) else {
            return false;
        };
        if session.busy() || session.advertised.is_some() {
            self.notify("Session in progress · interrupt it before deleting".into());
            return false;
        }
        if !self.claim(id) {
            return false;
        }
        self.record(id, |s| WorkspaceCommand::DeleteSession { session: s.uuid });
        self.forget(id);
        self.projection.organized += 1;
        true
    }

    /// Changes with every stage, promotion or deletion that needs saving.
    pub fn organized(&self) -> u64 {
        self.projection.organized
    }

    pub fn forget(&mut self, id: SessionId) {
        if self.view.prefetching == Some(id) {
            self.view.prefetching = None;
        }
        if self.view.picker_target == Some(id) {
            self.view.picker_target = None;
        }
        if self.view.prefetch == Some(id) {
            self.view.prefetch = None;
        }
        if matches!(self.view.pending_terminal,Some((s,_)) if s==id) {
            self.view.pending_terminal = None;
        }
        self.projection.workspace.delete(id);
        self.close_windows(id);
        self.view.history_cache.retain(|&key| key != id);
        self.view.anchors.remove(&id);
        self.view.pending_anchor_ids.remove(&id);
        self.view.visits.remove(&id);
        self.view.last_focused.retain(|_, last| *last != id);
        self.view.previous = self.view.previous.filter(|previous| *previous != id);
        if self.view.active == Some(id) {
            self.view.active = None;
            self.view.mode = Mode::Normal;
        }
    }

    fn recent(&self) -> Option<SessionId> {
        self.live_sessions()
            .max_by_key(|s| (self.visited(s.id), s.updated_at, s.id.index()))
            .map(|s| s.id)
    }

    /// Return to the last session used, after the active one is gone.
    pub fn focus_recent(&mut self) -> Effect {
        self.recent().map_or(Effect::None, |id| self.focus(id))
    }

    pub fn remote_default(&mut self, host: &str, backend: Option<String>) {
        self.projection
            .remote
            .entry(host.into())
            .or_default()
            .default_backend = backend;
    }
    fn default_for(&self, host: Option<&str>) -> &str {
        self.catalog(host)
            .default_backend
            .as_deref()
            .unwrap_or(&self.default_backend)
    }
    pub fn remote_provider(
        &mut self,
        host: &str,
        name: String,
        caps: Capabilities,
        options: Vec<OptionSpec>,
        offline: Option<String>,
    ) {
        let catalog = self.projection.remote.entry(host.to_owned()).or_default();
        catalog.capabilities.insert(name.clone(), caps);
        catalog.offline.remove(&name);
        if let Some(reason) = offline {
            catalog.offline.insert(name.clone(), reason);
        }
        catalog.options.insert(name, options);
    }
    pub fn remove_providers(&mut self, host: &str) {
        self.projection.remote.remove(host);
    }
    fn catalog(&self, host: Option<&str>) -> &Catalog {
        static EMPTY: std::sync::LazyLock<Catalog> = std::sync::LazyLock::new(Catalog::default);
        match host {
            None => &self.projection.local,
            Some(host) => self.projection.remote.get(host).unwrap_or(&EMPTY),
        }
    }
    fn catalog_for(&self, id: SessionId) -> &Catalog {
        self.catalog(self.sessions()[id.index()].host.as_deref())
    }
    pub fn providers(&self) -> impl Iterator<Item = (&str, Capabilities, &[OptionSpec])> {
        self.projection
            .local
            .capabilities
            .iter()
            .map(|(name, &caps)| {
                (
                    name.as_str(),
                    caps,
                    self.projection
                        .local
                        .options
                        .get(name)
                        .map_or(&[][..], Vec::as_slice),
                )
            })
    }
    pub fn capabilities(&self, id: SessionId) -> Option<&Capabilities> {
        self.catalog_for(id).capabilities.get(self.backend(id))
    }

    /// The active turn available to interrupt through a key or a click.
    pub fn interrupt_target(&self) -> Option<RunId> {
        self.interruptible(self.view.active?)
    }

    /// The active turn of any session, unless its provider cannot stop it.
    pub fn interruptible(&self, id: SessionId) -> Option<RunId> {
        let run = self.projection.workspace.get(id)?.active_turn()?.id;
        self.capabilities(run.session)
            .is_none_or(|c| c.interrupt)
            .then_some(run)
    }

    /// The option values that the next prompt will use. Empty until the backend
    /// has connected.
    pub fn options(&self, id: SessionId) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_options(self.backend(id), Some(id), &Settings::new())
    }

    /// Resolve a proposed selection without switching agents or mutating a session.
    pub fn preview_options(
        &self,
        backend: &str,
        id: Option<SessionId>,
        overrides: &Settings,
    ) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_in(
            id.map_or(&self.projection.local, |id| self.catalog_for(id)),
            backend,
            id,
            overrides,
        )
    }
    /// Preview a fresh session on a mounted host.
    pub fn preview_options_on(
        &self,
        host: &str,
        backend: &str,
        overrides: &Settings,
    ) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_in(self.catalog(Some(host)), backend, None, overrides)
    }
    fn preview_in<'a>(
        &'a self,
        catalog: &'a Catalog,
        backend: &str,
        id: Option<SessionId>,
        overrides: &Settings,
    ) -> Vec<(&'a OptionSpec, &'a OptionChoice)> {
        let Some(specs) = catalog.options.get(backend) else {
            return Vec::new();
        };
        let mut layers = vec![overrides];
        if let Some(session) = id.and_then(|id| self.projection.workspace.get(id)) {
            if session.provider_or(self.default_for(session.host.as_deref())) == backend {
                layers.push(&session.options);
            } else {
                layers.extend(session.provider_options.get(backend));
            }
        }
        layers.extend(self.option_defaults.get(backend).map(|d| &d.values));
        naive_core::resolve(specs, &layers)
    }

    pub fn change_backend(
        &mut self,
        session: SessionId,
        backend: String,
        remember: bool,
        options: Settings,
    ) -> Option<Effect> {
        let switching = self.backend(session) != backend;
        if !switching && options.is_empty() {
            return Some(Effect::None);
        }
        if !self.claim(session) {
            return None;
        }
        let source = (remember || !switching).then_some(session);
        if !self.valid_options(self.catalog_for(session), &backend, source, &options) {
            self.view.notice = Some("These options are no longer available".into());
            return None;
        }
        if switching
            && !self
                .projection
                .workspace
                .set_backend(session, backend, remember)
        {
            self.view.notice =
                Some("Wait for the current turn to finish before switching agents".into());
            return None;
        }
        for (key, value) in options {
            self.projection.workspace.set_option(session, key, value);
        }
        self.record_backend(session, remember);
        if !switching {
            return Some(Effect::None);
        }
        if let Some(error) = self.catalog_for(session).offline.get(self.backend(session)) {
            self.view.notice = Some(error.clone());
        } else if self.capabilities(session).is_none() {
            return Some(Effect::Connect(
                self.backend(session).to_owned(),
                self.sessions()[session.index()].host.clone(),
            ));
        }
        Some(Effect::None)
    }
    fn valid_options(
        &self,
        catalog: &Catalog,
        backend: &str,
        id: Option<SessionId>,
        options: &Settings,
    ) -> bool {
        if options.is_empty() {
            return true;
        }
        let resolved = self.preview_in(catalog, backend, id, options);
        options.iter().all(|(key, value)| {
            resolved
                .iter()
                .any(|(spec, choice)| &spec.id == key && &choice.id == value)
        })
    }

    /// What to send with a prompt. Pass on values that the backend has not
    /// listed, so that it can apply or reject them.
    pub fn settings(&self, id: SessionId) -> Settings {
        let backend = self.backend(id);
        let defaults = self.option_defaults.get(backend);
        let mut settings = defaults.map(|d| d.values.clone()).unwrap_or_default();
        if let Some(session) = self.projection.workspace.get(id) {
            settings.extend(session.options.clone());
        }
        if let Some(specs) = self.catalog_for(id).options.get(backend) {
            let listed = self.options(id);
            settings.retain(|option, _| {
                !naive_core::offers(specs, option)
                    || listed
                        .iter()
                        .any(|(spec, _)| spec.strict && spec.id == *option)
            });
            for (spec, choice) in listed {
                settings
                    .entry(spec.id.clone())
                    .or_insert_with(|| choice.id.clone());
            }
        }
        settings
    }

    pub fn backend(&self, id: SessionId) -> &str {
        self.projection
            .workspace
            .get(id)
            .map_or(&self.default_backend, |s| {
                s.provider_or(self.default_for(s.host.as_deref()))
            })
    }

    pub fn current(&self) -> Option<&Session> {
        self.projection.workspace.get(self.view.active?)
    }

    /// A second conversation can be mounted alongside the focused one.
    pub fn window_session(&self, id: PanelId) -> Option<&Session> {
        match self.panels.window(id).map(|view| view.resource) {
            Some(ResourceId::Conversation(session)) => self.projection.workspace.get(session),
            Some(_) => None,
            None => self.current(),
        }
    }

    pub fn adjacent_session(&self, step: isize) -> Option<SessionId> {
        let sessions: Vec<_> = self.live_sessions().map(|s| s.id).collect();
        let index = sessions
            .iter()
            .position(|id| Some(*id) == self.view.active)?;
        let offset = step.rem_euclid(sessions.len() as isize) as usize;
        Some(sessions[(index + offset) % sessions.len()])
    }

    /// Index suffixes once when naming an entire workspace. Repeated sessions
    /// in one project must not make that project's own suffix ambiguous. Every
    /// host has its own names.
    pub fn project_labels(&self) -> ProjectLabels<'_> {
        let mut labels = HashMap::new();
        let mut counts = HashMap::new();
        for session in self.live_sessions() {
            let (host, path) = (session.host.as_deref(), session.project());
            if labels
                .insert((host, path), path.to_string_lossy())
                .is_none()
            {
                for base in path.ancestors().skip(1) {
                    if let Ok(suffix) = path.strip_prefix(base) {
                        *counts.entry((host, suffix)).or_insert(0usize) += 1;
                    }
                }
            }
        }
        for (&(host, path), label) in &mut labels {
            for base in path.ancestors().skip(1) {
                if let Ok(suffix) = path.strip_prefix(base)
                    && counts.get(&(host, suffix)) == Some(&1)
                {
                    *label = suffix.to_string_lossy();
                    break;
                }
            }
        }
        labels
    }

    /// Use the shortest distinct suffix on its host, e.g. "client/app" and "server/app".
    pub fn label<'a>(&self, session: &'a Session) -> std::borrow::Cow<'a, str> {
        let path = session.project();
        for base in path.ancestors().skip(1) {
            if let Ok(suffix) = path.strip_prefix(base)
                && !self
                    .live_sessions()
                    .filter(|other| other.host == session.host)
                    .any(|other| other.project() != path && other.project().ends_with(suffix))
            {
                return suffix.to_string_lossy();
            }
        }
        path.to_string_lossy()
    }

    pub fn close_float(&mut self) {
        self.view.opening = None;
        self.view.scan = None;
        self.view.float = None;
        self.view.picker_target = None;
    }

    pub fn open_float(&mut self, mut float: Float) {
        self.close_float();
        self.view.floats += 1;
        float.id = FloatId(self.view.floats);
        self.view.float = Some(float);
    }

    /// Only the latest discovery reports its projects.
    pub fn discover(&mut self) -> Effect {
        self.serial += 1;
        self.view.scan = Some(self.serial);
        Effect::Discover(self.serial)
    }

    pub fn scan_host(&self, id: u64) -> Option<&str> {
        self.view.scans.get(&id).map(String::as_str)
    }
    pub fn discover_on(&mut self, host: String) -> (u64, Effect) {
        self.serial += 1;
        self.view.scans.insert(self.serial, host);
        (self.serial, Effect::Discover(self.serial))
    }
    pub fn open_host(&self, token: u64) -> Option<&str> {
        if let Some(new) = self.launching.get(&token) {
            return new.host.as_deref();
        }
        if let Some((id, _)) = self.moving.get(&token) {
            return self.sessions()[id.index()].host.as_deref();
        }
        self.view
            .opening
            .as_ref()
            .filter(|(id, ..)| *id == token)
            .and_then(|(_, _, host)| host.as_deref())
    }
    pub fn resolve(&mut self, path: PathBuf, intent: OpenIntent) -> Effect {
        let host = match &intent {
            OpenIntent::Create(new) => new.host.clone(),
            OpenIntent::Terminal(..) => self.current().and_then(|s| s.host.clone()),
            _ => None,
        };
        self.resolve_on_host(path, intent, host)
    }
    pub fn resolve_on_host(
        &mut self,
        path: PathBuf,
        intent: OpenIntent,
        host: Option<String>,
    ) -> Effect {
        if let OpenIntent::Terminal(argv, placement) = &intent
            && placement.fresh()
            && self
                .current()
                .is_some_and(|s| s.host == host && s.directory == path && s.setup.is_none())
        {
            return Effect::Terminal(
                TerminalSpec {
                    host,
                    cwd: path,
                    argv: argv.clone(),
                },
                *placement,
            );
        }
        if let OpenIntent::Terminal(argv, split) = &intent
            && !split.fresh()
            && let Some(live) = self
                .terminals
                .iter()
                .find(|t| t.spec.host == host && t.spec.cwd == path && &t.spec.argv == argv)
        {
            return Effect::Terminal(live.spec.clone(), *split);
        }
        self.serial += 1;
        self.view.opening = Some((self.serial, intent, host));
        Effect::Open(self.serial, path)
    }

    pub fn take_setup_events(&mut self) -> Vec<SetupEvent> {
        std::mem::take(&mut self.setup_events)
    }

    pub fn begin_setup(&mut self, id: SessionId) -> bool {
        self.projection
            .workspace
            .get(id)
            .is_some_and(|s| s.setup.is_some())
            && self.claim(id)
            && self.projection.workspace.begin_setup(id)
    }

    pub fn report_setup(&mut self, id: SessionId, step: String) {
        self.projection.workspace.report_setup(id, step);
    }

    /// The session stays open, so its draft survives and the setup can run again.
    pub fn fail_setup(&mut self, id: SessionId, reason: String) {
        self.projection.workspace.fail_setup(id, reason);
    }

    /// Give a session the directory it waits for. Late results change nothing.
    pub fn place(&mut self, id: SessionId, path: PathBuf, project: Option<PathBuf>) -> Effect {
        if self.commands.is_some() {
            self.notify("naive.sessions.place is only available in the daemon (current role: client); wrap in naive.on_daemon(...)".into());
            return Effect::None;
        }
        if self
            .projection
            .workspace
            .get(id)
            .is_none_or(|s| s.setup.is_none())
        {
            return Effect::None;
        }
        self.serial += 1;
        self.placing.insert(self.serial, (id, project));
        Effect::Open(self.serial, path)
    }

    /// Move a session that is already working somewhere. A running turn keeps
    /// the directory it started in. The result arrives in `take_moves` under
    /// the returned token.
    pub fn relocate(
        &mut self,
        id: SessionId,
        path: PathBuf,
        followed: bool,
    ) -> Result<(u64, Effect), String> {
        if self
            .projection
            .workspace
            .get(id)
            .is_none_or(|s| s.deleted || s.setup.is_some())
        {
            return Err("This session has no directory yet".into());
        }
        if !self.claim(id) {
            return Err("This session is in use elsewhere".into());
        }
        self.serial += 1;
        self.moving.insert(self.serial, (id, followed));
        Ok((self.serial, Effect::Open(self.serial, path)))
    }

    /// Finished moves. A session that was already there has nothing to tell.
    pub fn take_moves(&mut self) -> Vec<(u64, Result<Option<Move>, String>)> {
        std::mem::take(&mut self.moves)
    }

    fn send_queued(&mut self, id: SessionId) -> Effect {
        if !self
            .projection
            .workspace
            .get(id)
            .is_some_and(Session::queued)
        {
            return Effect::None;
        }
        if let Some(error) = self.catalog_for(id).offline.get(self.backend(id)) {
            self.view.notice = Some(error.clone());
            self.projection.workspace.restore_queued(id);
            return Effect::None;
        }
        self.send(id)
    }

    /// Send to an existing conversation without focusing it or consuming its draft.
    pub fn follow_up(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if self.projection.workspace.get(id).is_none_or(|s| {
            s.deleted || s.conversation.is_none() || s.busy() || s.history != History::Ready
        }) || self.catalog_for(id).offline.contains_key(self.backend(id))
            || !self.claim(id)
        {
            return Effect::None;
        }
        let Some(mut submission) = self.projection.workspace.follow_up(id, text, origin) else {
            return Effect::None;
        };
        submission.options = self.settings(id);
        self.submission(submission)
    }

    /// Whether another message can join this session's running turn.
    pub fn steerable(&self, id: SessionId) -> bool {
        self.projection
            .workspace
            .get(id)
            .is_some_and(Session::steerable)
            && self.capabilities(id).is_some_and(|c| c.steer)
            && !self.read_only(id)
    }

    /// Add to a running turn without focusing it or consuming its draft.
    pub fn steer(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if !self.steerable(id) {
            return Effect::None;
        }
        self.projection
            .workspace
            .steer(id, Some(text), origin)
            .map_or(Effect::None, Effect::Agent)
    }

    pub fn load_older(&mut self, id: SessionId, limit: usize) -> Effect {
        self.projection
            .workspace
            .load_older_page(id, limit)
            .map_or(Effect::None, Effect::Agent)
    }

    pub fn submit_shared(&mut self, id: SessionId, text: String, origin: Option<Origin>) -> Effect {
        if !self.claim(id) {
            return Effect::None;
        }
        if self.sessions()[id.index()].setup.is_some() {
            if self.sessions()[id.index()].queued() {
                return Effect::None;
            }
            self.projection.workspace.set_draft(id, text);
            self.queue_prompt(id, origin);
            return Effect::None;
        }
        let Some(mut submission) = self.projection.workspace.follow_up(id, text, origin) else {
            return Effect::None;
        };
        if self.needs_title(id) {
            submission.title_seed = naive_core::title_from_prompt(&submission.text);
        }
        submission.options = self.settings(id);
        self.submission(submission)
    }
    fn send(&mut self, id: SessionId) -> Effect {
        if self.capabilities(id).is_some_and(|c| c.steer)
            && let Some(action) = self.projection.workspace.steer(id, None, None)
        {
            return Effect::Agent(action);
        }
        let Some(mut submission) = self.projection.workspace.submit(id) else {
            return Effect::None;
        };
        if self.needs_title(id) {
            submission.title_seed = naive_core::title_from_prompt(&submission.text);
        }
        submission.options = self.settings(id);
        self.submission(submission)
    }

    pub fn notify(&mut self, message: String) {
        self.view.notice = Some(message);
    }

    /// Only resolved directories enter the workspace. Never change the process cwd.
    pub fn open(&mut self, directory: PathBuf) -> Effect {
        let id = self
            .view
            .last_focused
            .get(&directory)
            .copied()
            .unwrap_or_else(|| {
                let count = self.sessions().len();
                let id = self.projection.workspace.open(directory);
                if id.index() == count {
                    self.record_creation(id);
                }
                id
            });
        self.focus(id)
    }

    pub(crate) fn visit(&mut self, id: SessionId) {
        self.view.visit_serial += 1;
        self.view.visits.insert(id, self.view.visit_serial);
    }

    /// Higher for sessions used more recently. Zero before the first visit.
    pub fn visited(&self, id: SessionId) -> u64 {
        self.view.visits.get(&id).copied().unwrap_or_default()
    }

    /// The session to preload. A dialog has its own, dropped when it closes.
    pub fn set_prefetch(&mut self, session: Option<SessionId>) {
        if self.view.float.is_some() {
            self.view.picker_target = session;
        } else {
            self.view.prefetch = session;
        }
    }

    pub fn prefetching(&self) -> Option<SessionId> {
        self.view.prefetching
    }

    pub fn cancel_prefetch(&mut self, id: SessionId) {
        if self.view.prefetching == Some(id) {
            self.view.prefetching = None;
        }
        self.projection.workspace.cancel_history(id);
    }

    pub fn prefetch_candidate(&self) -> Option<SessionId> {
        if self.view.float.is_some() {
            self.view.picker_target
        } else {
            self.view.prefetch
        }
    }

    fn can_read_history(&self, id: SessionId) -> bool {
        (self.locks.is_some() && self.workspace().get(id).is_some_and(|s| s.host.is_none()))
            || !self.catalog_for(id).offline.contains_key(self.backend(id))
    }

    pub fn prefetch_target(&self) -> Option<SessionId> {
        let id = self.prefetch_candidate()?;
        let s = self.projection.workspace.get(id)?;
        (self.view.active != Some(id)
            && s.outdated()
            && self.can_read_history(id)
            && !self
                .view
                .prefetching
                .and_then(|id| self.projection.workspace.get(id))
                .is_some_and(|s| s.history == History::Loading))
        .then_some(id)
    }

    /// Keep recent conversations hot. Live sessions and the one on screen are pinned.
    fn touch_history(&mut self, id: SessionId) {
        const CAPACITY: usize = 8;
        self.view.history_cache.retain(|&key| key != id);
        self.view.history_cache.push(id);
        while self.view.history_cache.len() > CAPACITY {
            let Some(i) = self.view.history_cache.iter().position(|&key| {
                key != id
                    && Some(key) != self.view.active
                    && !self
                        .view
                        .windows
                        .visible
                        .iter()
                        .any(|&id| self.window_session(id).is_some_and(|s| s.id == key))
                    && self.projection.workspace.get(key).is_none_or(|s| {
                        !s.busy() && !s.loading_older && s.history != History::Loading
                    })
            }) else {
                break;
            };
            let key = self.view.history_cache.remove(i);
            let anchor = self.anchor(key);
            let item = anchor
                .and_then(|a| {
                    self.projection
                        .workspace
                        .get(key)?
                        .turns
                        .get(a.turn)?
                        .items
                        .get(a.item.checked_sub(1)?)
                })
                .map(|i| i.id.clone());
            let positioned = anchor.is_some()
                || self
                    .panels
                    .views_mut()
                    .any(|v| v.resource == ResourceId::Conversation(key) && v.anchor.is_some());
            if self.projection.workspace.unload_history(key, positioned)
                && let Some(item) = item
            {
                self.view.pending_anchor_ids.insert(key, item);
            }
        }
    }

    fn earlier(&mut self, id: SessionId, anchor: Option<Anchor>) -> Effect {
        if self.view.active == Some(id)
            && anchor.is_some_and(|a| a.turn < 3)
            && self.can_read_history(id)
            && let Some(action) = self.projection.workspace.load_older(id)
        {
            return Effect::Agent(action);
        }
        Effect::None
    }

    /// Read a conversation without focusing its session.
    pub fn load_history(&mut self, id: SessionId) -> Effect {
        if !self.can_read_history(id) {
            return Effect::None;
        }
        self.projection
            .workspace
            .load_recent(id, 4)
            .map_or(Effect::None, Effect::Agent)
    }

    pub fn mark_focused_read(&mut self) {
        if let Some(s) = self
            .current()
            .filter(|s| s.advertised.is_none() && s.summary.unread())
        {
            self.record(s.id, |s| WorkspaceCommand::MarkRead {
                session: s.uuid,
                completed_at: s.summary.completed_at,
            });
        }
        self.mark_current_read();
    }

    fn mark_current_read(&mut self) {
        if let Some(s) = self.current() {
            self.projection
                .workspace
                .mark_read(s.id, s.summary.completed_at);
        }
    }

    fn focus(&mut self, id: SessionId) -> Effect {
        let Some(session) = self.projection.workspace.get(id) else {
            return Effect::None;
        };
        if session.host.is_none() {
            self.view
                .last_focused
                .insert(session.project().to_owned(), id);
        }
        self.remember_capture();
        self.close_float();
        self.panels.select_draft(id);
        if self.view.active != Some(id) {
            let left = self.view.active.replace(id).or(self.view.previous);
            self.view.previous = left.filter(|left| *left != id);
        }
        self.visit(id);
        self.touch_history(id);
        self.mark_focused_read();
        self.view.windows.visible.clear();
        self.view.windows.pending_prompt = false;
        self.panels.set_transcript(None);
        self.focus_panel(self.panels.native_transcript());
        self.view.mode = Mode::Normal;
        self.view.notice = if self.reserved(id) {
            Some("Agent in shared workspace · read only".into())
        } else {
            self.locks
                .as_ref()
                .is_some_and(|locks| {
                    self.workspace()
                        .get(id)
                        .is_some_and(|s| s.host.is_none() && locks.busy(s.uuid))
                })
                .then(|| state::IN_USE.into())
        };
        let start = self
            .on_enter
            .as_ref()
            .map(|enter| enter(self.current().unwrap()));
        self.view.pending_terminal = None;
        match start {
            Some(Ok(SessionStart::Terminal(argv))) => {
                if !self.prepare_terminal(id) {
                    return Effect::None;
                }
                self.view.pending_terminal = Some((id, argv));
                self.focus_panel(self.panels.prompt());
                self.view.mode = Mode::Insert;
                self.start_terminal(id)
            }
            Some(Ok(SessionStart::Idle)) => Effect::None,
            Some(Err(error)) => {
                self.notify(error);
                self.connect_agent(id)
            }
            _ => self.connect_agent(id),
        }
    }

    fn lifecycle(&mut self, event: Event) {
        self.terminal_revision += 1;
        if let Some(listener) = &self.listener {
            match listener(event) {
                Ok(released) => {
                    for key in released {
                        let _ = self.release_window(&key);
                    }
                }
                Err(error) => self.notify(error),
            }
        }
    }

    pub fn edit_session(&mut self) -> Effect {
        let Some(id) = self.view.active else {
            return Effect::None;
        };
        self.view.pending_terminal = None;
        self.focus_panel(self.panels.prompt());
        self.view.mode = Mode::Insert;
        self.connect_agent(id)
    }

    pub fn awaiting_terminal(&self, id: SessionId) -> bool {
        self.view
            .pending_terminal
            .as_ref()
            .is_some_and(|(owner, _)| *owner == id)
    }

    pub fn start_terminal(&mut self, id: SessionId) -> Effect {
        if !self.awaiting_terminal(id) {
            return Effect::None;
        }
        let session = self.projection.workspace.get(id).unwrap();
        if session.setup.is_some() {
            return Effect::None;
        }
        let (_, argv) = self.view.pending_terminal.take().unwrap();
        Effect::Terminal(
            TerminalSpec {
                host: session.host.clone(),
                cwd: session.directory.clone(),
                argv,
            },
            TerminalPlacement::Startup,
        )
    }

    pub fn connect_agent(&mut self, id: SessionId) -> Effect {
        if self.can_read_history(id)
            && let Some(action) = self.projection.workspace.load_history(id)
        {
            return Effect::Agent(action);
        }
        if let Some(error) = self.catalog_for(id).offline.get(self.backend(id)) {
            self.view.notice = Some(error.clone());
            return Effect::None;
        }
        if self.capabilities(id).is_none() {
            return Effect::Connect(
                self.backend(id).to_owned(),
                self.sessions()[id.index()].host.clone(),
            );
        }
        Effect::None
    }

    /// Keep undo boundaries for plugin edits without treating external replacements as typing.
    pub fn edit_draft(&mut self, session: SessionId, text: String) -> Effect {
        let Some(current) = self.projection.workspace.get(session) else {
            return self.dispatch(Command::SetDraft { session, text });
        };
        let mut before = self.take_draft_edits(current);
        let previous = current.draft.clone();
        let effect = self.dispatch(Command::SetDraft { session, text });
        let current = self.projection.workspace.get(session).unwrap();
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

    pub fn dispatch(&mut self, command: Command) -> Effect {
        if !matches!(command, Command::Prefetch(_) | Command::FillHistory { .. }) {
            self.view.notice = None;
        }
        match command {
            Command::EnterTerminal(id) => self.enter_terminal(id),
            Command::ScrollTerminal(..) => {}
            Command::ToggleTerminal => self.lifecycle(Event::TerminalToggle(self.view.active)),
            Command::Quit => return Effect::Quit,
            Command::Normal
                if self.view.mode == Mode::Terminal
                    || (self.panel() == self.panels.prompt() && self.field_focused()) =>
            {
                self.view.mode = Mode::Normal
            }
            Command::Normal if self.focused_list().is_some() && self.visual_selection() => {
                self.panels.set_anchor(self.panel(), None);
            }
            Command::Normal => {
                self.view.mode = Mode::Normal;
                let owner = self.panels.owner(self.panel());
                let independent = self.panels.window(owner).is_some_and(|view| {
                    matches!(
                        view.resource,
                        ResourceId::Plugin(..) | ResourceId::Terminal(_)
                    )
                });
                if !independent {
                    self.focus_panel(self.panels.transcript());
                }
            }
            Command::FocusPanel(panel) => self.focus_panel(panel),
            Command::ScrollPanel {
                panel,
                step,
                height,
            } => self.panels.scroll(panel, step, height),
            Command::EditField(id) => {
                if self.panels.get(id).is_some_and(|p| p.input.is_some()) {
                    self.focus_panel(id);
                    self.view.mode = Mode::Insert;
                }
            }
            Command::SetField(id, text) => self.panels.edit(id, text),
            Command::ScrollList(panel, step) => {
                if let Some(list) = self.panels.list_mut(panel) {
                    list.wheel = Some(list.wheel.unwrap_or_default().saturating_add(step));
                }
            }
            Command::SelectText(text) if text.trim().is_empty() => {}
            Command::SelectText(text) => return Effect::Ui(UiEvent::Selected(text)),
            Command::SelectDocument(panel, range) => {
                if self.panel_available(panel)
                    && self.view.float.is_none()
                    && self
                        .panels
                        .get(panel)
                        .and_then(|p| p.list.as_ref())
                        .is_some_and(|list| {
                            list.document == Some(range.generation)
                                && list.wheel.unwrap_or_default() == 0
                        })
                {
                    return Effect::Ui(UiEvent::SelectDocument(panel, range));
                }
            }
            Command::ReaderAction(panel, generation, ticket) => {
                if self.panel() == panel
                    && self.focused_list().is_some_and(|list| {
                        list.document == Some(generation) && list.wheel.unwrap_or_default() == 0
                    })
                {
                    return Effect::Ui(UiEvent::ReaderAction(ticket));
                }
            }
            Command::ListKey(panel, keys, document) => {
                if self.panel() == panel
                    && self.focused_list().is_some_and(|list| {
                        list.document == document
                            && (document.is_none() || list.wheel.unwrap_or_default() == 0)
                    })
                {
                    return Effect::Ui(UiEvent::ListKey(panel, keys));
                }
            }
            Command::Activate(panel, key) => {
                if self
                    .panels
                    .get(panel)
                    .and_then(|p| p.list.as_ref())
                    .is_none_or(|l| l.document.is_none())
                {
                    self.panels.set_anchor(panel, None);
                }
                return Effect::Ui(UiEvent::Activate(panel, key, None));
            }
            Command::ClickItem(panel, key, column) => {
                if self
                    .panels
                    .get(panel)
                    .and_then(|p| p.list.as_ref())
                    .is_none_or(|l| l.document.is_none())
                {
                    self.panels.set_anchor(panel, None);
                }
                return Effect::Ui(UiEvent::Activate(panel, Some(key), Some(column)));
            }
            Command::Float(id, action) => {
                let Some(float) = self.view.float.as_mut().filter(|float| float.id == id) else {
                    return Effect::None;
                };
                self.view.opening = None;
                match &action {
                    FloatAction::Close => self.close_float(),
                    FloatAction::Edit { text, mode } => {
                        float.mode = *mode;
                        if float.text == *text {
                            return Effect::None;
                        }
                        float.text.clone_from(text);
                    }
                    _ => {}
                }
                return Effect::Ui(UiEvent::Float(action));
            }
            Command::Pick => return Effect::Ui(UiEvent::Projects),
            Command::NewSession => return Effect::Ui(UiEvent::NewSession),
            Command::Callback(id) => return Effect::Ui(UiEvent::Callback(id)),
            Command::ModalError(error) => self.view.notice = Some(error),
            Command::Modal(cmd, text) => return Effect::Ui(UiEvent::Modal(cmd, text)),
            Command::Focus(id) => return self.focus(id),
            Command::FillHistory {
                session,
                revision,
                limit,
            } => {
                if self.current().is_some_and(|s| {
                    s.id == session && s.history_revision == revision && !s.older_failed
                }) && self.can_read_history(session)
                    && let Some(action) = self.projection.workspace.load_older_page(session, limit)
                {
                    return Effect::Agent(action);
                }
            }
            Command::Prefetch(id) => {
                if self.prefetch_target() == Some(id) {
                    self.view.prefetching = Some(id);
                    return self.load_history(id);
                }
            }
            Command::Alternate => {
                self.view.mode = Mode::Normal;
                if let Some(id) = self.view.previous {
                    return self.focus(id);
                } else {
                    self.view.notice = Some("No previous session".into());
                }
            }
            Command::Insert if self.view.active.is_some() => {
                self.focus_panel(self.panels.prompt());
                self.view.mode = Mode::Insert;
            }
            Command::Insert => return self.dispatch(Command::NewSession),
            Command::ChangeDraft {
                panel,
                session,
                text,
            } => {
                if self.panel() == panel
                    && self.view.active == Some(session)
                    && matches!(self.panels.get(panel).and_then(|p| p.input.as_ref()), Some(InputBuffer::Draft(bound)) if *bound == session)
                    && self.claim(session)
                {
                    self.projection.workspace.set_draft(session, text);
                    self.view.mode = Mode::Insert;
                }
            }
            Command::SetDraft { session, text } => {
                if self.projection.workspace.get(session).is_none() {
                    self.view.notice = Some("Unknown session".into());
                } else if self.claim(session) {
                    self.projection.workspace.set_draft(session, text);
                }
            }
            Command::Input(id, action) => {
                if self.view.mode == Mode::Insert
                    && self.panel() == id
                    && self.field_focused()
                    && self.view.float.is_none()
                {
                    return Effect::Ui(UiEvent::Input(id, action));
                }
            }
            Command::SetOption {
                session,
                option,
                value,
            } => {
                let offered = self.options(session).iter().any(|(spec, _)| {
                    spec.id == option && spec.choices.iter().any(|c| c.id == value)
                });
                if !offered {
                    self.view.notice = Some("This option is no longer available".into());
                } else if self.claim(session) {
                    self.projection.workspace.set_option(session, option, value);
                    self.record_backend(session, true);
                    if self
                        .projection
                        .workspace
                        .get(session)
                        .is_some_and(|s| s.active_turn().is_some())
                    {
                        self.view.notice = Some("Applies to the next prompt".into());
                    }
                }
            }
            Command::SetBackend {
                session,
                backend,
                remember,
                options,
            } => {
                return self
                    .change_backend(session, backend, remember, options)
                    .unwrap_or(Effect::None);
            }
            Command::Submit if self.field_focused() => {
                return self.dispatch(Command::Input(self.panel(), InputAction::Submit));
            }
            Command::SubmitDraft(id) if Some(id) != self.view.active => {
                self.view.notice = Some("Session changed · draft preserved".into());
            }
            Command::Submit | Command::SubmitDraft(_) => {
                if let Some(error) = self
                    .view
                    .active
                    .and_then(|id| self.catalog_for(id).offline.get(self.backend(id)))
                {
                    self.view.notice = Some(error.clone());
                } else if let Some(id) = self.view.active {
                    if let Some(action) = self.projection.workspace.load_history(id) {
                        self.view.notice = Some("Retrying history load · draft preserved".into());
                        return Effect::Agent(action);
                    }
                    if self
                        .current()
                        .is_some_and(|s| s.history == History::Loading)
                    {
                        self.view.notice = Some("Loading history · send again when ready".into());
                        return Effect::None;
                    }
                    if self.current().is_some_and(|s| !s.draft.trim().is_empty()) && !self.claim(id)
                    {
                        return Effect::None;
                    }
                    if self.current().is_some_and(|s| s.setup.is_some()) {
                        if self.queue_prompt(id, None) {
                            self.view.pending_terminal = None;
                        }
                        return Effect::None;
                    }
                    let effect = self.send(id);
                    if effect != Effect::None {
                        return effect;
                    }
                    if self.current().and_then(Session::active_turn).is_some() {
                        self.view.notice = Some("Turn in progress · draft preserved".into());
                    }
                }
            }
            Command::Interrupt(run) => {
                if self
                    .projection
                    .workspace
                    .get(run.session)
                    .and_then(Session::active_turn)
                    .is_some_and(|t| t.id == run)
                    && !self.read_only(run.session)
                {
                    return Effect::Agent(Action::Interrupt(run));
                }
            }
            Command::Respond(response) => {
                let session = response.run.session;
                let visible = self.view.active == Some(session)
                    || self
                        .view
                        .windows
                        .visible
                        .iter()
                        .any(|&id| self.window_session(id).is_some_and(|s| s.id == session));
                if visible
                    && self
                        .capabilities(response.run.session)
                        .is_none_or(|caps| caps.respond)
                    && let Some(action) = self.projection.workspace.respond(response)
                {
                    return Effect::Agent(action);
                }
                self.notify("Request or action is no longer available".into());
            }
            Command::Window(action) => {
                if let Err(reason) = self.window_action(action) {
                    self.view.notice = Some(reason.into());
                }
            }
            Command::Read {
                window,
                session,
                anchor,
            } => {
                self.read_window(window, session, anchor);
                return self.earlier(session, anchor);
            }
        }
        Effect::None
    }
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
mod tests {
    use super::*;

    #[test]
    fn a_dialog_keeps_its_preload_apart_from_the_workspace() {
        let mut app = App::default();
        app.open("/one".into());
        app.open("/two".into());
        let [below, above] = [0, 1].map(|i| app.sessions()[i].id);
        app.set_prefetch(Some(below));
        dialog(&mut app);
        assert_eq!(app.prefetch_candidate(), None);
        app.set_prefetch(Some(above));
        assert_eq!(app.prefetch_candidate(), Some(above));
        dismiss(&mut app);
        assert_eq!(app.prefetch_candidate(), Some(below));
        app.forget(below);
        assert_eq!(app.prefetch_candidate(), None);
    }

    #[test]
    fn rows_without_text_sort_between_the_bytes_around_them() {
        let at = |item, offset| Anchor {
            turn: 0,
            item,
            offset,
        };
        let last_byte = ((Anchor::FILLER - 1) >> Anchor::FILLER_ROWS).min(usize::MAX as u64);
        let sorted = [
            at(1, 0),
            at(1, Anchor::before(1, 0)),
            at(1, Anchor::before(1, 999)),
            at(1, 1),
            at(1, 34),
            at(1, Anchor::before(35, 0)),
            at(1, 35),
            at(1, last_byte - 1),
            at(1, Anchor::before(usize::MAX, 0)),
            at(1, Anchor::before(usize::MAX, usize::MAX)),
            at(1, last_byte),
            at(1, Anchor::FILLER - 1),
            at(1, Anchor::FILLER << 1),
            at(1, Anchor::END - 1),
            at(1, Anchor::END),
            at(2, 0),
            at(2, Anchor::END),
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(a.cmp(b), i.cmp(&j), "{a:?} {b:?}");
                assert_eq!(a.cmp(b).is_eq(), a == b);
            }
        }
        let fillers = sorted.iter().filter(|at| at.is_filler());
        assert_eq!(fillers.count(), 5);
        assert!(at(1, 0).is_text() && at(1, last_byte).is_text());
        assert!(!at(1, Anchor::END).is_text() && !at(1, Anchor::END).is_filler());
    }

    /// These numbers are in the database of the user, on any system.
    #[test]
    fn rows_without_text_keep_their_order_and_number_in_a_long_text() {
        assert_eq!(Anchor::before(1, 7), 0x2000_0000_0001_0007);
        assert_eq!(Anchor::before(8193, 0), 0x2000_0000_2001_0000);
        assert_eq!(Anchor::before((1 << 20) + 1, 999), 0x2000_0010_0001_03e7);
        assert_eq!(Anchor::END, 0x7fff_ffff_ffff_ffff);
        let at = |offset| Anchor {
            turn: 0,
            item: 1,
            offset,
        };
        for start in [8 << 10, 1 << 20, (1 << 31) + 1] {
            let places: Vec<_> = (start..start + 4)
                .flat_map(|byte| {
                    let gap = [0, 1, 999].map(|row| at(Anchor::before(byte, row)));
                    gap.into_iter().chain([at(byte as u64)])
                })
                .collect();
            assert!(places.is_sorted_by(|a, b| a < b), "{places:x?}");
            for (i, place) in places.iter().enumerate() {
                assert_eq!(places.partition_point(|row| row <= place), i + 1);
            }
        }
    }

    #[test]
    fn pending_draft_edits_survive_a_focus_change_and_are_consumed_once() {
        let mut app = App::default();
        app.open("/a".into());
        let id = app.current().unwrap().id;
        for text in ["a", "ab", "ab", "abc"] {
            app.edit_draft(id, text.into());
        }
        app.open("/b".into());
        assert!(app.take_draft_edits(app.current().unwrap()).is_empty());
        app.dispatch(Command::Focus(id));
        let current = app.current().unwrap();
        assert_eq!(app.take_draft_edits(current), ["", "a", "ab"]);
        assert!(app.take_draft_edits(current).is_empty());
    }

    #[test]
    fn external_replacement_invalidates_pending_edits_even_if_the_text_returns() {
        let mut app = App::default();
        app.open("/a".into());
        let session = app.current().unwrap().id;
        app.edit_draft(session, "target".into());
        for text in ["other", "target"] {
            app.dispatch(Command::SetDraft {
                session,
                text: text.into(),
            });
        }
        assert!(app.take_draft_edits(app.current().unwrap()).is_empty());
    }

    #[test]
    fn bulk_labels_match_individual_labels_for_shared_suffixes() {
        let mut app = App::default();
        for path in ["/a/pkg/app", "/b/pkg/app", "/c/app", "/app", "/other", "/"] {
            app.open(path.into());
        }
        for path in ["/srv/app", "/other", "/x/other"] {
            app.workspace_mut().restore_on_host(
                Some("studio".into()),
                path.into(),
                Default::default(),
            );
        }
        let labels = app.project_labels();
        for s in app.live_sessions() {
            assert_eq!(labels[&(s.host.as_deref(), s.project())], app.label(s));
        }
        assert_eq!(labels[&(Some("studio"), "/srv/app".as_ref())], "app");
        assert_eq!(labels[&(Some("studio"), "/x/other".as_ref())], "x/other");
        assert_eq!(labels[&(None, "/other".as_ref())], "other");
    }

    #[test]
    fn switching_focus_keeps_each_draft_and_reuses_the_original_session() {
        let mut app = App::default();
        for path in ["/a/app", "/b/app"] {
            app.open(path.into());
            app.dispatch(Command::Insert);
            app.dispatch(Command::SetDraft {
                session: app.current().unwrap().id,
                text: format!("draft for {path}"),
            });
            app.dispatch(Command::Normal);
        }
        app.dispatch(Command::Alternate);
        assert_eq!(app.current().unwrap().draft, "draft for /a/app");
        assert_eq!(app.label(app.current().unwrap()), "a/app");
        app.open("/a/app".into());
        assert_eq!(app.sessions().len(), 2);
        app.dispatch(Command::Alternate);
        assert_eq!(app.current().unwrap().draft, "draft for /b/app");
    }

    #[test]
    fn a_draft_update_targets_its_session_even_after_a_switch() {
        let mut app = App::default();
        app.open("/first".into());
        let first = app.current().unwrap().id;
        app.open("/second".into());
        app.dispatch(Command::SetDraft {
            session: first,
            text: "from first".into(),
        });
        assert!(app.current().unwrap().draft.is_empty());
        app.dispatch(Command::Alternate);
        assert_eq!(app.current().unwrap().draft, "from first");
    }

    #[test]
    fn cancelling_the_picker_preserves_navigation_history() {
        let mut app = App::default();
        app.open("/a".into());
        app.open("/b".into());
        dialog(&mut app);
        app.resolve("~/pro/other".into(), OpenIntent::Resume);
        dismiss(&mut app);
        app.dispatch(Command::Alternate);
        assert_eq!(app.current().unwrap().directory, PathBuf::from("/a"));
    }
}

#[cfg(test)]
mod async_tests {
    use super::*;
    use naive_core::Request;

    fn edit(app: &mut App, text: &str) {
        app.dispatch(Command::SetDraft {
            session: app.current().unwrap().id,
            text: text.into(),
        });
    }

    fn send(app: &mut App, text: &str) -> RunId {
        edit(app, text);
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        assert_eq!(submission.text, text);
        submission.run
    }

    fn event(app: &mut App, run: RunId, change: Change) -> bool {
        app.update(Msg::Agent(AgentEvent::turn(run, change))).redraw
    }

    #[test]
    fn subscribers_keep_independent_drafts_undo_anchors_and_focus() {
        let mut author = App::default();
        author.open("/work".into());
        let id = author.current().unwrap().id;
        let (mut viewer, first) = App::restore(author.saved_state());
        viewer.dispatch(first);
        viewer.edit_draft(id, "private".into());
        viewer.edit_draft(id, "same text".into());
        let anchor = Anchor {
            turn: 0,
            item: 0,
            offset: 1,
        };
        viewer.dispatch(Command::Read {
            window: viewer.panels.native_transcript(),
            session: id,
            anchor: Some(anchor),
        });
        viewer.open("/other".into());
        viewer.dispatch(Command::Insert);
        let focused = viewer.current().unwrap().id;

        edit(&mut author, "same text");
        let Effect::Agent(Action::Submit(submission)) = author.dispatch(Command::Submit) else {
            panic!()
        };
        let live = LiveTurn::submitted("p".into(), &submission);
        let run = viewer.observe_turn(id, live.into()).unwrap();
        assert_eq!(viewer.sessions()[id.index()].draft, "same text");
        event(
            &mut viewer,
            run,
            Change::Finished(Outcome::Failed("rejected".into())),
        );
        assert_eq!(viewer.current().unwrap().id, focused);
        assert_eq!(viewer.mode(), Mode::Insert);
        assert_eq!(viewer.anchor(id), Some(anchor));
        assert_eq!(author.anchor(id), None);
        assert_eq!(author.current().unwrap().draft, "");
        assert!(!viewer.sessions()[id.index()].send_failed);
        event(
            &mut author,
            submission.run,
            Change::Finished(Outcome::Failed("rejected".into())),
        );
        assert!(author.current().unwrap().send_failed);
        viewer.dispatch(Command::Alternate);
        let session = viewer.current().unwrap();
        assert_eq!(session.uuid, author.current().unwrap().uuid);
        assert_eq!(session.draft, "same text");
        assert_eq!(viewer.take_draft_edits(session), ["", "private"]);
    }

    #[test]
    fn observing_a_finished_turn_and_a_follow_up_keeps_the_private_draft() {
        let mut viewer = App::default();
        viewer.open("/work".into());
        let id = viewer.current().unwrap().id;
        viewer.edit_draft(id, "private".into());
        let joined = || {
            LiveTurn::joined(
                RunId::session(id),
                ConversationRef {
                    provider: "p".into(),
                    native_id: "n".into(),
                },
                "hello".into(),
            )
        };
        let mut finished = joined();
        finished.apply(Change::Finished(Outcome::Completed));
        let old = viewer.observe_turn(id, finished.into()).unwrap();
        let session = viewer.current().unwrap();
        assert!(session.active_turn().is_none());
        assert_eq!(
            session.latest().unwrap().status,
            Status::Finished(Outcome::Completed)
        );

        let run = viewer.observe_turn(id, joined().into()).unwrap();
        assert!(!viewer.observe_steer(old, "stale".into(), None));
        assert!(viewer.observe_steer(run, "follow up".into(), None));
        let session = viewer.current().unwrap();
        assert_eq!(session.active_turn().unwrap().items[0].text, "follow up");
        assert_eq!(session.draft_for_save(), "private");
        event(&mut viewer, run, Change::Steered(Err("rejected".into())));
        assert_eq!(viewer.current().unwrap().draft, "private");
    }

    #[test]
    fn creating_a_duplicate_thread_neither_rebinds_it_nor_changes_focus() {
        let mut app = App::default();
        app.open("/work".into());
        let parent = app.current().unwrap().id;
        let create = || ChildOptions {
            native_id: Some("thread".into()),
            ..Default::default()
        };
        assert!(matches!(
            app.create_child(parent, create()).unwrap().1,
            Effect::Agent(Action::LoadHistory { follow: true, .. })
        ));
        app.dispatch(Command::Focus(parent));
        assert!(app.create_child(parent, create()).is_err());
        assert_eq!(app.current().unwrap().id, parent);
        assert_eq!(app.sessions().len(), 2);
    }

    #[test]
    fn attaching_survives_input_and_never_shares_a_thread() {
        let mut app = App::default();
        app.open("/work".into());
        let current = app.current().unwrap().id;
        let attach = |background| NewSession {
            conversation: Some(ConversationRef {
                provider: "other".into(),
                native_id: "thread".into(),
            }),
            backend: Some("other".into()),
            title: Some("Imported".into()),
            project: Some("/repo".into()),
            background,
            ..Default::default()
        };
        let (first, effect) = app.launch("/tree".into(), attach(true)).unwrap();
        assert_eq!(effect, Effect::Open(first, "/tree".into()));
        let (second, _) = app.launch("/tree".into(), attach(false)).unwrap();
        let (missing, _) = app.launch("/gone".into(), attach(false)).unwrap();
        app.dispatch(Command::Insert);
        app.update(Msg::Resolved(missing, Err("missing".into())));
        assert!(app.take_launched()[0].1.is_err());

        assert!(app.update(Msg::Resolved(first, Ok("/tree".into()))).persist);
        let (token, result) = app.take_launched().pop().unwrap();
        let session = &app.sessions()[result.unwrap().index()];
        assert_eq!(token, first);
        assert_eq!(session.directory, PathBuf::from("/tree"));
        assert_eq!(session.project(), PathBuf::from("/repo"));
        assert_eq!(app.backend(session.id), "other");
        assert_eq!(app.current().unwrap().id, current);

        app.update(Msg::Resolved(second, Ok("/tree".into())));
        assert!(app.take_launched()[0].1.is_err());
        assert!(app.launch("/tree".into(), attach(false)).is_err());
        for id in [" ", "\0thread"] {
            let mut invalid = attach(false);
            invalid.conversation.as_mut().unwrap().native_id = id.into();
            assert!(app.launch("/tree".into(), invalid).is_err());
        }
        assert_eq!(app.sessions().len(), 2);
    }

    #[test]
    fn a_launched_session_works_in_the_background_whatever_the_user_does() {
        let mut app = App::default();
        app.open("/work".into());
        edit(&mut app, "unfinished");
        let current = app.current().unwrap().id;
        let task = |backend: &str, prepare| NewSession {
            backend: Some(backend.into()),
            prompt: Some("fix it".into()),
            title: Some("Fix".into()),
            prepare,
            background: true,
            ..Default::default()
        };
        let (now, _) = app.launch("/a".into(), task("agent", false)).unwrap();
        let (later, _) = app.launch("/b".into(), task("agent", true)).unwrap();
        app.dispatch(Command::Insert);
        edit(&mut app, "still typing");
        let Effect::Agent(Action::Submit(sent)) =
            app.update(Msg::Resolved(now, Ok("/a".into()))).effect
        else {
            panic!()
        };
        assert_eq!(
            (sent.text.as_str(), &sent.directory),
            ("fix it", &"/a".into())
        );
        assert_eq!(app.backend(sent.run.session), "agent");
        assert_eq!(app.take_launched(), [(now, Ok(sent.run.session))]);

        let update = app.update(Msg::Resolved(later, Ok("/b".into())));
        assert_eq!(update.effect, Effect::None);
        let queued = app.take_launched()[0].1.clone().unwrap();
        assert!(app.sessions()[queued.index()].queued());
        assert_eq!(app.take_setup_events().len(), 2);
        assert!(app.begin_setup(queued));
        let Effect::Open(place, _) = app.place(queued, "/tree".into(), None) else {
            panic!()
        };
        let Effect::Agent(Action::Submit(sent)) =
            app.update(Msg::Resolved(place, Ok("/tree".into()))).effect
        else {
            panic!()
        };
        assert_eq!(sent.directory, PathBuf::from("/tree"));

        app.update(Msg::Disconnected("gone".into(), "not installed".into()));
        let mut outdated = task("agent", false);
        outdated.options.insert("model".into(), "old".into());
        for (new, reason) in [(task("gone", false), "installed"), (outdated, "options")] {
            let (token, _) = app.launch("/a".into(), new).unwrap();
            let update = app.update(Msg::Resolved(token, Ok("/a".into())));
            assert_eq!(update.effect, Effect::None);
            assert!(
                app.take_launched()[0]
                    .1
                    .as_ref()
                    .unwrap_err()
                    .contains(reason)
            );
        }
        assert_eq!(app.sessions().len(), 3);
        assert_eq!(app.current().unwrap().id, current);
        assert_eq!(app.current().unwrap().draft, "still typing");
    }

    #[test]
    fn background_child_uses_its_own_backend_without_steering_or_focusing() {
        let mut app = App::default();
        app.open("/work".into());
        let run = send(&mut app, "parent task");
        app.projection
            .workspace
            .set_option(run.session, "model".into(), "parent-only".into());
        edit(&mut app, "new draft");
        let launch = |app: &mut App, expected: &str| {
            app.create_child(
                run.session,
                ChildOptions {
                    background: true,
                    backend: Some("other".into()),
                    consume: Some(expected.into()),
                    prompt: Some("child task".into()),
                    ..Default::default()
                },
            )
        };
        assert!(launch(&mut app, "stale").is_err());
        assert_eq!(app.sessions().len(), 1);
        assert_eq!(app.current().unwrap().draft, "new draft");
        let Ok((_, Effect::Agent(Action::Submit(child)))) = launch(&mut app, "new draft") else {
            panic!()
        };
        assert_eq!(child.text, "child task");
        assert_eq!(child.directory, PathBuf::from("/work"));
        assert!(child.conversation.is_none());
        assert!(!child.options.contains_key("model"));
        assert_eq!(app.backend(child.run.session), "other");
        assert_ne!(child.run.session, run.session);
        let parent = app.current().unwrap();
        assert_eq!(parent.active_turn().unwrap().id, run);
        assert!(parent.draft.is_empty());
    }

    #[test]
    fn steer_shows_delivery_in_place_and_preserves_newer_edits() {
        let mut app = App::default();
        app.open("/a".into());
        let run = send(&mut app, "start");
        let provider = app.backend(run.session).to_owned();
        event(
            &mut app,
            run,
            Change::Started(ConversationRef {
                provider: provider.clone(),
                native_id: "thread".into(),
            }),
        );
        edit(&mut app, "more");
        assert_eq!(app.dispatch(Command::Submit), Effect::None);
        app.update(Msg::BackendCapabilities(
            provider,
            Capabilities {
                history: true,
                interrupt: true,
                respond: true,
                steer: true,
            },
        ));
        let steer = Effect::Agent(Action::Steer {
            run,
            text: "more".into(),
            origin: None,
        });
        assert_eq!(app.dispatch(Command::Submit), steer);
        assert!(app.current().unwrap().draft.is_empty());
        assert_eq!(app.saved_state().sessions[0].draft, "more");
        assert_eq!(app.dispatch(Command::Submit), Effect::None);
        event(&mut app, run, Change::Steered(Err("rejected".into())));
        assert_eq!(app.current().unwrap().draft, "more");
        assert_eq!(app.dispatch(Command::SubmitDraft(run.session)), steer);
        edit(&mut app, "next");
        event(&mut app, run, Change::Steered(Ok(())));
        let session = app.current().unwrap();
        assert_eq!(session.draft, "next");
        let turn = session.active_turn().unwrap();
        assert_eq!(turn.id, run);
        assert_eq!(turn.items.len(), 2);
        assert_eq!(turn.items[0].info.status, ItemStatus::Failed);
        assert_eq!(turn.items[1].info.status, ItemStatus::Completed);
        assert_eq!(turn.items[1].text, "more");
        assert!(!turn.items[0].info.is_tool());
        assert!(matches!(
            app.dispatch(Command::Submit),
            Effect::Agent(Action::Steer { .. })
        ));
        let update = app.update(Msg::Agent(AgentEvent::turn(run, Change::Steered(Ok(())))));
        assert!(update.persist);
        assert!(app.current().unwrap().draft.is_empty());
        edit(&mut app, "late");
        app.dispatch(Command::Submit);
        event(&mut app, run, Change::Finished(Outcome::Completed));
        event(&mut app, run, Change::Steered(Ok(())));
        assert_eq!(app.current().unwrap().draft, "late");
    }

    #[test]
    fn a_rename_is_saved_and_survives_later_prompts() {
        let mut app = App::default();
        app.open("/src/app".into());
        let run = send(&mut app, "Keep the title after restart");
        edit(&mut app, "next draft");
        app.open("/other".into());
        event(
            &mut app,
            run,
            Change::Started(ConversationRef {
                provider: "codex".into(),
                native_id: "one".into(),
            }),
        );
        event(&mut app, run, Change::Finished(Outcome::Completed));
        let before = app.organized();
        assert!(app.set_title(run.session, "Persistent session titles".into()));
        assert_eq!(app.organized(), before + 1);
        assert_eq!(
            app.saved_state().sessions[0].title.as_deref(),
            Some("Persistent session titles")
        );
        assert_eq!(app.sessions()[0].draft, "next draft");
        assert_eq!(app.current().unwrap().title, None);
        app.dispatch(Command::Alternate);
        let followup = send(&mut app, "Another question");
        event(&mut app, followup, Change::Finished(Outcome::Completed));
        assert_eq!(
            app.sessions()[0].title.as_deref(),
            Some("Persistent session titles")
        );
    }

    #[test]
    fn native_titles_follow_the_setting_and_preserve_manual_renames() {
        for enabled in [true, false] {
            let mut app = App {
                titles: enabled,
                default_backend: "opencode".into(),
                ..App::default()
            };
            app.open("/a".into());
            edit(&mut app, "Original\nMore");
            let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
                panic!()
            };
            assert_eq!(
                submission.title_seed.as_deref(),
                enabled.then_some("Original")
            );
            let run = submission.run;
            let conversation = ConversationRef {
                provider: "opencode".into(),
                native_id: "first".into(),
            };
            app.update(Msg::BackendCapabilities(
                "opencode".into(),
                Capabilities {
                    history: true,
                    steer: true,
                    interrupt: true,
                    respond: true,
                },
            ));
            app.update(Msg::Agent(AgentEvent::turn(
                run,
                Change::Started(conversation.clone()),
            )));
            event(&mut app, run, Change::Finished(Outcome::Completed));
            app.open("/b".into());
            let suggest = || {
                Msg::Agent(AgentEvent::Title {
                    session: run.session,
                    conversation: conversation.clone(),
                    seed: "Original".into(),
                    title: "Generated".into(),
                })
            };
            let update = app.update(suggest());
            assert_eq!((update.redraw, update.persist), (enabled, enabled));
            let expected = if enabled { "Generated" } else { "Original" };
            assert_eq!(
                app.saved_state().sessions[0].title.as_deref(),
                Some(expected)
            );
            assert!(app.current().unwrap().title.is_none());
            assert!(app.projection.workspace.replace_title(
                run.session,
                &conversation,
                expected,
                "Manual".into()
            ));
            assert!(!app.update(suggest()).persist);
            assert_eq!(app.sessions()[0].title.as_deref(), Some("Manual"));
            app.dispatch(Command::Alternate);
            edit(&mut app, "Next");
            let Effect::Agent(Action::Submit(next)) = app.dispatch(Command::Submit) else {
                panic!()
            };
            assert!(next.title_seed.is_none());
        }
    }

    #[test]
    fn title_comes_from_the_accepted_prompt_even_after_the_draft_changes() {
        let mut app = App::default();
        app.open("/app".into());
        let run = send(&mut app, "  Review\tthe API  \nDetailed instructions");
        edit(&mut app, "my next draft");
        assert_eq!(app.current().unwrap().title, None);
        let conversation = ConversationRef {
            provider: "codex".into(),
            native_id: "thread".into(),
        };
        let update = app.update(Msg::Agent(AgentEvent::turn(
            run,
            Change::Started(conversation.clone()),
        )));
        assert!(update.persist);
        assert_eq!(update.effect, Effect::None);
        let saved = app.saved_state();
        assert_eq!(saved.sessions[0].title.as_deref(), Some("Review the API"));
        assert_eq!(saved.sessions[0].draft, "my next draft");
        event(&mut app, run, Change::Finished(Outcome::Completed));
        let next = send(&mut app, "Something else");
        event(&mut app, next, Change::Started(conversation));
        assert_eq!(
            app.current().unwrap().title.as_deref(),
            Some("Review the API")
        );
    }

    #[test]
    fn history_fills_missing_titles_once_and_keeps_saved_titles() {
        let mut app = App::default();
        app.open("/app".into());
        let mut state = app.saved_state();
        let conversation = ConversationRef {
            provider: "codex".into(),
            native_id: "legacy".into(),
        };
        state.sessions[0].conversation = Some(conversation.clone());
        let expected = "🍊".repeat(80);
        for prompt in ["🍊".repeat(120), "Different history".into()] {
            let (mut app, first) = App::restore(state);
            app.dispatch(first);
            let update = app.update(Msg::Agent(AgentEvent::History {
                older: None,
                session: app.current().unwrap().id,
                conversation: conversation.clone(),
                result: Ok(vec![naive_core::HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
                    prompt,
                    items: vec![],
                    outcome: Outcome::Completed,
                }]),
            }));
            assert!(update.persist);
            state = app.saved_state();
            assert_eq!(state.sessions[0].title.as_deref(), Some(expected.as_str()));
        }
    }

    #[test]
    fn events_reach_only_the_dialog_and_the_discovery_on_screen() {
        let mut app = App::default();
        dialog(&mut app);
        let old = app.float().unwrap().id();
        assert_eq!(app.discover(), Effect::Discover(1));
        dismiss(&mut app);
        dialog(&mut app);
        assert_eq!(app.discover(), Effect::Discover(2));
        assert!(!app.update(Msg::Discovered(1, vec!["/old".into()])).redraw);
        let paths = vec!["/new".into()];
        assert_eq!(
            app.update(Msg::Discovered(2, paths.clone())).effect,
            Effect::Ui(UiEvent::Discovered(paths))
        );
        let enter = FloatAction::Key("<CR>".into());
        assert_eq!(
            app.dispatch(Command::Float(old, enter.clone())),
            Effect::None
        );
        let id = app.float().unwrap().id();
        assert_eq!(
            app.dispatch(Command::Float(id, enter.clone())),
            Effect::Ui(UiEvent::Float(enter))
        );
        assert_eq!(
            app.resolve("/new".into(), OpenIntent::Resume),
            Effect::Open(3, "/new".into())
        );
        let edit = FloatAction::Edit {
            text: "x".into(),
            mode: Mode::Insert,
        };
        app.dispatch(Command::Float(id, edit));
        assert!(!app.update(Msg::Resolved(3, Ok("/new".into()))).redraw);
        assert!(app.current().is_none());
        assert_eq!(app.mode(), Mode::Normal);
        assert_eq!(app.float().unwrap().text, "x");
    }

    #[test]
    fn new_session_in_the_same_project_has_its_own_draft_and_thread() {
        let mut app = App::default();
        app.open("/work/app".into());
        let first = send(&mut app, "review");
        event(
            &mut app,
            first,
            Change::Started(ConversationRef {
                provider: "codex".into(),
                native_id: "first".into(),
            }),
        );
        edit(&mut app, "follow up");
        dialog(&mut app);
        app.discover();
        assert_eq!(app.mode(), Mode::Normal);
        assert_eq!(
            app.resolve(
                "/work/app".into(),
                OpenIntent::Create(NewSession::default())
            ),
            Effect::Open(2, "/work/app".into())
        );
        let created = app.update(Msg::Resolved(2, Ok("/work/app".into())));
        assert!(created.persist);
        assert_eq!(created.effect, Effect::Connect("".into(), None));
        assert!(app.float().is_none());
        assert_eq!(app.mode(), Mode::Insert);
        let second = app.current().unwrap();
        assert!(second.draft.is_empty());
        assert!(second.conversation.is_none());
        assert_eq!(app.label(second), "app");
        assert_eq!(app.adjacent_session(1), Some(first.session));
        assert_eq!(app.adjacent_session(-1), Some(first.session));
        let second = send(&mut app, "test");
        assert_ne!(first.session, second.session);
        app.dispatch(Command::Alternate);
        assert_eq!(app.current().unwrap().draft, "follow up");
        assert_eq!(app.current().unwrap().active_turn().unwrap().id, first);
        app.open("/elsewhere".into());
        app.open("/work/app".into());
        assert_eq!(app.current().unwrap().id, first.session);
        assert_eq!(app.sessions().len(), 3);
    }

    #[test]
    fn dismissing_a_new_session_picker_preserves_prompt_focus_and_ignores_late_results() {
        let mut app = App::default();
        app.open("/a".into());
        app.dispatch(Command::Insert);
        edit(&mut app, "unfinished");
        dialog(&mut app);
        app.discover();
        assert_eq!(
            app.resolve("/a".into(), OpenIntent::Create(NewSession::default())),
            Effect::Open(2, "/a".into())
        );
        dismiss(&mut app);
        assert!(!app.update(Msg::Resolved(2, Ok("/a".into()))).redraw);
        assert!(!app.update(Msg::Discovered(1, vec![])).redraw);
        assert!(app.float().is_none());
        assert_eq!(app.sessions().len(), 1);
        assert_eq!(app.mode(), Mode::Insert);
        assert_eq!(app.current().unwrap().draft, "unfinished");
    }

    #[test]
    fn switching_preserves_new_edits_and_routes_hidden_items_and_requests() {
        let mut app = App::default();
        app.open("/a".into());
        let a = send(&mut app, "first");
        assert_eq!(app.dispatch(Command::Submit), Effect::None);
        edit(&mut app, "changed");
        edit(&mut app, "first");
        app.open("/b".into());
        let b = send(&mut app, "second");
        event(
            &mut app,
            b,
            Change::Started(ConversationRef {
                provider: "test".into(),
                native_id: "thread".into(),
            }),
        );
        assert_eq!(app.current().unwrap().draft, "");
        edit(&mut app, "later");
        event(
            &mut app,
            a,
            Change::Started(ConversationRef {
                provider: "test".into(),
                native_id: "thread".into(),
            }),
        );
        for text in ["a", "b"] {
            assert!(!event(
                &mut app,
                a,
                Change::Delta {
                    item: "1".into(),
                    text: text.into()
                }
            ));
        }
        assert_eq!(app.sessions()[0].latest().unwrap().items[0].text, "ab");
        event(
            &mut app,
            a,
            Change::Final {
                item: "1".into(),
                text: "abc".into(),
            },
        );
        for _ in 0..2 {
            assert!(event(
                &mut app,
                a,
                Change::Requested(Request {
                    data: Default::default(),
                    id: "r".into(),
                    kind: "question".into(),
                    title: "Choose".into(),
                    description: "Pick one".into(),
                    actions: vec![RequestAction {
                        id: "later".into(),
                        detail: None,
                        label: "Later".into()
                    }],
                    responding: false,
                })
            ));
        }
        assert_eq!(app.current().unwrap().draft, "later");
        let response = Response {
            run: a,
            request: "r".into(),
            action: "later".into(),
            text: None,
        };
        let reply = || Command::Respond(response.clone());
        assert_eq!(app.dispatch(reply()), Effect::None);
        app.dispatch(Command::Alternate);
        let turn = app.current().unwrap().active_turn().unwrap();
        assert_eq!(turn.items[0].text, "abc");
        assert_eq!(turn.requests.len(), 1);
        assert_eq!(
            app.dispatch(Command::Respond(Response {
                action: "unknown".into(),
                ..response.clone()
            })),
            Effect::None
        );
        assert_eq!(
            app.dispatch(reply()),
            Effect::Agent(Action::Respond(response.clone()))
        );
        assert_eq!(app.dispatch(reply()), Effect::None);
        event(
            &mut app,
            a,
            Change::ResponseFailed {
                request: "r".into(),
                reason: "Queue full".into(),
            },
        );
        assert_eq!(
            app.dispatch(reply()),
            Effect::Agent(Action::Respond(response.clone()))
        );
        event(&mut app, a, Change::Resolved("r".into()));
        assert_eq!(app.dispatch(reply()), Effect::None);
        assert_eq!(app.current().unwrap().draft, "first");
        event(&mut app, a, Change::Finished(Outcome::Completed));
        let follow = send(&mut app, "follow up");
        assert!(!event(&mut app, a, Change::Finished(Outcome::Interrupted)));
        assert_eq!(app.current().unwrap().active_turn().unwrap().id, follow);
        app.update(Msg::Disconnected("test".into(), "gone".into()));
        assert_eq!(app.current().unwrap().draft, "follow up");
        assert_eq!(app.sessions()[1].draft, "later");
        assert!(app.sessions().iter().all(|s| s.active_turn().is_none()));
    }

    #[test]
    fn disconnect_only_ends_turns_for_the_failed_provider() {
        let mut app = App {
            default_backend: "second".into(),
            ..App::default()
        };
        app.open("/one".into());
        let a = send(&mut app, "first");
        event(
            &mut app,
            a,
            Change::Started(ConversationRef {
                provider: "first".into(),
                native_id: "id".into(),
            }),
        );
        app.open("/two".into());
        let b = send(&mut app, "second");
        app.update(Msg::Disconnected("first".into(), "gone".into()));
        assert_eq!(app.sessions()[0].draft, "first");
        assert!(app.sessions()[0].active_turn().is_none());
        assert_eq!(app.current().unwrap().active_turn().unwrap().id, b);
        assert_eq!(app.notice(), None);
        event(&mut app, b, Change::Finished(Outcome::Completed));
        send(&mut app, "still connected");
    }

    #[test]
    fn interruption_before_confirmation_restores_only_an_untouched_prompt() {
        let mut app = App::default();
        app.open("/a".into());
        for edited in [false, true] {
            let run = send(&mut app, "prompt");
            if edited {
                edit(&mut app, "next");
            }
            let expected = if edited { "next" } else { "prompt" };
            assert_eq!(app.saved_state().sessions[0].draft, expected);
            event(&mut app, run, Change::Finished(Outcome::Interrupted));
            let session = app.current().unwrap();
            assert_eq!(session.draft, expected);
            assert_eq!(
                session.latest().unwrap().prompt_status,
                ItemStatus::Interrupted
            );
        }
    }

    #[test]
    fn late_failure_restores_only_an_untouched_draft() {
        let mut app = App::default();
        app.open("/a".into());
        for edited in [false, true] {
            let run = send(&mut app, "prompt");
            event(
                &mut app,
                run,
                Change::Started(ConversationRef {
                    provider: "test".into(),
                    native_id: "thread".into(),
                }),
            );
            if edited {
                edit(&mut app, "new");
            }
            event(
                &mut app,
                run,
                Change::Finished(Outcome::Failed("authentication".into())),
            );
            assert_eq!(
                app.current().unwrap().draft,
                if edited { "new" } else { "prompt" }
            );
        }
    }
}
