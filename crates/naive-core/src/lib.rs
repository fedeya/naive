//! Sessions owned by Naive. Paths are resolved by the host before they reach the workspace.
mod item;
mod live;
mod options;
pub mod path;
mod state;
mod turn;
pub use item::*;
pub use live::*;
pub use options::*;
pub use state::*;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
pub use turn::*;
pub use uuid::Uuid;

const HISTORY_PAGE: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SessionId(usize);

/// Stable workspace slots, including the conversation before a backend assigns a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceId {
    Conversation(SessionId),
    Draft(SessionId),
    /// A live PTY in this client. A new process always gets a fresh identity.
    Terminal(u64),
    /// A plugin owns the contents. Each window owns its widgets.
    Plugin(u64, Option<SessionId>),
}

/// Something a program wants the user to notice.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TerminalAlert {
    Bell,
    Notification { title: String, body: String },
}

/// Metadata for an image cache transfer. Immediately followed by `png` bytes
/// then `source` bytes, outside the JSON frame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImageHeader {
    pub key: String,
    pub original: (u32, u32),
    pub size: (u32, u32),
    pub rgba: String,
    pub dimensions: (u32, u32),
    pub png: u32,
    pub source: u32,
}

impl ResourceId {
    /// The session associated with this resource, independent of its placement.
    pub fn session(self) -> Option<SessionId> {
        match self {
            Self::Conversation(id) | Self::Draft(id) => Some(id),
            Self::Plugin(_, session) => session,
            Self::Terminal(_) => None,
        }
    }
}

impl SessionId {
    pub fn index(self) -> usize {
        self.0
    }
}

/// A session can open before the directory for its work exists.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Setup {
    /// No setup is running, including after a restart.
    Deferred,
    Running {
        since: SystemTime,
        step: Option<String>,
    },
    Failed(String),
}

/// Per-client editing and reading state. Kept beside the local session slot
/// so existing submission, recovery and history code can update both atomically.
/// Never part of a daemon snapshot.
#[derive(Debug, Default)]
pub struct SessionLocal {
    committed: Option<Uuid>,
    pub syncing: bool,
    joined: Option<(usize, usize)>,
    next_turn_key: u64,
    pub draft: String,
    draft_revision: u64,
    pub send_failed: bool,
    /// Number of turns to restore for this client's saved anchor.
    pub restore_limit: Option<usize>,
}

impl std::ops::Deref for Session {
    type Target = SessionLocal;

    fn deref(&self) -> &SessionLocal {
        &self.local
    }
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct HistoryCursor {
    older: Option<String>,
    segment: usize,
    segment_read: usize,
    parked: std::collections::HashMap<usize, (Option<String>, usize)>,
    end: Option<usize>,
}

impl HistoryCursor {
    pub fn initial(segment: usize, end: usize) -> Self {
        Self {
            segment,
            end: Some(end),
            ..Default::default()
        }
    }

    pub fn conversation<'a>(&self, session: &'a Session) -> Option<&'a ConversationRef> {
        session.segment_ref(self.segment)
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TurnSearch {
    pub query: String,
    pub sessions: Option<Vec<Uuid>>,
    pub limit: usize,
    pub offset: i64,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchHit {
    pub uuid: Uuid,
    pub turn_uuid: Uuid,
    pub seq: i64,
    pub offset: i64,
    pub snippet: String,
    pub match_in: String,
    pub history_complete: bool,
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchPage {
    pub matches: Vec<SearchHit>,
    pub has_more: bool,
}

/// A directed link between two saved turns. Plugins choose what `kind` and
/// `data` mean.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NewRelation {
    pub from: Uuid,
    pub to: Uuid,
    pub kind: String,
    pub data: Option<serde_json::Value>,
}

impl NewRelation {
    pub const MAX_KIND: usize = 256;
    /// Bytes of JSON.
    pub const MAX_DATA: usize = 64 << 10;
    /// Well below the depth that JSON readers accept, since replies nest the
    /// data further.
    pub const MAX_DEPTH: usize = 64;

    /// The JSON text of `data`, or why this relation cannot be saved.
    pub fn data_json(&self) -> Result<Option<String>, String> {
        fn fits(value: &serde_json::Value, left: usize) -> bool {
            use serde_json::Value;
            match value {
                Value::Array(list) => left > 0 && list.iter().all(|v| fits(v, left - 1)),
                Value::Object(map) => left > 0 && map.values().all(|v| fits(v, left - 1)),
                _ => true,
            }
        }
        if self.kind.is_empty() || self.kind.len() > Self::MAX_KIND {
            return Err(format!(
                "Expected a relation kind of 1 to {} bytes",
                Self::MAX_KIND
            ));
        }
        let Some(data) = &self.data else {
            return Ok(None);
        };
        if !fits(data, Self::MAX_DEPTH) {
            return Err(format!(
                "Relation data is nested more than {} levels deep",
                Self::MAX_DEPTH
            ));
        }
        let text = data.to_string();
        if text.len() > Self::MAX_DATA {
            return Err(format!(
                "Relation data takes more than {} bytes of JSON",
                Self::MAX_DATA
            ));
        }
        Ok(Some(text))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationDirection {
    Outgoing,
    Incoming,
    #[default]
    Both,
}

/// Relations that touch any of these turns, or any turn of these sessions.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RelationQuery {
    pub turns: Vec<Uuid>,
    pub sessions: Vec<Uuid>,
    pub direction: RelationDirection,
    pub kind: Option<String>,
    #[serde(default = "RelationQuery::default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub offset: i64,
}

impl RelationQuery {
    /// A page of this many relations with the largest data fits in one frame.
    pub const MAX_LIMIT: usize = 500;

    fn default_limit() -> usize {
        200
    }
}

impl Default for RelationQuery {
    fn default() -> Self {
        Self {
            turns: vec![],
            sessions: vec![],
            direction: RelationDirection::default(),
            kind: None,
            limit: Self::default_limit(),
            offset: 0,
        }
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RelationRequest {
    Save(NewRelation),
    Find(RelationQuery),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TurnRelation {
    pub from_turn: Uuid,
    pub from_session: Uuid,
    pub to_turn: Uuid,
    pub to_session: Uuid,
    pub kind: String,
    pub data: Option<serde_json::Value>,
    /// Unix milliseconds.
    pub created_at: i64,
}

pub enum PageFailure {
    Read(String),
    Unsupported(String),
}

pub struct StoredPage {
    pub join_index: Option<usize>,
    pub recovered: Option<(usize, i64)>,
    pub session: SessionId,
    pub turns: Vec<Turn>,
    pub before: Option<i64>,
    pub failed: Option<PageFailure>,
}

#[derive(Debug)]
enum Pagination {
    Stored(Option<i64>),
    Provider(Option<HistoryCursor>),
    Remote { has_older: bool },
}

#[derive(Debug)]
pub struct HistoryPagination {
    pub history: History,
    pages: Pagination,
    newer: Vec<Turn>,
    pub loading_older: bool,
    /// Wait for manual scrolling before retrying an unavailable page.
    pub older_failed: bool,
}

#[derive(Debug)]
pub struct Session {
    pub local: SessionLocal,
    pub advertised: Option<AdvertisedTurn>,
    /// None for local paths. Remote paths belong to this host.
    pub host: Option<String>,
    pub id: SessionId,
    /// Persistent identity, independent of the local slot and backend.
    pub uuid: Uuid,
    /// Where the agent and new shells run.
    pub directory: PathBuf,
    pub meta: SessionMeta,
    /// Until this is over, `directory` is the project and nothing runs there.
    pub setup: Option<Setup>,
    pub turns: Vec<Turn>,
    pub previous_conversations: Vec<Segment>,
    pub provider_options: std::collections::BTreeMap<String, Settings>,
    pub pagination: HistoryPagination,
    /// Finished turns across every client. It tells a client that only displays
    /// this session when the provider has more to read.
    pub activity: usize,
    pub summary: Summary,
    /// Last session activity in Unix microseconds, or zero for legacy sessions.
    pub updated_at: i64,
    background: (Option<RunId>, usize),
    /// The last report about the active conversation, which can belong to another
    /// provider than the selected one until the next submission.
    pub context: Option<ContextWindow>,
    seen_activity: usize,
    /// Advances when historical turns change or leave the cache.
    pub history_revision: u64,
    /// Advances with any change to the turns or to the state of their history.
    pub revision: u64,
    /// Advances when fields projected into `SessionSummary` or active turn
    /// lifecycle change.
    pub summary_revision: u64,
    pub options_revision: u64,
    options_run: Option<RunId>,
    dirty_options: std::collections::BTreeSet<String>,
    pub parent: Option<SessionId>,
    /// Only the empty slot is left.
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AdvertisedTurn {
    Queued,
    Sending,
    Running,
    NeedsInput,
}
impl Session {
    fn new(id: SessionId, host: Option<String>, directory: PathBuf, record: Record) -> Self {
        let Record {
            uuid,
            meta,
            pending,
            draft,
            previous_conversations,
            provider_options,
            activity,
            summary,
            updated_at,
            parent,
            context,
            deleted,
        } = record;
        let mut meta = meta;
        meta.project = meta.project.filter(|project| *project != directory);
        Self {
            id,
            uuid: uuid.unwrap_or_else(Uuid::now_v7),

            setup: pending.then_some(Setup::Deferred),
            directory,
            host,
            advertised: None,
            local: SessionLocal {
                draft,
                ..Default::default()
            },
            pagination: HistoryPagination {
                loading_older: false,
                older_failed: false,
                history: if meta.conversation.is_some() {
                    History::Unloaded
                } else {
                    History::Ready
                },
                pages: Pagination::Provider(None),
                newer: Vec::new(),
            },
            meta,
            previous_conversations,
            provider_options,
            turns: Vec::new(),
            activity,
            summary,
            background: (None, 0),
            context,
            updated_at,
            seen_activity: activity,
            history_revision: 0,
            revision: 0,
            summary_revision: 1,
            options_revision: 0,
            options_run: None,
            dirty_options: std::collections::BTreeSet::new(),
            parent,
            deleted,
        }
    }

    /// Whether work is in progress that a deletion would leave behind.
    pub fn busy(&self) -> bool {
        self.syncing
            || self.active_turn().is_some()
            || matches!(self.setup, Some(Setup::Running { .. }))
    }

    /// Sessions that run in different directories can share a project.
    pub fn project(&self) -> &Path {
        self.meta.project.as_deref().unwrap_or(&self.directory)
    }

    /// Whether the first prompt is waiting for its directory.
    pub fn queued(&self) -> bool {
        self.latest()
            .is_some_and(|turn| turn.status == Status::Queued)
    }

    /// Track edits made by action callbacks without cloning or comparing draft text.
    pub fn draft_revision(&self) -> u64 {
        self.local.draft_revision
    }

    /// A followed provider numbers the live turn after its own history window.
    pub fn local_run(&self, mut run: RunId) -> RunId {
        if let Some((provider, local)) = self.local.joined
            && run.index == provider
        {
            run.index = local;
        }
        run
    }

    pub fn provider_run(&self, mut run: RunId) -> RunId {
        if let Some((provider, local)) = self.local.joined
            && run.index == local
        {
            run.index = provider;
        }
        run
    }

    pub fn stored_before(&self) -> Option<i64> {
        match self.pagination.pages {
            Pagination::Stored(before) => before,
            Pagination::Provider(_) | Pagination::Remote { .. } => None,
        }
    }

    pub fn has_older(&self) -> bool {
        matches!(
            self.pagination.pages,
            Pagination::Stored(Some(_))
                | Pagination::Provider(Some(_))
                | Pagination::Remote { has_older: true }
        )
    }

    fn segment_ref(&self, index: usize) -> Option<&ConversationRef> {
        if index > self.previous_conversations.len() {
            return None;
        }
        self.previous_conversations
            .get(index)
            .map(|segment| &segment.conversation)
            .or(self.meta.conversation.as_ref())
    }

    fn boundary(&self, index: usize, end: Option<usize>) -> Option<(usize, usize)> {
        let thread = self.segment_ref(index)?;
        let prior = self.previous_conversations[..index]
            .iter()
            .rposition(|s| &s.conversation == thread)?;
        let end = end.unwrap_or_else(|| {
            self.previous_conversations
                .get(index)
                .map_or(self.seen_activity, |s| s.end)
        });
        let len = end
            .saturating_sub(self.previous_conversations[index - 1].end)
            .max(1);
        Some((prior, len))
    }

    fn stored_request(&self, limit: usize) -> Option<Action> {
        Some(Action::LoadHistory {
            follow: false,
            session: self.id,
            directory: self.directory.clone(),
            conversation: self.meta.conversation.clone()?,
            cursor: None,
            limit,
        })
    }

    pub fn backfill_request(&self, state: &HistoryCursor, mut limit: usize) -> Option<Action> {
        let index = state.segment;
        let mut cursor = state.older.clone();
        if let Some((_, len)) = self.boundary(index, state.end) {
            let left = len.saturating_sub(state.segment_read);
            limit = if limit == 0 { left } else { left.min(limit) };
        }
        if let Some((saved, skip)) = state.parked.get(&index) {
            cursor = saved.clone();
            if limit != 0 {
                limit = limit.saturating_add(*skip);
            }
        }
        Some(Action::LoadHistory {
            follow: false,
            session: self.id,
            directory: self.directory.clone(),
            conversation: self.segment_ref(index)?.clone(),
            cursor,
            limit,
        })
    }

    pub fn backfill_page(
        &self,
        mut state: HistoryCursor,
        mut page: Vec<HistoricalTurn>,
        mut older: Option<String>,
    ) -> (Vec<Turn>, Option<HistoryCursor>) {
        let index = state.segment;
        let skip = state.parked.remove(&index).map_or(0, |(_, skip)| skip);
        page.truncate(page.len().saturating_sub(skip));
        if let Some((prior, len)) = self.boundary(index, state.end) {
            let remaining = len.saturating_sub(state.segment_read);
            if page.len() >= remaining {
                page.drain(..page.len() - remaining);
                let offset = if older.is_some() { 0 } else { skip + len };
                state.parked.insert(prior, (older.take(), offset));
            }
        }
        state.segment_read += page.len();
        let mut turns: Vec<_> = page
            .into_iter()
            .enumerate()
            .map(|(i, source)| {
                let id = RunId {
                    session: self.id,
                    index: self.turns.len() + i,
                };
                Turn::historical(id, source)
            })
            .collect();
        if older.is_none()
            && index > 0
            && let Some(first) = turns.first_mut()
            && let Some(current) = self.segment_ref(index)
        {
            let previous = &self.previous_conversations[index - 1].conversation;
            first.provider_change = Some((previous.provider.clone(), current.provider.clone()));
        }
        state.older = older;
        if state.older.is_none() {
            if index == 0 {
                return (turns, None);
            }
            state.segment -= 1;
            state.end = None;
            state.segment_read = 0;
        }
        (turns, Some(state))
    }

    fn request_page(&self, limit: usize) -> Option<Action> {
        match &self.pagination.pages {
            Pagination::Stored(_) => self.stored_request(limit),
            Pagination::Provider(cursor) => self.backfill_request(cursor.as_ref()?, limit),
            Pagination::Remote { has_older: true } => self.stored_request(limit),
            Pagination::Remote { has_older: false } => None,
        }
    }

    /// Finish restoring a reading window that spans several native threads.
    pub fn remaining_history(&self) -> Option<Action> {
        if self.pagination.history != History::Loading {
            return None;
        }
        self.request_page(
            self.restore_limit?
                .saturating_sub(self.pagination.newer.len()),
        )
    }

    fn fail_window(&mut self, reason: String) {
        if self.pagination.newer.is_empty() && self.active_turn().is_some() {
            self.pagination.older_failed = true;
            self.finish_window(Vec::new());
        } else if self.pagination.newer.is_empty() {
            self.pagination.history = History::Failed(reason);
        } else {
            self.pagination.older_failed = true;
            let newer = std::mem::take(&mut self.pagination.newer);
            self.finish_window(newer);
        }
    }

    pub(crate) fn stamp_turn(&mut self, turn: &mut Turn) {
        self.local.next_turn_key += 1;
        turn.key = self.local.next_turn_key;
    }

    fn finish_window(&mut self, mut history: Vec<Turn>) {
        self.local.restore_limit = None;
        self.pagination.history = History::Ready;
        if self.summary.result.is_none()
            && self.seen_activity == self.activity
            && let Some(Status::Finished(outcome)) = history.last().map(|turn| &turn.status)
        {
            self.summary.result = Some(outcome.into());
            self.summary_revision += 1;
        }
        let live = self.turns.pop().filter(Turn::active);
        let offset = usize::from(live.is_some());
        for (index, turn) in history.iter_mut().enumerate() {
            turn.id.index = index + offset;
            self.stamp_turn(turn);
        }
        self.turns = history;
        self.turns.extend(live);
        if self.meta.title.is_none() && !self.has_older() {
            self.meta.title = self.turns.iter().find_map(|t| title_from_prompt(&t.prompt));
            if self.meta.title.is_some() {
                self.summary_revision += 1;
            }
        }
        self.history_revision += 1;
    }

    fn prepend(&mut self, mut turns: Vec<Turn>) {
        let base = self.turns.len();
        for (i, turn) in turns.iter_mut().enumerate() {
            turn.id = RunId {
                session: self.id,
                index: base + i,
            };
            self.stamp_turn(turn);
        }
        self.turns.splice(..0, turns);
        if !self.has_older() && self.meta.title.is_none() {
            self.meta.title = self.turns.iter().find_map(|t| title_from_prompt(&t.prompt));
            if self.meta.title.is_some() {
                self.summary_revision += 1;
            }
        }
        self.history_revision += 1;
    }

    /// Whether the provider has turns that this client has not requested.
    pub fn outdated(&self) -> bool {
        self.meta.conversation.is_some()
            && !self.pagination.loading_older
            && self.pagination.history != History::Loading
            && (self.pagination.history == History::Unloaded || self.seen_activity != self.activity)
    }
}

/// Keep a short, single-line label independent of the current sidebar width.
pub fn title_from_prompt(prompt: &str) -> Option<String> {
    let title: String = prompt
        .trim_start()
        .chars()
        .take_while(|c| !matches!(c, '\n' | '\r'))
        .take(80)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let title = title.trim_end();
    (!title.is_empty()).then(|| title.to_owned())
}

/// What a plugin or an agent may store as a title.
pub fn valid_title(title: &str) -> Option<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
        return None;
    }
    Some(title.to_owned())
}

/// What survives a restart, apart from the directory.
#[derive(Debug, Default)]
pub struct Record {
    pub uuid: Option<Uuid>,
    pub meta: SessionMeta,
    /// Still needs a directory before sending the first prompt.
    pub pending: bool,
    pub draft: String,
    pub previous_conversations: Vec<Segment>,
    pub provider_options: std::collections::BTreeMap<String, Settings>,
    pub activity: usize,
    pub summary: Summary,
    /// Last session activity in Unix microseconds, or zero for legacy sessions.
    pub updated_at: i64,
    pub parent: Option<SessionId>,
    pub context: Option<ContextWindow>,
    pub deleted: bool,
}

impl Deref for Record {
    type Target = SessionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl DerefMut for Record {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

fn now_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as i64
}

impl Record {
    pub fn new() -> Self {
        Self {
            updated_at: now_micros(),
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct Workspace {
    local_history: bool,
    sessions: Vec<Session>,
    summary_revision: u64,
    project_revision: u64,
    save_revision: u64,
}

impl Workspace {
    pub fn summary_revision(&self) -> u64 {
        self.summary_revision
    }

    pub fn project_revision(&self) -> u64 {
        self.project_revision
    }

    /// Changes that may affect a saved session, independent of display revisions.
    pub fn save_revision(&self) -> u64 {
        self.save_revision
    }

    /// Flush changes made outside the current update, such as imported history.
    pub fn request_save(&mut self) {
        self.save_revision += 1;
    }

    pub(crate) fn touch_summary(&mut self, id: SessionId) {
        self.request_save();
        self.touch_status(id);
    }

    fn touch_status(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.get_mut(id.0) {
            self.summary_revision += 1;
            session.summary_revision += 1;
        }
    }

    pub fn set_local_history(&mut self, enabled: bool) {
        self.local_history = enabled;
    }

    /// Every slot by index, including those of deleted sessions.
    pub fn advertise(
        &mut self,
        id: SessionId,
        status: Option<AdvertisedTurn>,
        setup: Option<Setup>,
        background: usize,
    ) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        s.advertised = status;
        s.background.1 = background;
        s.setup = setup;
        self.touch_summary(id);
    }
    pub fn project(&mut self, id: SessionId, directory: PathBuf, record: Record) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        let old_project = s.project().to_owned();
        s.directory = directory;
        if s.meta.options != record.meta.options {
            s.options_revision += 1;
        }
        s.meta = record.meta;
        let project_changed = s.project() != old_project;
        s.summary = record.summary;
        s.activity = record.activity;
        s.updated_at = record.updated_at;
        s.context = record.context;
        s.parent = record.parent;
        s.revision += 1;
        if project_changed {
            self.project_revision += 1;
        }
        self.touch_summary(id);
    }

    pub fn observe_queue(&mut self, id: SessionId, text: String) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        if s.turns.is_empty() {
            s.push_prompt(Some(text));
            if let Some(turn) = s.turns.first_mut() {
                turn.observed = true;
            }
            self.touch_summary(id);
        }
    }

    pub fn replace_history(&mut self, id: SessionId, turns: Vec<HistoricalTurn>, older: bool) {
        self.replace_turns(
            id,
            turns
                .into_iter()
                .map(|t| Turn::historical(RunId::session(id), t)),
            older,
        )
    }

    pub fn replace_turns(&mut self, id: SessionId, turns: impl Iterator<Item = Turn>, older: bool) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        s.turns = turns
            .enumerate()
            .map(|(index, mut turn)| {
                turn.id = RunId { session: id, index };
                s.stamp_turn(&mut turn);
                turn
            })
            .collect();
        s.pagination.pages = Pagination::Remote { has_older: older };
        s.pagination.history = History::Ready;
        s.pagination.loading_older = false;
        s.seen_activity = s.activity;
        s.history_revision += 1;
        s.revision += 1;
        self.touch_summary(id);
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn get(&self, id: SessionId) -> Option<&Session> {
        self.sessions.get(id.0).filter(|s| !s.deleted)
    }

    /// Open the newest session of this project or in this directory, or create
    /// its first session.
    pub fn open(&mut self, directory: PathBuf) -> SessionId {
        let matches = |s: &&Session| {
            !s.deleted && s.host.is_none() && (s.project() == directory || s.directory == directory)
        };
        if let Some(session) = self.sessions.iter().rfind(matches) {
            return session.id;
        }
        self.create(directory)
    }

    pub fn create(&mut self, directory: PathBuf) -> SessionId {
        self.restore(directory, Record::new())
    }

    /// Restore in durable ID order. No directory lookup or agent request here.
    pub fn restore(&mut self, directory: PathBuf, record: Record) -> SessionId {
        self.restore_on_host(None, directory, record)
    }

    /// Location belongs to the connection, independent of the daemon's local
    /// record. A metadata refresh cannot turn a remote path into a local one.
    pub fn restore_on_host(
        &mut self,
        host: Option<String>,
        directory: PathBuf,
        record: Record,
    ) -> SessionId {
        let id = SessionId(self.sessions.len());
        let mut record = record;
        record.parent = record.parent.filter(|&p| self.get(p).is_some());
        self.sessions
            .push(Session::new(id, host, directory, record));
        self.summary_revision += 1;
        self.save_revision += 1;
        id
    }

    /// Forget everything about a session. Its empty slot stays, so no other
    /// session takes its ID and late events find nothing to change.
    pub fn delete(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.get_mut(id.0) {
            let next_summary = session.summary_revision + 1;
            let record = Record {
                deleted: true,
                uuid: Some(session.uuid),
                ..Record::default()
            };
            *session = Session::new(id, session.host.take(), PathBuf::new(), record);
            session.summary_revision = next_summary;
            self.summary_revision += 1;
            self.save_revision += 1;
            for child in &mut self.sessions {
                if child.parent == Some(id) {
                    child.parent = None;
                    child.summary_revision += 1;
                }
            }
        }
    }

    pub fn promote(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.get_mut(id.0)
            && session.parent.take().is_some()
        {
            self.touch_summary(id);
        }
    }

    /// Record where a session is in the user's workflow. This is not activity.
    pub fn set_stage(&mut self, id: SessionId, stage: Option<String>) {
        if let Some(session) = self.sessions.get_mut(id.0)
            && session.meta.stage != stage
        {
            session.meta.stage = stage;
            self.touch_summary(id);
        }
    }

    pub fn set_title(&mut self, id: SessionId, title: String) {
        if let Some(session) = self.sessions.get_mut(id.0)
            && session.meta.title.as_deref() != Some(title.as_str())
        {
            session.meta.title = Some(title);
            self.touch_summary(id);
        }
    }

    pub fn set_link(&mut self, id: SessionId, key: String, state: Option<String>) {
        if let Some(session) = self.sessions.get_mut(id.0) {
            let changed = if let Some(state) = state {
                if session.meta.links.get(&key) == Some(&state) {
                    false
                } else {
                    session.meta.links.insert(key, state);
                    true
                }
            } else {
                session.meta.links.remove(&key).is_some()
            };
            if changed {
                self.touch_summary(id);
            }
        }
    }

    /// Queue the draft. Only notify Lua if no setup is already in progress.
    pub fn queue(&mut self, id: SessionId) -> bool {
        let Some(session) = self.sessions.get_mut(id.0) else {
            return false;
        };
        if session.setup.is_none() || !session.turns.is_empty() || session.draft.trim().is_empty() {
            return false;
        }
        session.push_prompt(None);
        let notify = !matches!(session.setup, Some(Setup::Running { .. }));
        self.touch_summary(id);
        notify
    }

    /// An existing directory is final. Only one setup may run at a time.
    pub fn begin_setup(&mut self, id: SessionId) -> bool {
        let Some(setup @ (Setup::Deferred | Setup::Failed(_))) = self.setup_mut(id) else {
            return false;
        };
        *setup = Setup::Running {
            since: SystemTime::now(),
            step: None,
        };
        self.touch_summary(id);
        true
    }

    pub fn report_setup(&mut self, id: SessionId, text: String) {
        if let Some(Setup::Running { step, .. }) = self.setup_mut(id) {
            *step = Some(text);
            self.touch_summary(id);
        }
    }

    pub fn fail_setup(&mut self, id: SessionId, reason: String) {
        if let Some(setup) = self.setup_mut(id) {
            *setup = Setup::Failed(reason);
            self.restore_queued(id);
            self.touch_summary(id);
        }
    }

    fn setup_mut(&mut self, id: SessionId) -> Option<&mut Setup> {
        self.sessions.get_mut(id.0)?.setup.as_mut()
    }

    /// Finish the setup. The session stays in the project where it was created
    /// unless another one is named.
    pub fn place(&mut self, id: SessionId, directory: PathBuf, project: Option<PathBuf>) -> bool {
        let Some(session) = self.sessions.get_mut(id.0).filter(|s| s.setup.is_some()) else {
            return false;
        };
        let old_project = session.project().to_owned();
        let project = project.unwrap_or_else(|| old_project.clone());
        session.meta.project = Some(project).filter(|project| *project != directory);
        session.directory = directory;
        session.setup = None;
        if session.project() != old_project {
            self.project_revision += 1;
        }
        self.touch_summary(id);
        true
    }

    /// Change where a session works from its next turn on. Keeps its project
    /// unless another one is named. Returns the previous directory and project
    /// if either changed.
    pub fn relocate(
        &mut self,
        id: SessionId,
        directory: PathBuf,
        project: Option<PathBuf>,
    ) -> Option<(PathBuf, PathBuf)> {
        let session = self.sessions.get(id.0)?;
        let project = project.unwrap_or_else(|| session.project().to_owned());
        self.set_directory(id, directory, project)
    }

    fn set_directory(
        &mut self,
        id: SessionId,
        directory: PathBuf,
        project: PathBuf,
    ) -> Option<(PathBuf, PathBuf)> {
        let session = self
            .sessions
            .get_mut(id.0)
            .filter(|s| s.setup.is_none() && !s.deleted)?;
        if session.directory == directory && session.project() == project {
            return None;
        }
        let old_project = session.project().to_owned();
        session.meta.project = Some(project).filter(|project| *project != directory);
        let old = std::mem::replace(&mut session.directory, directory);
        if session.project() != old_project {
            self.project_revision += 1;
        }
        self.touch_summary(id);
        Some((old, old_project))
    }

    pub fn restore_queued(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.get_mut(id.0).filter(|s| s.queued()) {
            if session.latest().is_some_and(|t| !t.observed) {
                session.local.draft = session.draft_for_save();
            }
            session.turns.pop();
            session.history_revision += 1;
            session.revision += 1;
            self.touch_summary(id);
        }
    }

    pub fn set_draft(&mut self, id: SessionId, text: String) -> Option<()> {
        let session = self.sessions.get_mut(id.0)?;
        session.local.draft_revision += 1;
        session.local.draft = text;
        self.save_revision += 1;
        Some(())
    }

    pub fn set_option(&mut self, id: SessionId, option: String, value: String) {
        if let Some(session) = self.sessions.get_mut(id.0) {
            let changed = session.meta.options.get(&option) != Some(&value);
            session.dirty_options.insert(option.clone());
            session.meta.options.insert(option, value);
            session.options_revision += 1;
            self.request_save();
            if changed {
                self.touch_status(id);
            }
        }
    }

    /// Keep the last accepted thread until another provider accepts a turn.
    pub fn set_backend(&mut self, id: SessionId, backend: String, remember: bool) -> bool {
        let Some(session) = self
            .sessions
            .get_mut(id.0)
            .filter(|s| !s.busy() && !s.deleted)
        else {
            return false;
        };
        if session.meta.backend.as_ref() != Some(&backend) {
            if remember {
                let old = session.provider_or("").to_owned();
                session
                    .provider_options
                    .insert(old, std::mem::take(&mut session.meta.options));
                session.meta.options = session
                    .provider_options
                    .remove(&backend)
                    .unwrap_or_default();
            } else {
                session.meta.options.clear();
                session.provider_options.clear();
            }
            session.local.send_failed = false;
            session.meta.backend = Some(backend);
            session.options_run = None;
            session.dirty_options.clear();
            session.options_revision += 1;
            self.touch_summary(id);
        }
        true
    }

    /// A late suggestion must never replace a rename or follow a provider switch.
    pub fn replace_title(
        &mut self,
        id: SessionId,
        conversation: &ConversationRef,
        expected: &str,
        title: String,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(id.0) else {
            return false;
        };
        if session.meta.conversation.as_ref() != Some(conversation)
            || session.meta.title.as_deref() != Some(expected)
            || title == expected
            || title.trim().is_empty()
        {
            return false;
        }
        session.meta.title = Some(title);
        self.touch_summary(id);
        true
    }

    pub fn submit(&mut self, id: SessionId) -> Option<Submission> {
        let submission = self.sessions.get_mut(id.0)?.submit(None)?;
        self.touch_summary(id);
        Some(submission)
    }

    pub fn follow_up(
        &mut self,
        id: SessionId,
        text: String,
        origin: Option<Origin>,
    ) -> Option<Submission> {
        let session = self.sessions.get_mut(id.0)?;
        let mut submission = session.submit(Some(text))?;
        session.turns.last_mut()?.origin.clone_from(&origin);
        submission.origin = origin;
        self.touch_summary(id);
        Some(submission)
    }

    /// Send the draft, or a prompt that leaves it alone, to the running turn.
    pub fn steer(
        &mut self,
        id: SessionId,
        prompt: Option<String>,
        origin: Option<Origin>,
    ) -> Option<Action> {
        self.sessions.get_mut(id.0)?.steer(prompt, origin)
    }

    /// Reserve a single reply until the provider resolves it or dispatch fails.
    pub fn respond(&mut self, response: Response) -> Option<Action> {
        let session = self.sessions.get_mut(response.run.session.0)?;
        let turn = session.turns.last_mut()?;
        if turn.id != response.run || !turn.active() {
            return None;
        }
        let request = turn
            .requests
            .iter_mut()
            .find(|r| r.id == response.request)?;
        if request.responding || !request.actions.iter().any(|a| a.id == response.action) {
            return None;
        }
        request.responding = true;
        session.revision += 1;
        Some(Action::Respond(response))
    }

    pub fn mark_read(&mut self, id: SessionId, through: i64) {
        if let Some(s) = self.sessions.get_mut(id.0)
            && through > s.summary.read_at
        {
            s.summary.read_at = through;
            self.touch_summary(id);
        }
    }

    pub fn restore_window(&mut self, id: SessionId, limit: usize) {
        if let Some(s) = self.sessions.get_mut(id.0) {
            s.local.restore_limit = Some(limit);
        }
    }

    pub fn unload_history(&mut self, id: SessionId, anchored: bool) -> bool {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return false;
        };
        if s.busy()
            || s.pagination.loading_older
            || s.pagination.history != History::Ready
            || s.meta.conversation.is_none()
        {
            return false;
        }
        s.local.restore_limit = anchored.then_some(if s.has_older() { s.turns.len() } else { 0 });
        s.turns = Vec::new();
        s.pagination.history = History::Unloaded;
        s.pagination.pages = Pagination::Provider(None);
        s.history_revision += 1;
        s.revision += 1;
        true
    }

    pub fn load_older(&mut self, id: SessionId) -> Option<Action> {
        self.load_older_page(id, HISTORY_PAGE)
    }

    pub fn load_older_page(&mut self, id: SessionId, limit: usize) -> Option<Action> {
        let s = self.sessions.get_mut(id.0)?;
        if s.syncing
            || s.pagination.history != History::Ready
            || s.pagination.loading_older
            || s.outdated()
        {
            return None;
        }
        if !s.has_older() {
            return None;
        }
        let action = s.request_page(limit.clamp(1, HISTORY_PAGE))?;
        s.pagination.loading_older = true;
        Some(action)
    }

    pub fn load_history(&mut self, id: SessionId) -> Option<Action> {
        self.load_recent(id, 1)
    }

    pub fn cancel_history(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.get_mut(id.0)
            && session.pagination.history == History::Loading
        {
            session.pagination.history = History::Unloaded;
            session.local.restore_limit = None;
            session.revision += 1;
        }
    }

    pub fn load_recent(&mut self, id: SessionId, initial: usize) -> Option<Action> {
        let session = self.sessions.get_mut(id.0)?;
        if session.syncing
            || (!matches!(session.pagination.history, History::Failed(_)) && !session.outdated())
        {
            return None;
        }
        session.meta.conversation.as_ref()?;
        let added = session.activity.saturating_sub(session.seen_activity);
        let limit = match session.restore_limit {
            Some(0) => 0,
            Some(n) => n.saturating_add(added),
            None if session.turns.is_empty() => initial,
            None if !session.has_older() => 0,
            None => session.turns.len().saturating_add(added),
        };
        session.pagination.older_failed = false;
        session.pagination.history = History::Loading;
        session.pagination.newer.clear();
        session.pagination.pages = if self.local_history && session.host.is_none() {
            Pagination::Stored(None)
        } else {
            Pagination::Provider(Some(HistoryCursor {
                segment: session.previous_conversations.len(),
                ..Default::default()
            }))
        };
        session.local.restore_limit = Some(limit);
        session.revision += 1;
        session.seen_activity = session.activity;
        session.remaining_history()
    }

    pub fn set_syncing(&mut self, id: SessionId, syncing: bool) {
        if let Some(s) = self.sessions.get_mut(id.0) {
            s.local.syncing = syncing;
        }
    }

    pub fn append_history(
        &mut self,
        id: SessionId,
        mut turns: Vec<Turn>,
        activity: usize,
        at: i64,
    ) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        let Some(last) = turns.last() else { return };
        s.local.committed = Some(last.uuid);
        if let Status::Finished(outcome) = &last.status {
            s.summary.result = Some(outcome.into());
        }
        s.summary.completed_at = at;
        s.updated_at = s.updated_at.max(at);
        if s.pagination.history == History::Ready && !s.outdated() {
            for (i, t) in turns.iter_mut().enumerate() {
                t.id.index = s.turns.len() + i;
            }
            s.turns.extend(turns);
            s.seen_activity = activity;
            s.history_revision += 1;
        }
        s.activity = activity;
        s.revision += 1;
        self.touch_summary(id);
    }

    pub fn remember_committed(&mut self, committed: &std::collections::HashMap<Uuid, Uuid>) {
        for session in &mut self.sessions {
            session.local.committed = committed.get(&session.uuid).copied();
        }
    }

    pub fn apply_stored(&mut self, page: StoredPage) -> bool {
        let Some(s) = self.sessions.get_mut(page.session.0) else {
            return false;
        };
        if s.deleted || (!s.pagination.loading_older && s.pagination.history != History::Loading) {
            return false;
        }
        if !s.pagination.loading_older && s.active_turn().is_none() {
            let local = page.turns.len();
            s.local.joined = page
                .join_index
                .filter(|index| *index != local)
                .map(|provider| (provider, local));
        }
        if let Some((activity, at)) = page.recovered
            && s.activity < activity
            && let Some(Status::Finished(outcome)) = page.turns.last().map(|t| &t.status)
        {
            s.activity = activity;
            s.seen_activity = activity;
            s.summary.result = Some(outcome.into());
            s.summary.completed_at = at;
            s.updated_at = at;
            s.summary_revision += 1;
        }
        let before_summary = s.summary_revision;
        s.pagination.pages = match s.pagination.pages {
            Pagination::Remote { .. } => Pagination::Remote {
                has_older: page.before.is_some(),
            },
            _ => Pagination::Stored(page.before),
        };
        s.pagination.older_failed = page.failed.is_some();
        if s.pagination.loading_older {
            s.pagination.loading_older = false;
            s.prepend(page.turns);
        } else if page.turns.is_empty()
            && let Some(PageFailure::Read(reason)) = page.failed
        {
            s.fail_window(reason);
        } else {
            s.finish_window(page.turns);
        }
        s.revision += 1;
        self.save_revision += 1;
        if s.summary_revision != before_summary || page.recovered.is_some() {
            self.summary_revision += 1;
        }
        true
    }

    pub fn apply(&mut self, event: AgentEvent) -> bool {
        match event {
            AgentEvent::Title {
                session,
                conversation,
                seed,
                title,
            } => self.replace_title(session, &conversation, &seed, title),
            AgentEvent::Turn {
                run,
                change,
                duration_ms,
                native_turn_id,
                joined_uuid,
            } => {
                let Some(s) = self.sessions.get_mut(run.session.0) else {
                    return false;
                };
                let before = s.summary_revision;
                let run = s.local_run(run);
                let steered = matches!(change, Change::Steered(Ok(())));
                let applied = s.apply(run, change, duration_ms);
                if applied && (s.summary_revision != before || steered) {
                    self.save_revision += 1;
                }
                if applied
                    && (native_turn_id.is_some() || joined_uuid.is_some())
                    && let Some(turn) = s.turns.last_mut().filter(|t| t.id == run)
                {
                    turn.identify(joined_uuid, native_turn_id);
                }
                if s.summary_revision != before {
                    self.summary_revision += 1;
                }
                applied
            }
            AgentEvent::Directory { .. } | AgentEvent::Signal { .. } => false,
            AgentEvent::Background { run, count } => {
                let changed = self
                    .sessions
                    .get_mut(run.session.0)
                    .filter(|s| s.background.0 == Some(run) && s.background.1 != count)
                    .map(|s| s.background.1 = count)
                    .is_some();
                if changed {
                    self.touch_status(run.session);
                }
                changed
            }
            AgentEvent::Context { run, context } => {
                let changed = self
                    .sessions
                    .get_mut(run.session.0)
                    .filter(|s| s.background.0 == Some(run) && s.context != Some(context))
                    .map(|s| s.context = Some(context))
                    .is_some();
                if changed {
                    self.touch_summary(run.session);
                }
                changed
            }
            AgentEvent::Options { run, options } => {
                let changed = self
                    .sessions
                    .get_mut(run.session.0)
                    .filter(|s| !s.deleted && s.options_run == Some(run))
                    .is_some_and(|s| {
                        let mut changed = false;
                        for (key, value) in options {
                            if !s.dirty_options.contains(&key)
                                && s.meta.options.get(&key) != Some(&value)
                            {
                                s.meta.options.insert(key, value);
                                changed = true;
                            }
                        }
                        if changed {
                            s.options_revision += 1;
                        }
                        changed
                    });
                if changed {
                    self.touch_summary(run.session);
                }
                changed
            }
            AgentEvent::History {
                session,
                conversation,
                older,
                result,
            } => {
                let Some(s) = self.sessions.get_mut(session.0) else {
                    return false;
                };
                if !s.pagination.loading_older && s.pagination.history != History::Loading {
                    return false;
                }
                let expected = match &s.pagination.pages {
                    Pagination::Provider(Some(cursor)) => cursor.conversation(s),
                    _ => s.meta.conversation.as_ref(),
                };
                if expected != Some(&conversation) {
                    return false;
                }
                let before = s.summary_revision;
                match result {
                    Err(_) if s.pagination.loading_older => {
                        s.pagination.loading_older = false;
                        s.pagination.older_failed = true;
                    }
                    Err(reason) if matches!(s.pagination.pages, Pagination::Provider(_)) => {
                        s.fail_window(reason)
                    }
                    Err(_) => return false,
                    Ok(mut history) => {
                        let Pagination::Provider(next) = &mut s.pagination.pages else {
                            return false;
                        };
                        self.save_revision += 1;
                        let cursor = next.take().unwrap_or_else(|| HistoryCursor {
                            segment: s.previous_conversations.len(),
                            ..Default::default()
                        });
                        s.drop_live(&cursor, &mut history);
                        let (mut turns, next) = s.backfill_page(cursor, history, older);
                        let previous = next.as_ref().is_some_and(|c| c.older.is_none());
                        s.pagination.pages = Pagination::Provider(next);
                        if s.pagination.loading_older {
                            s.pagination.loading_older = false;
                            s.pagination.older_failed = false;
                            s.prepend(turns);
                        } else {
                            turns.append(&mut s.pagination.newer);
                            if previous
                                && s.restore_limit
                                    .is_some_and(|limit| limit == 0 || turns.len() < limit)
                            {
                                s.pagination.newer = turns;
                                return true;
                            }
                            s.finish_window(turns);
                        }
                    }
                }
                s.revision += 1;
                if s.summary_revision != before {
                    self.summary_revision += 1;
                }
                true
            }
        }
    }

    pub fn disconnected(&mut self, provider: &str, default: &str, reason: &str) {
        self.save_revision += 1;
        let mut touched = false;
        for session in &mut self.sessions {
            let before = session.summary_revision;
            if let Pagination::Provider(Some(cursor)) = &session.pagination.pages
                && cursor
                    .conversation(session)
                    .is_some_and(|r| r.provider == provider)
            {
                if session.pagination.loading_older {
                    session.pagination.loading_older = false;
                    session.pagination.older_failed = true;
                } else if session.pagination.history == History::Loading {
                    session.fail_window(reason.into());
                    session.revision += 1;
                }
            }
            if session.provider_or(default) == provider
                && let Some(run) = session.active_turn().map(|t| t.id)
            {
                session.apply(run, Change::Finished(Outcome::Failed(reason.into())), None);
            }
            touched |= session.summary_revision != before;
        }
        if touched {
            self.summary_revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_short_single_line_titles() {
        assert_eq!(
            valid_title("  SQLite session titles ").as_deref(),
            Some("SQLite session titles")
        );
        assert_eq!(valid_title(&"ñ".repeat(80)), Some("ñ".repeat(80)));
        for invalid in ["", "   ", "Title\nMore", "a\x1b[0m", &"x".repeat(81)] {
            assert_eq!(valid_title(invalid), None);
        }
    }

    #[test]
    fn an_unavailable_previous_thread_can_be_retried_without_losing_the_new_one() {
        let mut ws = Workspace::default();
        let previous = ConversationRef {
            provider: "codex".into(),
            native_id: "one".into(),
        };
        let current = ConversationRef {
            provider: "claude".into(),
            native_id: "two".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(current.clone()),
                    ..Default::default()
                },
                previous_conversations: vec![Segment {
                    conversation: previous.clone(),
                    end: 1,
                }],
                ..Record::default()
            },
        );
        ws.load_recent(session, 4).unwrap();
        let page = |conversation, older, result| AgentEvent::History {
            session,
            conversation,
            older,
            result,
        };
        let turn = |text: &str| HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: text.into(),
            items: vec![],
            outcome: Outcome::Completed,
        };
        ws.apply(page(current.clone(), None, Ok(vec![turn("new")])));
        ws.apply(page(previous.clone(), None, Err("offline".into())));
        let s = ws.get(session).unwrap();
        assert_eq!(s.pagination.history, History::Ready);
        assert_eq!(s.turns[0].prompt, "new");
        assert_eq!(
            s.turns[0].provider_change,
            Some(("codex".into(), "claude".into()))
        );
        assert!(s.pagination.older_failed);
        assert!(
            matches!(ws.load_older(session), Some(Action::LoadHistory { conversation, cursor: None, .. }) if conversation == previous)
        );
        ws.apply(page(
            previous.clone(),
            Some("more".into()),
            Ok(vec![turn("old")]),
        ));
        assert_eq!(ws.get(session).unwrap().turns[0].prompt, "old");
        assert_eq!(ws.get(session).unwrap().turns[0].provider_change, None);
        assert!(
            matches!(ws.load_older(session), Some(Action::LoadHistory { conversation, cursor: Some(token), .. }) if conversation == previous && token == "more")
        );
        assert_eq!(
            ws.follow_up(session, "continue".into(), None)
                .unwrap()
                .conversation,
            Some(current)
        );
    }

    #[test]
    fn a_provider_change_belongs_only_to_the_first_prompt_across_pages() {
        let mut ws = Workspace::default();
        let current = ConversationRef {
            provider: "claude".into(),
            native_id: "two".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(current.clone()),
                    ..Default::default()
                },
                previous_conversations: vec![Segment {
                    conversation: ConversationRef {
                        provider: "codex".into(),
                        native_id: "one".into(),
                    },
                    end: 1,
                }],
                ..Record::default()
            },
        );
        let page = |prompt: &str, older| AgentEvent::History {
            session,
            conversation: current.clone(),
            older,
            result: Ok(vec![HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt: prompt.into(),
                items: vec![],
                outcome: Outcome::Completed,
            }]),
        };
        ws.load_history(session).unwrap();
        assert!(ws.apply(page("second", Some("older".into()))));
        let latest = ws.get(session).unwrap().latest().unwrap();
        assert_eq!(latest.provider_change, None);
        let id = latest.id;
        ws.load_older(session).unwrap();
        assert!(ws.apply(page("first", None)));
        let turns = &ws.get(session).unwrap().turns;
        assert_eq!(
            turns[0].provider_change,
            Some(("codex".into(), "claude".into()))
        );
        assert_eq!(turns[1].provider_change, None);
        assert_eq!(turns[1].id, id);
    }

    #[test]
    fn stored_pages_ignore_repeated_threads_and_provider_disconnects() {
        let mut ws = Workspace::default();
        ws.set_local_history(true);
        let thread = |name: &str| ConversationRef {
            provider: name.into(),
            native_id: "one".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(thread("codex")),
                    ..Default::default()
                },
                activity: 6,
                previous_conversations: vec![
                    Segment {
                        conversation: thread("codex"),
                        end: 2,
                    },
                    Segment {
                        conversation: thread("claude"),
                        end: 5,
                    },
                ],
                ..Record::default()
            },
        );
        let page = |before| StoredPage {
            session,
            before,
            turns: vec![],
            failed: None,
            recovered: None,
            join_index: None,
        };
        assert!(matches!(
            ws.load_recent(session, 4),
            Some(Action::LoadHistory {
                limit: 4,
                cursor: None,
                ..
            })
        ));
        ws.disconnected("codex", "codex", "offline");
        assert!(ws.apply_stored(page(Some(3))));
        assert!(matches!(
            ws.load_older_page(session, 3),
            Some(Action::LoadHistory {
                limit: 3,
                cursor: None,
                ..
            })
        ));
        ws.disconnected("codex", "codex", "offline");
        assert!(ws.apply_stored(page(None)));
        assert!(ws.load_older(session).is_none());
    }

    #[test]
    fn full_replay_providers_interleave_without_duplicate_turns() {
        let mut ws = Workspace::default();
        let a = ConversationRef {
            provider: "a".into(),
            native_id: "1".into(),
        };
        let b = ConversationRef {
            provider: "b".into(),
            native_id: "1".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(a.clone()),
                    ..Default::default()
                },
                activity: 5,
                previous_conversations: [a.clone(), b.clone(), a.clone(), b.clone()]
                    .into_iter()
                    .enumerate()
                    .map(|(index, conversation)| Segment {
                        conversation,
                        end: index + 1,
                    })
                    .collect(),
                ..Record::default()
            },
        );
        ws.load_recent(session, 0).unwrap();
        for expected in [&a, &b, &a, &b, &a] {
            let Some(Action::LoadHistory { conversation, .. }) =
                ws.get(session).unwrap().remaining_history()
            else {
                panic!()
            };
            assert_eq!(&conversation, expected);
            let turns: &[&str] = if expected == &a {
                &["1", "3", "5"]
            } else {
                &["2", "4"]
            };
            ws.apply(AgentEvent::History {
                session,
                conversation,
                older: None,
                result: Ok(turns
                    .iter()
                    .map(|text| HistoricalTurn {
                        provider_change: None,
                        native_turn_id: None,
                        duration_ms: None,
                        prompt: text.to_string(),
                        items: vec![],
                        outcome: Outcome::Completed,
                    })
                    .collect()),
            });
        }
        let turns = &ws.get(session).unwrap().turns;
        assert_eq!(
            turns.iter().map(|t| t.prompt.as_str()).collect::<Vec<_>>(),
            ["1", "2", "3", "4", "5"]
        );
        let ab = Some(("a".to_owned(), "b".to_owned()));
        let ba = Some(("b".to_owned(), "a".to_owned()));
        assert_eq!(
            turns.iter().map(|t| &t.provider_change).collect::<Vec<_>>(),
            [&None, &ab, &ba, &ab, &ba]
        );
    }

    #[test]
    fn an_origin_stays_out_of_the_text_and_older_frames_still_decode() {
        let conversation = ConversationRef {
            provider: "a".into(),
            native_id: "1".into(),
        };
        let load = |prompt: String, items| {
            let mut ws = Workspace::default();
            let record = Record {
                meta: SessionMeta {
                    conversation: Some(conversation.clone()),
                    ..Default::default()
                },
                ..Record::default()
            };
            let session = ws.restore("/work".into(), record);
            ws.load_recent(session, 1).unwrap();
            ws.apply(AgentEvent::History {
                session,
                conversation: conversation.clone(),
                older: None,
                result: Ok(vec![HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
                    prompt,
                    items,
                    outcome: Outcome::Completed,
                }]),
            });
            (ws, session)
        };
        let origin =
            |kind: &str| Origin(serde_json::json!({ "kind": kind, "data": "</naive-origin>" }));

        let (mut ws, session) = load("first".into(), vec![]);
        let submission = ws
            .follow_up(session, "Finished".into(), Some(origin("report")))
            .unwrap();
        assert_eq!(submission.origin, Some(origin("report")));
        assert_eq!(submission.text, "Finished");
        let started = Change::Started(conversation.clone());
        ws.apply(AgentEvent::turn(submission.run, started));
        let Some(Action::Steer {
            text, origin: sent, ..
        }) = ws.steer(session, Some("Also this".into()), Some(origin("message")))
        else {
            panic!("expected a steer")
        };
        assert_eq!(
            (text.as_str(), sent),
            ("Also this", Some(origin("message")))
        );
        let live = &ws.get(session).unwrap().turns[1];
        assert_eq!(live.prompt, "Finished");
        assert_eq!(live.items[0].text, "Also this");

        let steered = ItemSnapshot {
            id: "s".into(),
            info: ItemInfo {
                kind: "prompt".into(),
                title: String::new(),
                status: ItemStatus::Completed,
                data: SharedValue::Null,
            },
            text: Some(origin("message").attach(&text)),
        };
        let context = "<naive-context bytes=2>\nhi\n</naive-context>\n\nFinished";
        let (saved, id) = load(origin("report").attach(context), vec![steered]);
        let turn = &saved.get(id).unwrap().turns[0];
        assert_eq!((&turn.prompt, &turn.origin), (&live.prompt, &live.origin));
        assert_eq!(turn.items[0].text, "Also this");
        assert_eq!(turn.items[0].info.data, live.items[0].info.data);

        for text in [
            "<naive-origin bytes=9>\n{}\n</naive-origin>\n\nHi",
            "<naive-origin bytes=2>\n[]\n</naive-origin>\n\nHi",
            "<naive-origin bytes=1>\né\n</naive-origin>\n\nHi",
            "See <naive-origin bytes=2>\n{}\n</naive-origin>\n\nHi",
        ] {
            let (saved, id) = load(text.into(), vec![]);
            let turn = &saved.get(id).unwrap().turns[0];
            assert_eq!((turn.prompt.as_str(), &turn.origin), (text, &None));
        }
    }

    #[test]
    fn directories_identify_projects_even_when_names_match() {
        let mut workspace = Workspace::default();
        let first = workspace.open("/a/app".into());
        let other = workspace.open("/b/app".into());
        assert_ne!(first, other);
        workspace.set_draft(first, "hello".into()).unwrap();
        assert_eq!(workspace.open("/a/app".into()), first);
        assert_eq!(workspace.sessions().len(), 2);
        assert_eq!(workspace.get(first).unwrap().draft, "hello");
        assert!(workspace.get(other).unwrap().draft.is_empty());
    }

    #[test]
    fn turn_keys_stay_unique_across_replacements_and_backfill() {
        let mut ws = Workspace::default();
        let conversation = ConversationRef {
            provider: "codex".into(),
            native_id: "thread".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(conversation.clone()),
                    ..Default::default()
                },
                ..Record::new()
            },
        );
        let hist = |prompt: &str| HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: prompt.into(),
            items: vec![],
            outcome: Outcome::Completed,
        };
        ws.replace_history(session, vec![hist("one"), hist("two")], false);
        let first_keys: Vec<u64> = ws
            .get(session)
            .unwrap()
            .turns
            .iter()
            .map(|t| t.key)
            .collect();
        assert_eq!(first_keys, vec![1, 2]);
        assert!(!ws.get(session).unwrap().has_older());
        assert!(ws.load_older(session).is_none());

        ws.replace_history(session, vec![hist("reloaded")], true);
        let replaced_keys: Vec<u64> = ws
            .get(session)
            .unwrap()
            .turns
            .iter()
            .map(|t| t.key)
            .collect();
        assert_eq!(replaced_keys, vec![3]);
        assert!(matches!(
            ws.load_older(session),
            Some(Action::LoadHistory { cursor: None, .. })
        ));
        assert!(ws.apply_stored(StoredPage {
            session,
            turns: vec![Turn::historical(RunId::session(session), hist("older"))],
            before: None,
            join_index: None,
            recovered: None,
            failed: None,
        }));
        let backfilled_keys: Vec<u64> = ws
            .get(session)
            .unwrap()
            .turns
            .iter()
            .map(|t| t.key)
            .collect();
        assert_eq!(backfilled_keys, vec![4, 3]);
        assert!(!ws.get(session).unwrap().has_older());

        let sub = ws.follow_up(session, "live".into(), None).unwrap();
        ws.apply(AgentEvent::turn(
            sub.run,
            Change::Started(conversation.clone()),
        ));
        let live_key = ws.get(session).unwrap().turns.last().unwrap().key;
        assert_eq!(live_key, 5);

        ws.sessions[session.0].pagination.history = History::Loading;
        ws.sessions[session.0].pagination.pages = Pagination::Provider(Some(HistoryCursor {
            segment: 0,
            ..Default::default()
        }));
        ws.apply(AgentEvent::History {
            session,
            conversation,
            older: None,
            result: Ok(vec![hist("h1"), hist("h2"), hist("h3")]),
        });
        let final_keys: Vec<u64> = ws
            .get(session)
            .unwrap()
            .turns
            .iter()
            .map(|t| t.key)
            .collect();
        assert_eq!(final_keys, vec![6, 7, 8, 5]);
    }

    #[test]
    fn remote_pagination_never_emits_a_bogus_cursor_and_ignores_out_of_bounds_ids() {
        let mut ws = Workspace::default();
        let conversation = ConversationRef {
            provider: "codex".into(),
            native_id: "thread".into(),
        };
        let session = ws.restore(
            "/work".into(),
            Record {
                meta: SessionMeta {
                    conversation: Some(conversation),
                    ..Default::default()
                },
                ..Record::new()
            },
        );
        ws.replace_history(session, vec![], true);
        assert_eq!(ws.get(session).unwrap().stored_before(), None);
        assert!(ws.get(session).unwrap().has_older());
        assert!(matches!(
            ws.load_older(session),
            Some(Action::LoadHistory { cursor: None, .. })
        ));
        assert!(ws.apply_stored(StoredPage {
            session,
            turns: vec![],
            before: Some(0),
            join_index: None,
            recovered: None,
            failed: None,
        }));
        assert!(ws.get(session).unwrap().has_older());
        assert_eq!(ws.get(session).unwrap().stored_before(), None);
        assert!(matches!(
            ws.load_older(session),
            Some(Action::LoadHistory { cursor: None, .. })
        ));
        assert!(ws.apply_stored(StoredPage {
            session,
            turns: vec![],
            before: None,
            join_index: None,
            recovered: None,
            failed: None,
        }));
        assert!(!ws.get(session).unwrap().has_older());
        assert!(ws.load_older(session).is_none());

        let missing = SessionId(99);
        ws.advertise(missing, None, None, 0);
        ws.project(missing, "/x".into(), Record::default());
        ws.observe_queue(missing, "q".into());
        ws.replace_history(missing, vec![], false);
        ws.restore_window(missing, 1);
        assert!(!ws.unload_history(missing, false));
        ws.set_syncing(missing, true);
        ws.append_history(missing, vec![], 1, 1);
    }
}
