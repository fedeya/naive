use super::{
    Action, AgentEvent, Anchor, Capabilities, FloatAction, FloatId, ItemId, ModalAction, NetEvent,
    OptionSpec, PanelId, ProcessEvent, RelationRequest, Response, RunId, SearchPage, Session,
    SessionId, SessionStart, Settings, StoredPage, TerminalEvent, TerminalPlacement,
    TerminalScroll, TerminalSpec, TextSelection, TurnRelation, TurnSearch, Uuid, WindowAction,
    WindowId,
};
use std::path::PathBuf;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputAction {
    Submit,
    Control(char),
    Up,
    Down,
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
    PassiveFloat(usize, FloatAction),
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
    PassiveFloat(usize, FloatAction),
    Discovered(Vec<PathBuf>),
    HostDiscovered(u64, Vec<PathBuf>),
    ProjectResolved(String, PathBuf),
    Process(u64, ProcessEvent),
    Net(u64, NetEvent),
    Timer,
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
    CloseTerminal(u64),
    Agent(Action),
}

pub enum Msg {
    /// Drain work queued by a host callback.
    Wake,
    Worker(u64),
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
    BackendSignal(String, naive_core::Value),
    Disconnected(String, String),
    StorageFailed,
}

pub struct Update {
    pub effect: Effect,
    pub redraw: bool,
    pub persist: bool,
}
