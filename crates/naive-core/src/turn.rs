//! Sessions own a durable conversation reference. Wire request IDs stay in the adapter.
use crate::{Item, ItemInfo, ItemSnapshot, ItemStatus, Session, SessionId, Settings};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RunId {
    pub session: SessionId,
    /// Stable during a run, even when earlier turns move its display position.
    pub index: usize,
}

/// Identify a provider conversation across processes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationRef {
    pub provider: String,
    pub native_id: String,
}

/// A completed stretch of consecutive turns in a native conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub conversation: ConversationRef,
    /// Session activity at the next switch, independent of history pagination.
    pub end: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum History {
    Unloaded,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalTurn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_change: Option<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub prompt: String,
    pub items: Vec<ItemSnapshot>,
    pub outcome: Outcome,
}

impl HistoricalTurn {
    /// Only older prompts carry an origin frame. Without one, the prompt decides.
    pub fn matches_prompt(&self, id: Option<&str>, prompt: &str, origin: Option<&Origin>) -> bool {
        if let (Some(a), Some(b)) = (id, &self.native_turn_id) {
            return a == b;
        }
        let source = Prompt::decode(self.prompt.clone());
        source.origin.is_none_or(|source| Some(&source) == origin) && source.text == prompt
    }

    /// The prompt as the user or a plugin wrote it.
    pub fn text(&self) -> String {
        Prompt::decode(self.prompt.clone()).text
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Submission {
    #[serde(default = "crate::Uuid::now_v7")]
    pub turn_uuid: crate::Uuid,
    /// Durable count before the turn, for replay after a lost acknowledgement.
    pub(crate) activity: usize,
    pub conversation: Option<ConversationRef>,
    pub run: RunId,
    #[serde(with = "crate::path")]
    pub directory: PathBuf,
    pub text: String,
    pub origin: Option<Origin>,
    pub from_draft: bool,
    pub options: Settings,
    /// The local title a native suggestion may replace on a new conversation.
    pub title_seed: Option<String>,
    /// Transient host settings for the provider. Never saved to a session.
    pub integration: Option<Box<serde_json::Value>>,
}

impl Submission {
    pub fn attach_context(&mut self, context: &str) {
        self.text = format!(
            "<naive-context bytes={}>\n{context}\n</naive-context>\n\n{}",
            context.len(),
            self.text
        );
    }
}

/// A prompt without the frames that Naive has sent before it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub origin: Option<Origin>,
    pub handoff_context: Option<String>,
    pub text: String,
}

impl Prompt {
    pub fn decode(text: String) -> Self {
        let (origin, text) = Origin::detach(text);
        let (handoff_context, text) = match unframe(&text, "context") {
            Some((context, prompt)) => (Some(context.to_owned()), prompt.to_owned()),
            None => (None, text),
        };
        Self {
            origin,
            handoff_context,
            text,
        }
    }
}

/// Split a frame that starts the text from what follows it.
fn unframe<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let (length, body) = text
        .strip_prefix("<naive-")?
        .strip_prefix(name)?
        .strip_prefix(" bytes=")?
        .split_once(">\n")?;
    let (inner, rest) = body.split_at_checked(length.parse().ok()?)?;
    let end = rest.strip_prefix("\n</naive-")?.strip_prefix(name)?;
    Some((inner, end.strip_prefix(">\n\n")?))
}

/// What a plugin says about a prompt that it wrote. Naive gives it no meaning.
/// The store keeps it. Agents never receive it, but older provider histories
/// and snapshots for viewers carry it in a frame before the prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin(pub serde_json::Value);

impl Origin {
    pub fn attach(&self, text: &str) -> String {
        let origin = self.0.to_string();
        let bytes = origin.len();
        format!("<naive-origin bytes={bytes}>\n{origin}\n</naive-origin>\n\n{text}")
    }

    fn item_data(&self) -> serde_json::Value {
        serde_json::json!({ "origin": self.0 })
    }

    /// Recover the original prompt. Anything malformed is part of the prompt.
    pub fn detach(text: String) -> (Option<Self>, String) {
        let Some((origin, prompt)) = unframe(&text, "origin") else {
            return (None, text);
        };
        match serde_json::from_str::<serde_json::Value>(origin) {
            Ok(value) if value.is_object() => (Some(Self(value)), prompt.to_owned()),
            _ => (None, text),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub history: bool,
    pub interrupt: bool,
    pub steer: bool,
    pub respond: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    LoadHistory {
        follow: bool,
        session: SessionId,
        #[serde(with = "crate::path")]
        directory: PathBuf,
        conversation: ConversationRef,
        cursor: Option<String>,
        /// Number of newest turns to read. Zero restores an absolute anchor.
        limit: usize,
    },
    Submit(Submission),
    Steer {
        run: RunId,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    Interrupt(RunId),
    Respond(Response),
}

/// Both in tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextWindow {
    pub used: u64,
    pub limit: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentEvent {
    /// Native title generation can finish after the turn that requested it.
    Title {
        session: SessionId,
        conversation: ConversationRef,
        seed: String,
        title: String,
    },
    Turn {
        run: RunId,
        change: Change,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        native_turn_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        joined_uuid: Option<crate::Uuid>,
        /// Whole-turn elapsed time supplied with Change::Finished.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    /// Work that outlives the turn that started it, such as a shell command.
    Background { run: RunId, count: usize },
    /// Ephemeral backend data for plugins. Never part of the transcript.
    Signal { run: RunId, data: serde_json::Value },
    /// Where the agent of this run works now, as the backend reports it.
    Directory { run: RunId, path: String },
    /// How much of the model's window the conversation fills, even after its turn.
    Context { run: RunId, context: ContextWindow },
    /// Active option values reported by the backend for this run, even after its turn.
    Options {
        run: RunId,
        options: crate::Settings,
    },
    History {
        session: SessionId,
        conversation: ConversationRef,
        older: Option<String>,
        result: Result<Vec<HistoricalTurn>, String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// Attach to an already accepted prompt without consuming a local draft.
    Joined(ConversationRef, String),
    Progress(String),
    Activity(Option<String>),
    Started(ConversationRef),
    Steered(Result<(), String>),
    Item(ItemSnapshot),
    Delta {
        item: String,
        text: String,
    },
    Final {
        item: String,
        text: String,
    },
    Requested(Request),
    Resolved(String),
    ResponseFailed {
        request: String,
        reason: String,
    },
    Notice(String),
    Finished(Outcome),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub data: serde_json::Value,
    pub id: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub actions: Vec<RequestAction>,
    pub responding: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestAction {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub run: RunId,
    pub request: String,
    pub action: String,
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LastResult {
    Completed,
    Interrupted,
    Failed,
}
impl LastResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "completed" => Some(Self::Completed),
            "interrupted" => Some(Self::Interrupted),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

impl From<&Outcome> for LastResult {
    fn from(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Completed => Self::Completed,
            Outcome::Interrupted => Self::Interrupted,
            Outcome::Failed(_) => Self::Failed,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub result: Option<LastResult>,
    /// Unix microseconds. Zero means no completion.
    pub completed_at: i64,
    /// Latest acknowledged completion in Unix microseconds.
    pub read_at: i64,
}

impl Summary {
    pub fn unread(self) -> bool {
        self.completed_at > self.read_at
            && matches!(
                self.result,
                Some(LastResult::Completed | LastResult::Failed)
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Completed,
    Interrupted,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    /// Visible in the transcript, with no provider run to interrupt yet.
    Queued,
    Sending,
    Running,
    Finished(Outcome),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "WireTurn")]
pub struct Turn {
    #[serde(default = "crate::Uuid::now_v7")]
    pub uuid: crate::Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_turn_id: Option<String>,
    pub id: RunId,
    pub prompt: String,
    /// Providers on either side of a native conversation boundary.
    pub provider_change: Option<(String, String)>,
    pub origin: Option<Origin>,
    /// What the agent received before the prompt after a switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_context: Option<String>,
    pub prompt_status: ItemStatus,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Unix milliseconds at acceptance, for a process that takes over the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(skip)]
    pub(crate) started: Option<std::time::Instant>,
    pub items: Vec<Item>,
    #[serde(skip)]
    pub(crate) item_index: HashMap<String, usize>,
    pub requests: Vec<Request>,
    pub notice: Option<String>,
    /// A backend-defined key while the initial prompt or follow-up awaits confirmation.
    pub progress: Option<String>,
    /// Temporary backend activity independent of prompt delivery.
    pub activity: Option<String>,
    /// Monotonic client-local turn identity within a session.
    #[serde(skip)]
    pub key: u64,
    /// Increments when turn structure or item metadata changes, excluding plain text deltas.
    #[serde(skip)]
    pub structure_revision: u64,
    #[serde(skip)]
    pub(crate) observed: bool,
    #[serde(skip)]
    pub(crate) draft_revision: Option<u64>,
    /// Item ID of an unacknowledged follow-up prompt within `items`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) steering_item: Option<String>,
    /// The draft revision to restore on rejection, if the pending steer came from there.
    #[serde(skip)]
    pub(crate) steer_draft_revision: Option<u64>,
}

#[derive(Deserialize)]
pub(crate) struct WireTurn {
    #[serde(default = "crate::Uuid::now_v7")]
    uuid: crate::Uuid,
    #[serde(default)]
    native_turn_id: Option<String>,
    id: RunId,
    prompt: String,
    provider_change: Option<(String, String)>,
    origin: Option<Origin>,
    #[serde(default)]
    handoff_context: Option<String>,
    prompt_status: ItemStatus,
    status: Status,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    started_at: Option<i64>,
    items: Vec<Item>,
    requests: Vec<Request>,
    notice: Option<String>,
    progress: Option<String>,
    activity: Option<String>,
    #[serde(default)]
    draft_revision: Option<u64>,
    #[serde(default)]
    steering_item: Option<String>,
    #[serde(default)]
    steering: Option<(Option<u64>, usize)>,
}

impl WireTurn {
    pub(crate) fn into_turn_with_legacy(self) -> Result<(Turn, bool, bool), &'static str> {
        let legacy_from_draft = self.draft_revision.is_some();
        let legacy_steer_from_draft = self
            .steering
            .as_ref()
            .is_some_and(|(revision, _)| revision.is_some());
        let item_index: HashMap<String, usize> = if matches!(self.status, Status::Finished(_)) {
            HashMap::new()
        } else {
            self.items
                .iter()
                .enumerate()
                .map(|(index, item)| (item.id.clone(), index))
                .collect()
        };
        let steering_item = match (self.steering_item, self.steering) {
            (Some(id), _) => {
                if !self.items.iter().any(|item| item.id == id) {
                    return Err("invalid steering item");
                }
                Some(id)
            }
            (None, Some((_, index))) => {
                let item = self.items.get(index).ok_or("invalid steering index")?;
                Some(item.id.clone())
            }
            (None, None) => None,
        };
        Ok((
            Turn {
                uuid: self.uuid,
                native_turn_id: self.native_turn_id,
                id: self.id,
                prompt: self.prompt,
                provider_change: self.provider_change,
                origin: self.origin,
                handoff_context: self.handoff_context,
                prompt_status: self.prompt_status,
                status: self.status,
                duration_ms: self.duration_ms,
                started_at: self.started_at,
                started: None,
                items: self.items,
                item_index,
                requests: self.requests,
                notice: self.notice,
                progress: self.progress,
                activity: self.activity,
                key: 0,
                structure_revision: 0,
                observed: false,
                draft_revision: None,
                steering_item,
                steer_draft_revision: None,
            },
            legacy_from_draft,
            legacy_steer_from_draft,
        ))
    }
}

impl TryFrom<WireTurn> for Turn {
    type Error = &'static str;

    fn try_from(wire: WireTurn) -> Result<Self, Self::Error> {
        wire.into_turn_with_legacy().map(|(turn, _, _)| turn)
    }
}

impl Turn {
    pub(crate) fn identify(
        &mut self,
        joined_uuid: Option<crate::Uuid>,
        native_turn_id: Option<String>,
    ) {
        if let Some(uuid) = joined_uuid {
            self.uuid = uuid;
        }
        if native_turn_id.is_some() {
            self.native_turn_id = native_turn_id;
        }
    }

    pub fn matches_history(&self, other: &HistoricalTurn) -> bool {
        other.matches_prompt(
            self.native_turn_id.as_deref(),
            &self.prompt,
            self.origin.as_ref(),
        )
    }

    pub fn active(&self) -> bool {
        matches!(self.status, Status::Sending | Status::Running)
    }

    pub fn stored(id: RunId, source: HistoricalTurn, origin: Option<Origin>) -> Self {
        let mut turn = Self::new(id, source.prompt, None);
        turn.origin = origin;
        turn.prompt_status = ItemStatus::Completed;
        turn.items = source
            .items
            .into_iter()
            .map(|item| Item {
                id: item.id,
                info: item.info,
                text: item.text.unwrap_or_default(),
                revision: 0,
            })
            .collect();
        turn.status = Status::Finished(source.outcome);
        turn.duration_ms = source.duration_ms;
        turn.native_turn_id = source.native_turn_id;
        turn.provider_change = source.provider_change;
        turn
    }

    pub fn historical(id: RunId, source: HistoricalTurn) -> Self {
        let mut turn = Self::framed(id, source.prompt);
        turn.items.reserve(source.items.len());
        turn.prompt_status = ItemStatus::Completed;
        for mut snapshot in source.items {
            if snapshot.info.kind == "prompt"
                && let Some(text) = snapshot.text.take()
            {
                let (origin, text) = Origin::detach(text);
                snapshot.text = Some(text);
                if let Some(origin) = origin {
                    snapshot.info.data = origin.item_data().into();
                }
            }
            turn.snapshot(snapshot);
        }
        turn.finish(source.outcome, source.duration_ms);
        turn.provider_change = source.provider_change;
        turn.native_turn_id = source.native_turn_id;
        turn
    }

    pub(crate) fn framed(id: RunId, prompt: String) -> Self {
        let prompt = Prompt::decode(prompt);
        let mut turn = Self::new(id, prompt.text, None);
        turn.origin = prompt.origin;
        turn.handoff_context = prompt.handoff_context;
        turn
    }

    pub(crate) fn new(id: RunId, prompt: String, draft_revision: Option<u64>) -> Self {
        Self {
            id,
            prompt,
            uuid: crate::Uuid::now_v7(),
            native_turn_id: None,
            provider_change: None,
            origin: None,
            handoff_context: None,
            prompt_status: ItemStatus::Running,
            status: Status::Queued,
            duration_ms: None,
            started_at: None,
            started: None,
            items: Vec::new(),
            item_index: HashMap::new(),
            requests: Vec::new(),
            notice: None,
            observed: false,
            draft_revision,
            steering_item: None,
            steer_draft_revision: None,
            progress: None,
            activity: None,
            key: 0,
            structure_revision: 0,
        }
    }

    pub(crate) fn rebuild_item_index(&mut self) {
        self.item_index = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.id.clone(), index))
            .collect();
    }

    pub(crate) fn steer_index(&self) -> Option<usize> {
        let id = self.steering_item.as_deref()?;
        self.item_index
            .get(id)
            .copied()
            .filter(|&index| self.items.get(index).is_some_and(|item| item.id == id))
            .or_else(|| self.items.iter().position(|item| item.id == id))
    }

    pub(crate) fn steering_text(&self) -> Option<&str> {
        let index = self.steer_index()?;
        self.items.get(index).map(|item| item.text.as_str())
    }

    fn item(&mut self, id: String) -> (&mut Item, bool) {
        if let Some(&index) = self.item_index.get(&id)
            && index < self.items.len()
        {
            return (&mut self.items[index], false);
        }
        let index = self.items.len();
        self.items.push(Item {
            id: id.clone(),
            info: ItemInfo::message(ItemStatus::Running),
            text: String::new(),
            revision: 0,
        });
        self.item_index.insert(id, index);
        (&mut self.items[index], true)
    }

    fn snapshot(&mut self, snapshot: ItemSnapshot) {
        let (item, _) = self.item(snapshot.id);
        if item.info.status != ItemStatus::Running {
            return;
        }
        item.info = snapshot.info;
        if let Some(text) = snapshot.text {
            item.text = text;
        }
        item.revision += 1;
        self.structure_revision += 1;
    }

    fn write(&mut self, id: String, text: String, complete: bool) {
        let (item, added) = self.item(id);
        if item.info.status != ItemStatus::Running {
            return;
        }
        let was_foldable = item.is_foldable();
        if complete {
            item.text = text;
            item.info.status = ItemStatus::Completed;
        } else {
            item.text.push_str(&text);
        }
        let now_foldable = item.is_foldable();
        item.revision += 1;
        if added || complete || was_foldable != now_foldable {
            self.structure_revision += 1;
        }
    }

    /// Apply a change that concerns only this turn. Return any other.
    pub(crate) fn update(&mut self, change: Change) -> Result<bool, Box<Change>> {
        match change {
            Change::Progress(key) if self.progress.is_some() => {
                self.progress = Some(key);
                self.structure_revision += 1;
            }
            Change::Progress(_) => return Ok(false),
            Change::Activity(key) if self.status == Status::Running => {
                self.activity = key;
                self.structure_revision += 1;
            }
            Change::Activity(_) => return Ok(false),
            Change::Item(snapshot) => self.snapshot(snapshot),
            Change::Delta { item, text } => self.write(item, text, false),
            Change::Final { item, text } => self.write(item, text, true),
            Change::Requested(request) => {
                if !self.requests.iter().any(|r| r.id == request.id) {
                    self.requests.push(request);
                    self.structure_revision += 1;
                }
            }
            Change::Resolved(id) => {
                let before = self.requests.len();
                self.requests.retain(|r| r.id != id);
                if self.requests.len() != before {
                    self.structure_revision += 1;
                }
            }
            Change::ResponseFailed { request, reason } => {
                let Some(item) = self
                    .requests
                    .iter_mut()
                    .find(|r| r.id == request && r.responding)
                else {
                    return Ok(false);
                };
                item.responding = false;
                self.notice = Some(reason);
                self.structure_revision += 1;
            }
            Change::Notice(message) => {
                self.notice = Some(message);
                self.structure_revision += 1;
            }
            change => return Err(Box::new(change)),
        }
        Ok(true)
    }

    pub(crate) fn accept(&mut self) {
        if self.status == Status::Sending {
            self.started = Some(std::time::Instant::now());
            self.started_at = Some(crate::now_micros() / 1000);
        }
        self.status = Status::Running;
        self.progress = None;
        self.prompt_status = ItemStatus::Completed;
        self.structure_revision += 1;
    }

    pub(crate) fn steer(
        &mut self,
        text: String,
        origin: Option<&Origin>,
        draft_revision: Option<u64>,
    ) {
        self.push_steer(
            Item {
                id: String::new(),
                info: ItemInfo {
                    kind: "prompt".into(),
                    data: origin.map(Origin::item_data).unwrap_or_default().into(),
                    ..ItemInfo::message(ItemStatus::Running)
                },
                text,
                revision: 1,
            },
            draft_revision,
        );
    }

    pub(crate) fn push_steer(&mut self, mut item: Item, draft_revision: Option<u64>) {
        let index = self.items.len();
        let mut suffix = index;
        let id = loop {
            let candidate = format!("naive:steer:{suffix}");
            if !self.items.iter().any(|existing| existing.id == candidate) {
                break candidate;
            }
            suffix += 1;
        };
        item.id.clone_from(&id);
        self.items.push(item);
        self.item_index.insert(id.clone(), index);
        self.steering_item = Some(id);
        self.steer_draft_revision = draft_revision;
        self.progress = Some("sending".into());
        self.notice = None;
        self.structure_revision += 1;
    }

    pub(crate) fn settle_steer(
        &mut self,
        result: Result<(), String>,
    ) -> Option<(Option<u64>, usize)> {
        let index = self.steer_index();
        let revision = self.steer_draft_revision.take();
        self.steering_item.take()?;
        self.progress = None;
        let index = index?;
        let item = self.items.get_mut(index)?;
        item.revision += 1;
        item.info.status = match result {
            Ok(()) => ItemStatus::Completed,
            Err(reason) => {
                self.notice = Some(reason);
                ItemStatus::Failed
            }
        };
        self.structure_revision += 1;
        Some((revision, index))
    }

    pub(crate) fn stop_timer(&mut self, duration_ms: Option<u64>) {
        self.duration_ms = duration_ms.or_else(|| self.elapsed_ms());
        self.started = None;
    }

    /// Prefer the monotonic clock while the process that accepted the turn lives.
    pub fn elapsed_ms(&self) -> Option<u64> {
        self.duration_ms.or_else(|| {
            if let Some(started) = self.started {
                return u64::try_from(started.elapsed().as_millis()).ok();
            }
            u64::try_from((crate::now_micros() / 1000).saturating_sub(self.started_at?)).ok()
        })
    }

    fn finish(&mut self, outcome: Outcome, duration_ms: Option<u64>) {
        self.stop_timer(duration_ms);
        self.notice = None;
        for item in &mut self.items {
            if item.info.status == ItemStatus::Running {
                item.info.status = if item.info.kind == "message" && outcome == Outcome::Completed {
                    ItemStatus::Completed
                } else {
                    ItemStatus::Interrupted
                };
                item.revision += 1;
            }
        }
        self.item_index = HashMap::new();
        self.steering_item = None;
        self.steer_draft_revision = None;
        self.status = Status::Finished(outcome);
        self.structure_revision += 1;
        self.progress = None;
        self.activity = None;
        self.requests.clear();
    }
}

impl Action {
    pub fn session(&self) -> SessionId {
        match self {
            Self::LoadHistory { session, .. } => *session,
            Self::Submit(s) => s.run.session,
            Self::Steer { run, .. }
            | Self::Interrupt(run)
            | Self::Respond(Response { run, .. }) => run.session,
        }
    }
}

impl Session {
    pub fn provider_or<'a>(&'a self, default: &'a str) -> &'a str {
        let linked = self.meta.conversation.as_ref().map(|r| &r.provider);
        self.meta
            .backend
            .as_ref()
            .or(linked)
            .map_or(default, |name| name)
    }

    /// Only a thread already owned by this session and provider can be resumed.
    pub fn previous_segment(&self) -> Option<&crate::Segment> {
        self.previous_conversations
            .iter()
            .rev()
            .find(|segment| segment.conversation.provider == self.provider_or(""))
    }

    pub fn unseen_turns(&self) -> Option<usize> {
        if self.meta.conversation.as_ref()?.provider == self.provider_or("") {
            return Some(0);
        }
        Some(self.activity.saturating_sub(self.previous_segment()?.end))
    }

    pub fn latest(&self) -> Option<&Turn> {
        self.turns.last()
    }

    pub fn active_turn(&self) -> Option<&Turn> {
        self.latest().filter(|t| t.active())
    }

    /// Whether this is the latest run, which can still report after its turn.
    pub fn is_latest_run(&self, run: RunId) -> bool {
        self.background.0 == Some(run)
    }

    /// Unfinished work that the latest local run left behind. It can outlive the turn.
    pub fn background(&self) -> usize {
        self.background.1
    }

    /// The backend can keep working even when the transcript leaves the history cache.
    pub fn background_run(&self) -> Option<RunId> {
        self.background.0.filter(|_| self.background() > 0)
    }

    pub(crate) fn prepend_prompt(&self, prompt: &str) -> String {
        if self.draft.is_empty() {
            prompt.to_owned()
        } else {
            format!("{prompt}\n\n{}", self.draft)
        }
    }

    /// Keep unacknowledged input recoverable across restarts until the user edits again.
    pub fn draft_for_save(&self) -> String {
        if let Some(turn) = self.latest().filter(|t| t.status == Status::Queued) {
            return self.prepend_prompt(&turn.prompt);
        }
        if let Some(turn) = self.active_turn() {
            if turn.status == Status::Sending
                && turn.draft_revision == Some(self.local.draft_revision)
            {
                return turn.prompt.clone();
            }
            if turn.steer_draft_revision == Some(self.local.draft_revision)
                && let Some(text) = turn.steering_text()
            {
                return text.to_owned();
            }
        }
        self.draft.clone()
    }

    pub(crate) fn push_prompt(&mut self, prompt: Option<String>) {
        let run = RunId {
            session: self.id,
            index: self.turns.len(),
        };
        let revision = prompt.is_none().then_some(self.local.draft_revision);
        let text = prompt.unwrap_or_else(|| std::mem::take(&mut self.local.draft));
        let mut turn = Turn::new(run, text, revision);
        self.stamp_turn(&mut turn);
        self.turns.push(turn);
        self.background = (Some(run), 0);
        self.options_run = Some(run);
        self.dirty_options.clear();
        self.revision += 1;
    }

    pub(crate) fn submit(&mut self, prompt: Option<String>) -> Option<Submission> {
        if self.syncing
            || self.setup.is_some()
            || self.pagination.history != History::Ready
            || self.active_turn().is_some()
        {
            return None;
        }
        if self.queued() {
            if prompt.is_some() {
                return None;
            }
            self.revision += 1;
        } else {
            if prompt.as_deref().unwrap_or(&self.draft).trim().is_empty() {
                return None;
            }
            self.push_prompt(prompt);
        }
        let conversation = self
            .meta
            .conversation
            .as_ref()
            .filter(|r| r.provider == self.provider_or(""))
            .cloned();
        self.local.joined = None;
        let turn = self.turns.last_mut()?;
        self.options_run = Some(turn.id);
        self.dirty_options.clear();
        turn.status = Status::Sending;
        turn.progress = Some("sending".into());
        Some(Submission {
            turn_uuid: turn.uuid,
            activity: self.activity,
            conversation,
            run: turn.id,
            directory: self.directory.clone(),
            text: turn.prompt.clone(),
            origin: turn.origin.clone(),
            from_draft: turn.draft_revision.is_some(),
            options: self.meta.options.clone(),
            title_seed: None,
            integration: None,
        })
    }

    /// Whether another message can join the running turn.
    pub fn steerable(&self) -> bool {
        self.latest()
            .is_some_and(|turn| turn.status == Status::Running && turn.steering_item.is_none())
    }

    pub(crate) fn steer(
        &mut self,
        prompt: Option<String>,
        origin: Option<Origin>,
    ) -> Option<Action> {
        if !self.steerable() || prompt.as_ref().unwrap_or(&self.draft).trim().is_empty() {
            return None;
        }
        let revision = prompt.is_none().then_some(self.local.draft_revision);
        let text = prompt.unwrap_or_else(|| std::mem::take(&mut self.local.draft));
        let turn = self.turns.last_mut()?;
        turn.steer(text.clone(), origin.as_ref(), revision);
        self.revision += 1;
        Some(Action::Steer {
            run: turn.id,
            text,
            origin,
        })
    }

    pub(crate) fn apply(&mut self, run: RunId, change: Change, duration_ms: Option<u64>) -> bool {
        if let Change::Joined(reference, prompt) = change {
            if self.pagination.history != History::Ready
                || self.meta.conversation.as_ref() != Some(&reference)
                || self.busy()
                || self.queued()
                || self.turns.len() != run.index
            {
                return false;
            }
            let prompt = Prompt::decode(prompt);
            self.push_prompt(Some(prompt.text));
            let turn = self.turns.last_mut().unwrap();
            turn.origin = prompt.origin;
            turn.handoff_context = prompt.handoff_context;
            turn.status = Status::Running;
            turn.prompt_status = ItemStatus::Completed;
            self.summary_revision += 1;
            return true;
        }
        let Some(turn) = self.turns.last_mut().filter(|t| t.id == run && t.active()) else {
            return false;
        };
        let needs_input_before = !turn.requests.is_empty();
        let change = match turn.update(change) {
            Ok(changed) => {
                self.revision += u64::from(changed);
                if (!turn.requests.is_empty()) != needs_input_before {
                    self.summary_revision += 1;
                }
                return changed;
            }
            Err(change) => *change,
        };
        let mut summary_changed = false;
        match change {
            Change::Started(reference) if turn.status == Status::Sending => {
                if self.meta.title.is_none() {
                    self.meta.title = crate::title_from_prompt(&turn.prompt);
                }
                if !turn.observed {
                    self.local.send_failed = false;
                }
                self.updated_at = crate::now_micros();
                if let Some(old) = &self.meta.conversation
                    && old != &reference
                {
                    turn.provider_change = Some((old.provider.clone(), reference.provider.clone()));
                    self.previous_conversations.push(Segment {
                        conversation: old.clone(),
                        end: self.activity,
                    });
                    self.context = None;
                }
                self.meta.conversation = Some(reference);
                turn.accept();
                summary_changed = true;
            }
            Change::Steered(result) => {
                let Some((revision, index)) = turn.settle_steer(result) else {
                    return false;
                };
                if let Some(item) = turn.items.get(index)
                    && item.info.status == ItemStatus::Failed
                    && Some(self.local.draft_revision) == revision
                {
                    self.local.draft.clone_from(&item.text);
                }
            }
            Change::Finished(outcome) => {
                if turn.status == Status::Sending {
                    if !turn.observed {
                        self.local.send_failed = matches!(outcome, Outcome::Failed(_));
                    }
                    turn.prompt_status = if matches!(outcome, Outcome::Failed(_)) {
                        ItemStatus::Failed
                    } else {
                        ItemStatus::Interrupted
                    };
                }
                let steer_index = turn.steer_index();
                let steer_revision = turn.steer_draft_revision.take();
                if turn.steering_item.take().is_some() {
                    if steer_revision == Some(self.local.draft_revision)
                        && let Some(item) = steer_index.and_then(|index| turn.items.get(index))
                    {
                        self.local.draft.clone_from(&item.text);
                    }
                } else if (turn.status == Status::Sending || matches!(outcome, Outcome::Failed(_)))
                    && Some(self.local.draft_revision) == turn.draft_revision
                {
                    self.local.draft.clone_from(&turn.prompt);
                }
                if turn.status == Status::Running {
                    if let crate::Pagination::Provider(Some(cursor)) = &mut self.pagination.pages
                        && cursor.segment == self.previous_conversations.len()
                    {
                        cursor.segment_read += 1;
                    }
                    self.local.committed = Some(turn.uuid);
                    self.activity += 1;
                    if self.pagination.history != History::Loading {
                        self.seen_activity = self.activity;
                    }
                }
                self.updated_at = crate::now_micros();
                self.summary.result = Some((&outcome).into());
                self.summary.completed_at = self.updated_at;
                turn.finish(outcome, duration_ms);
                summary_changed = true;
            }
            _ => return false,
        }
        self.revision += 1;
        if summary_changed {
            self.summary_revision += 1;
        }
        true
    }
}
