//! Turns that outlive the client that started them. The process that runs the
//! agents records each one, so that another client can continue it.
use serde::{Deserialize, Serialize};

use crate::{
    Action, AgentEvent, Change, ConversationRef, HistoricalTurn, Origin, Outcome, RunId, Session,
    SessionId, Status, Submission, Turn, Uuid, Workspace,
};

/// Local slots for the sessions of another process. An ID never changes hands.
#[derive(Default)]
pub struct Slots(Vec<Uuid>);

impl Slots {
    pub fn id(&mut self, uuid: Uuid) -> SessionId {
        SessionId(self.0.iter().position(|u| *u == uuid).unwrap_or_else(|| {
            self.0.push(uuid);
            self.0.len() - 1
        }))
    }

    pub fn uuid(&self, id: SessionId) -> Uuid {
        self.0[id.0]
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(try_from = "WireLiveTurn")]
pub struct LiveTurn {
    activity: Option<usize>,
    pub provider: String,
    /// Known once the provider accepts the prompt.
    conversation: Option<ConversationRef>,
    turn: Turn,
    /// The end of the turn, until a client has seen it.
    pub outcome: Option<Outcome>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    from_draft: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    steer_from_draft: bool,
}

#[derive(Deserialize)]
struct WireLiveTurn {
    activity: Option<usize>,
    provider: String,
    conversation: Option<ConversationRef>,
    turn: crate::turn::WireTurn,
    outcome: Option<Outcome>,
    #[serde(default)]
    from_draft: bool,
    #[serde(default)]
    steer_from_draft: bool,
}

impl TryFrom<WireLiveTurn> for LiveTurn {
    type Error = &'static str;

    fn try_from(wire: WireLiveTurn) -> Result<Self, Self::Error> {
        let (turn, legacy_from_draft, legacy_steer_from_draft) =
            wire.turn.into_turn_with_legacy()?;
        Ok(Self {
            activity: wire.activity,
            provider: wire.provider,
            conversation: wire.conversation,
            turn,
            outcome: wire.outcome,
            from_draft: wire.from_draft || legacy_from_draft,
            steer_from_draft: wire.steer_from_draft || legacy_steer_from_draft,
        })
    }
}

/// A subscriber never owns the sender's draft recovery markers. Strip them
/// both on construction and on decode, including for pending steering. Its
/// clock can also differ, so the owner reports the elapsed time instead.
#[derive(Debug, Serialize, Deserialize)]
#[serde(from = "LiveTurn")]
pub struct SharedLiveTurn(LiveTurn);

impl From<LiveTurn> for SharedLiveTurn {
    fn from(mut live: LiveTurn) -> Self {
        live.from_draft = false;
        live.steer_from_draft = false;
        live.turn.draft_revision = None;
        live.turn.steer_draft_revision = None;
        live.turn.handoff_context = None;
        live.turn.started_at = None;
        Self(live)
    }
}

impl SharedLiveTurn {
    pub fn live(&self) -> &LiveTurn {
        &self.0
    }

    /// Observe a turn without consuming a matching local draft.
    pub fn adopt(mut self, workspace: &mut Workspace, id: SessionId) -> Option<RunId> {
        let session = workspace.sessions.get_mut(id.0)?;
        if let Some(local) = session.turns.last_mut()
            && local.status == Status::Sending
            && !local.observed
            && local.prompt == self.0.turn.prompt
            && self.0.outcome.is_none()
        {
            local.uuid = self.0.turn.uuid;
            session.revision += 1;
            return Some(local.id);
        }
        let outcome = self.0.outcome.take();
        let run = session.adopt(self.0, false)?;
        if let Some(outcome) = outcome {
            session.apply(run, Change::Finished(outcome), None);
        }
        workspace.touch_summary(id);
        Some(run)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SharedHistoryTurn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(flatten)]
    pub history: HistoricalTurn,
}

impl SharedHistoryTurn {
    pub fn into_turn(self, id: SessionId) -> Turn {
        let mut turn = if let Some(origin) = self.origin {
            Turn::stored(RunId::session(id), self.history, Some(origin))
        } else {
            Turn::historical(RunId::session(id), self.history)
        };
        if let Some(uuid) = self.uuid {
            turn.uuid = uuid;
        }
        turn
    }
}

impl Session {
    pub fn shared_turn(&self, default: &str) -> Option<SharedLiveTurn> {
        let turn = self.active_turn()?;
        Some(
            LiveTurn {
                activity: Some(self.activity),
                provider: self.provider_or(default).into(),
                conversation: (turn.status == Status::Running)
                    .then(|| self.meta.conversation.clone())
                    .flatten(),
                turn: turn.clone(),
                outcome: None,
                from_draft: false,
                steer_from_draft: false,
            }
            .into(),
        )
    }
    pub fn completed(&self) -> impl DoubleEndedIterator<Item = SharedHistoryTurn> + '_ {
        self.turns.iter().filter_map(|turn| {
            let Status::Finished(outcome) = &turn.status else {
                return None;
            };
            Some(SharedHistoryTurn {
                uuid: Some(turn.uuid),
                origin: turn.origin.clone(),
                history: HistoricalTurn {
                    provider_change: turn.provider_change.clone(),
                    native_turn_id: turn.native_turn_id.clone(),
                    duration_ms: turn.duration_ms,
                    prompt: turn.prompt.clone(),
                    outcome: outcome.clone(),
                    items: turn
                        .items
                        .iter()
                        .map(|i| crate::ItemSnapshot {
                            id: i.id.clone(),
                            info: i.info.clone(),
                            text: Some(i.text.clone()),
                        })
                        .collect(),
                },
            })
        })
    }
}
impl LiveTurn {
    pub fn submitted(provider: String, submission: &Submission) -> Self {
        let mut turn = Turn::framed(submission.run, submission.text.clone());
        turn.uuid = submission.turn_uuid;
        if submission.origin.is_some() {
            turn.origin.clone_from(&submission.origin);
        }
        turn.draft_revision = submission.from_draft.then_some(0);
        turn.status = Status::Sending;
        turn.progress = Some("sending".into());
        Self {
            activity: Some(submission.activity),
            provider,
            conversation: None,
            turn,
            outcome: None,
            from_draft: submission.from_draft,
            steer_from_draft: false,
        }
    }

    /// A turn that was already running when a client asked to follow it.
    pub fn joined(run: RunId, conversation: ConversationRef, prompt: String) -> Self {
        let mut turn = Turn::framed(run, prompt);
        turn.accept();
        Self {
            activity: None,
            provider: conversation.provider.clone(),
            conversation: Some(conversation),
            turn,
            outcome: None,
            from_draft: false,
            steer_from_draft: false,
        }
    }

    /// Plugin data that can refer to resources outside the turn snapshot.
    pub fn data(&self) -> impl Iterator<Item = &serde_json::Value> {
        self.turn
            .items
            .iter()
            .map(|item| item.info.data.as_value())
            .chain(self.turn.requests.iter().map(|request| &request.data))
    }

    pub fn uuid(&self) -> Uuid {
        self.turn.uuid
    }

    pub fn identify(&mut self, joined_uuid: Option<Uuid>, native_turn_id: Option<String>) {
        self.turn.identify(joined_uuid, native_turn_id);
    }

    pub fn run(&self) -> RunId {
        self.turn.id
    }

    pub fn elapsed_ms(&self) -> Option<u64> {
        self.turn.elapsed_ms()
    }

    /// Record what a client asked of this turn.
    pub fn request(&mut self, action: &Action) {
        match action {
            Action::Steer { text, origin, .. } => {
                let from_draft = origin.is_none();
                let revision = from_draft.then_some(0);
                self.steer_from_draft = from_draft;
                self.turn.steer(text.clone(), origin.as_ref(), revision);
            }
            Action::Respond(response) => {
                for request in &mut self.turn.requests {
                    request.responding |= request.id == response.request;
                }
            }
            _ => {}
        }
    }

    pub fn apply(&mut self, change: Change) {
        self.apply_timed(change, None);
    }

    pub fn apply_timed(&mut self, change: Change, duration_ms: Option<u64>) {
        let Err(change) = self.turn.update(change) else {
            return;
        };
        match *change {
            Change::Started(reference) => {
                self.conversation = Some(reference);
                self.turn.accept();
            }
            Change::Steered(result) => {
                self.steer_from_draft = false;
                self.turn.settle_steer(result);
            }
            Change::Finished(outcome) => {
                self.steer_from_draft = false;
                self.turn.stop_timer(duration_ms);
                self.outcome = Some(outcome);
            }
            _ => {}
        }
    }
}

impl Action {
    /// Address the same session in another process.
    pub fn readdress(&mut self, to: RunId) {
        match self {
            Self::LoadHistory { session, .. } => *session = to.session,
            Self::Submit(s) => s.run = to,
            Self::Steer { run, .. } | Self::Interrupt(run) => *run = to,
            Self::Respond(response) => response.run = to,
        }
    }

    /// The turn this action belongs to, except when it only reads history.
    pub fn run(&self) -> Option<RunId> {
        match self {
            Self::LoadHistory { .. } => None,
            Self::Submit(s) => Some(s.run),
            Self::Steer { run, .. } | Self::Interrupt(run) => Some(*run),
            Self::Respond(response) => Some(response.run),
        }
    }
}

impl AgentEvent {
    pub fn turn(run: RunId, change: Change) -> Self {
        Self::Turn {
            run,
            joined_uuid: matches!(&change, Change::Joined(..)).then(Uuid::now_v7),
            change,
            native_turn_id: None,
            duration_ms: None,
        }
    }

    pub fn session(&self) -> SessionId {
        match self {
            Self::Title { session, .. } | Self::History { session, .. } => *session,
            Self::Background { run, .. }
            | Self::Signal { run, .. }
            | Self::Context { run, .. }
            | Self::Options { run, .. }
            | Self::Directory { run, .. }
            | Self::Turn { run, .. } => run.session,
        }
    }

    pub fn readdress(&mut self, to: RunId) {
        match self {
            Self::Title { session, .. } | Self::History { session, .. } => *session = to.session,
            Self::Background { run, .. }
            | Self::Signal { run, .. }
            | Self::Context { run, .. }
            | Self::Options { run, .. }
            | Self::Directory { run, .. }
            | Self::Turn { run, .. } => *run = to,
        }
    }
}

impl RunId {
    /// Address a session as a whole.
    pub fn session(session: SessionId) -> Self {
        Self { session, index: 0 }
    }
}

impl Session {
    /// The provider's history can already contain part of the running turn.
    pub fn drop_live(&self, cursor: &crate::HistoryCursor, page: &mut Vec<HistoricalTurn>) {
        if let Some(live) = self.active_turn()
            && cursor.segment == self.previous_conversations.len()
            && cursor.segment_read == 0
            && page.last().is_some_and(|last| {
                live.status == Status::Running
                    && live.matches_history(last)
                    && ((last.outcome == Outcome::Interrupted
                        && self.summary.result != Some(crate::LastResult::Interrupted))
                        || (matches!(last.outcome, Outcome::Completed | Outcome::Interrupted)
                            && last
                                .items
                                .iter()
                                .any(|item| live.item_index.contains_key(&item.id))))
            })
        {
            page.pop();
        }
    }

    fn adopt(&mut self, live: LiveTurn, recover_draft: bool) -> Option<RunId> {
        if self.local.committed == Some(live.turn.uuid)
            || (recover_draft && !self.turns.is_empty())
            || self.active_turn().is_some()
            || self.queued()
            || self.deleted
            || matches!(live.turn.status, Status::Finished(_))
            || live.activity.is_some_and(|before| self.activity > before)
        {
            return None;
        }
        let run = RunId {
            session: self.id,
            index: self.turns.len(),
        };
        let LiveTurn {
            conversation,
            mut turn,
            from_draft,
            steer_from_draft,
            ..
        } = live;
        self.local.joined = None;
        turn.id = run;
        turn.observed = !recover_draft;
        if let Some(before) = live.activity {
            self.activity = before;
        }
        if recover_draft {
            let steer = turn.steering_text();
            if (from_draft && self.draft == turn.prompt)
                || (steer_from_draft && steer == Some(self.draft.as_str()))
            {
                self.local.draft.clear();
            }
        }
        turn.draft_revision = (recover_draft && from_draft && turn.status == Status::Sending)
            .then_some(self.local.draft_revision);
        turn.steer_draft_revision =
            (recover_draft && steer_from_draft && turn.steering_item.is_some())
                .then_some(self.local.draft_revision);
        self.background = (Some(run), 0);
        self.options_run = Some(run);
        self.dirty_options.clear();
        let progress = turn.progress.take();
        turn.status = Status::Sending;
        turn.rebuild_item_index();
        self.stamp_turn(&mut turn);
        self.turns.push(turn);
        self.revision += 1;
        if let Some(reference) = conversation {
            let known = self.meta.conversation.as_ref() == Some(&reference);
            let updated_at = self.updated_at;
            let (started, started_at) = self
                .turns
                .get(run.index)
                .map_or((None, None), |t| (t.started, t.started_at));
            self.apply(run, Change::Started(reference), None);
            if let Some(turn) = self.turns.get_mut(run.index) {
                turn.started = started;
                turn.started_at = started_at;
            }
            if known {
                self.updated_at = updated_at;
            }
        }
        if let Some(turn) = self.turns.get_mut(run.index) {
            turn.progress = progress;
        }
        Some(run)
    }
}

pub struct PendingSteer {
    item: crate::Item,
    revision: Option<u64>,
}

impl Workspace {
    pub fn take_steer(&mut self, run: RunId) -> Option<PendingSteer> {
        let s = self.sessions.get_mut(run.session.0)?;
        let turn = s.turns.last_mut().filter(|t| t.id == run)?;
        let index = turn.steer_index()?;
        let revision = turn.steer_draft_revision.take();
        let id = turn.steering_item.take()?;
        let item = turn.items.remove(index);
        turn.item_index.remove(&id);
        for position in turn.item_index.values_mut() {
            if *position > index {
                *position -= 1;
            }
        }
        turn.structure_revision += 1;
        if turn.progress.as_deref() == Some("sending") {
            turn.progress = None;
        }
        s.revision += 1;
        Some(PendingSteer { item, revision })
    }

    pub fn resolve_steer(&mut self, run: RunId, pending: PendingSteer, accepted: bool) {
        let Some(s) = self.sessions.get_mut(run.session.0) else {
            return;
        };
        if accepted {
            if s.steerable()
                && let Some(turn) = s.turns.last_mut().filter(|t| t.id == run)
            {
                turn.push_steer(pending.item, pending.revision);
                s.revision += 1;
            }
        } else if pending.revision.is_some() && !s.deleted {
            s.local.draft = s.prepend_prompt(&pending.item.text);
            s.local.draft_revision += 1;
        }
    }

    pub fn discard_active_turn(&mut self, id: SessionId) {
        let Some(s) = self.sessions.get_mut(id.0) else {
            return;
        };
        if s.active_turn().is_some() {
            s.turns.pop();
            s.history_revision += 1;
            s.revision += 1;
            self.touch_summary(id);
        }
    }

    pub fn withdraw_submission(&mut self, run: RunId) {
        let Some(s) = self.sessions.get_mut(run.session.0) else {
            return;
        };
        if let Some(turn) = s.latest()
            && turn.id == run
            && !turn.observed
            && matches!(turn.status, Status::Sending | Status::Queued)
        {
            s.local.draft = s.prepend_prompt(&turn.prompt);
            s.local.draft_revision += 1;
            s.turns.pop();
            s.history_revision += 1;
            s.revision += 1;
            self.touch_summary(run.session);
        }
    }

    /// Keep the context that the agent receives with a prompt apart from it.
    pub fn record_handoff(&mut self, submission: &Submission) {
        if let Some(turn) = self
            .sessions
            .get_mut(submission.run.session.0)
            .and_then(|s| s.turns.last_mut())
            .filter(|t| t.id == submission.run)
        {
            turn.handoff_context =
                crate::turn::Prompt::decode(submission.text.clone()).handoff_context;
        }
    }

    /// Continue a turn that another process kept running.
    pub fn adopt(&mut self, id: SessionId, live: LiveTurn) -> Option<RunId> {
        let run = self.sessions.get_mut(id.0)?.adopt(live, true)?;
        self.touch_summary(id);
        Some(run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        History, ItemInfo, ItemSnapshot, ItemStatus, Record, Request, RequestAction, Response,
    };

    #[test]
    fn acknowledged_submission_takes_the_daemons_uuid_and_keeps_draft_recovery() {
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        ws.set_draft(id, "prompt".into());
        let mut submit = ws.submit(id).unwrap();
        submit.turn_uuid = Uuid::now_v7();
        let shared = SharedLiveTurn::from(LiveTurn::submitted("p".into(), &submit));
        assert_eq!(shared.adopt(&mut ws, id), Some(submit.run));
        assert_eq!(ws.get(id).unwrap().turns[0].uuid, submit.turn_uuid);
        ws.apply(AgentEvent::turn(
            submit.run,
            Change::Finished(Outcome::Failed("offline".into())),
        ));
        assert_eq!(ws.get(id).unwrap().draft, "prompt");
    }

    #[test]
    fn rejected_plugin_prompt_precedes_the_private_draft() {
        let mut ws = Workspace::default();
        let id = ws.open("/work".into());
        ws.set_draft(id, "private".into()).unwrap();
        let run = ws.follow_up(id, "plugin".into(), None).unwrap().run;
        ws.withdraw_submission(run);
        assert_eq!(ws.get(id).unwrap().draft, "plugin\n\nprivate");
    }

    fn reference() -> ConversationRef {
        ConversationRef {
            provider: "local".into(),
            native_id: "thread".into(),
        }
    }

    fn past(prompt: &str, outcome: Outcome) -> HistoricalTurn {
        HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: prompt.into(),
            items: vec![],
            outcome,
        }
    }

    fn history(ws: &mut Workspace, session: SessionId, turns: Vec<HistoricalTurn>) {
        assert!(ws.load_history(session).is_some());
        assert!(ws.apply(AgentEvent::History {
            session,
            conversation: reference(),
            older: None,
            result: Ok(turns),
        }));
    }

    /// A session with one accepted turn that streamed text and needs an answer.
    fn running() -> (Workspace, LiveTurn) {
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        ws.set_draft(id, "Fix it".into());
        let submission = ws.submit(id).unwrap();
        let mut live = LiveTurn::submitted("local".into(), &submission);
        for change in [
            Change::Started(reference()),
            Change::Delta {
                item: "a".into(),
                text: "Look".into(),
            },
            Change::Delta {
                item: "a".into(),
                text: "ing".into(),
            },
            Change::Requested(Request {
                data: serde_json::Value::Null,
                id: "run".into(),
                kind: "approval".into(),
                title: "Approval".into(),
                description: "cargo test".into(),
                actions: vec![RequestAction {
                    id: "approve".into(),
                    label: "Approve".into(),
                    detail: None,
                }],
                responding: false,
            }),
        ] {
            live.apply(change);
        }
        let live = serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
        (ws, live)
    }

    fn restored(draft: &str, conversation: Option<ConversationRef>) -> (Workspace, SessionId) {
        let mut ws = Workspace::default();
        ws.create("/other".into());
        let record = Record {
            draft: draft.into(),
            meta: crate::SessionMeta {
                conversation,
                ..Default::default()
            },
            ..Record::new()
        };
        let id = ws.restore("/work".into(), record);
        (ws, id)
    }

    #[test]
    fn a_finished_snapshot_keeps_the_elapsed_time_at_completion() {
        let (_, mut live) = running();
        live.turn.started = Some(std::time::Instant::now() - std::time::Duration::from_secs(154));
        live.apply(Change::Finished(Outcome::Completed));
        let elapsed = live.turn.duration_ms.unwrap();
        assert!(elapsed >= 154_000);
        let shared: SharedLiveTurn =
            serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
        let (mut ws, id) = restored("", Some(reference()));
        shared.adopt(&mut ws, id).unwrap();
        assert_eq!(ws.get(id).unwrap().turns[0].duration_ms, Some(elapsed));
    }

    #[test]
    fn a_provider_duration_survives_reconnecting_before_completion() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        assert!(ws.apply(AgentEvent::Turn {
            run,
            change: Change::Finished(Outcome::Completed),
            joined_uuid: None,
            native_turn_id: None,
            duration_ms: Some(154_000),
        }));
        assert_eq!(
            ws.get(id).unwrap().latest().unwrap().duration_ms,
            Some(154_000)
        );
        let history = ws.get(id).unwrap().completed().next_back().unwrap();
        assert_eq!(history.history.duration_ms, Some(154_000));
        assert_eq!(
            history.uuid,
            Some(ws.get(id).unwrap().latest().unwrap().uuid)
        );
    }

    #[test]
    fn shared_turns_keep_the_history_wire_format_with_an_optional_uuid() {
        let original = past("saved", Outcome::Completed);
        let legacy = serde_json::to_value(&original).unwrap();
        let mut shared: SharedHistoryTurn = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(&shared).unwrap(), legacy);
        let uuid = Uuid::now_v7();
        shared.uuid = Some(uuid);
        let wire = serde_json::to_value(&shared).unwrap();
        assert_eq!(
            serde_json::from_value::<HistoricalTurn>(wire.clone())
                .unwrap()
                .prompt,
            original.prompt
        );
        let decoded: SharedHistoryTurn = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded.into_turn(SessionId(0)).uuid, uuid);
    }

    #[test]
    fn a_reconnected_turn_is_timed_from_its_acceptance() {
        for known in [true, false] {
            let (_, mut live) = running();
            let started_at = live.turn.started_at.unwrap() - 154_000;
            live.turn.started_at = known.then_some(started_at);
            assert!(live.turn.started.is_none());
            let (mut ws, id) = restored("", Some(reference()));
            let run = ws.adopt(id, live).unwrap();
            ws.apply(AgentEvent::turn(run, Change::Finished(Outcome::Completed)));
            let elapsed = ws.get(id).unwrap().turns[0].duration_ms;
            assert_eq!(elapsed.is_some(), known);
            assert!(elapsed.is_none_or(|ms| (154_000..200_000).contains(&ms)));
        }
    }

    #[test]
    fn a_clock_that_moved_back_gives_no_duration() {
        let (_, mut live) = running();
        live.turn.started_at = live.turn.started_at.map(|at| at + 3_600_000);
        live.apply(Change::Finished(Outcome::Completed));
        assert_eq!(live.elapsed_ms(), None);
    }

    #[test]
    fn every_way_to_receive_a_prompt_removes_the_same_frames() {
        let origin = crate::Origin(serde_json::json!({ "kind": "report" }));
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        let mut submission = ws.follow_up(id, "Fix it".into(), None).unwrap();
        submission.attach_context("notes");
        submission.text = origin.attach(&submission.text);
        let framed = submission.text.clone();

        let (mut joined, id) = restored("", Some(reference()));
        history(&mut joined, id, vec![]);
        let run = RunId::session(id);
        let change = Change::Joined(reference(), framed.clone());
        assert!(joined.apply(AgentEvent::turn(run, change)));

        for turn in [
            Turn::historical(run, past(&framed, Outcome::Completed)),
            LiveTurn::joined(run, reference(), framed).turn,
            LiveTurn::submitted("local".into(), &submission).turn,
            joined.get(id).unwrap().turns[0].clone(),
        ] {
            assert_eq!(turn.prompt, "Fix it");
            assert_eq!(turn.origin.as_ref(), Some(&origin));
            assert_eq!(turn.handoff_context.as_deref(), Some("notes"));
        }
    }

    #[test]
    fn a_viewer_receives_neither_the_handoff_nor_the_clock_of_the_owner() {
        let (_, mut live) = running();
        live.turn.handoff_context = Some("notes".into());
        let shared = SharedLiveTurn::from(live);
        assert_eq!(shared.live().turn.handoff_context, None);
        assert_eq!(shared.live().turn.started_at, None);
    }

    #[test]
    fn a_partial_copy_without_an_origin_is_still_the_running_turn() {
        let origin = |kind: &str| crate::Origin(serde_json::json!({ "kind": kind }));
        let framed = |kind| origin(kind).attach("Fix it");
        for (copy, turns) in [
            ("Fix it".to_owned(), 1),
            (framed("report"), 1),
            (framed("other"), 2),
            ("Another".into(), 2),
        ] {
            let (_, mut live) = running();
            live.turn.origin = Some(origin("report"));
            let (mut ws, id) = restored("", Some(reference()));
            let run = ws.adopt(id, live).unwrap();
            history(&mut ws, id, vec![past(&copy, Outcome::Interrupted)]);
            let session = ws.get(id).unwrap();
            assert_eq!(session.turns.len(), turns, "{copy}");
            assert_eq!(session.active_turn().unwrap().id, run);
            assert_eq!(
                session.active_turn().unwrap().origin,
                Some(origin("report"))
            );
        }
    }

    #[test]
    fn an_adopted_turn_keeps_streaming_and_accepts_the_pending_answer() {
        let (_, live) = running();
        let (mut ws, id) = restored("Next idea", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        history(
            &mut ws,
            id,
            vec![
                past("Before", Outcome::Completed),
                past("Fix it", Outcome::Interrupted),
            ],
        );
        let session = ws.get(id).unwrap();
        let prompts: Vec<_> = session.turns.iter().map(|t| t.prompt.as_str()).collect();
        assert_eq!(prompts, ["Before", "Fix it"]);
        assert_ne!(session.turns[0].id, run);
        assert_eq!(session.active_turn().unwrap().id, run);
        assert_eq!(session.draft, "Next idea");
        assert!(
            ws.respond(Response {
                run,
                request: "run".into(),
                action: "approve".into(),
                text: None,
            })
            .is_some()
        );
        for change in [
            Change::Resolved("run".into()),
            Change::Delta {
                item: "a".into(),
                text: " again".into(),
            },
            Change::Finished(Outcome::Completed),
        ] {
            assert!(ws.apply(AgentEvent::turn(run, change)));
        }
        let session = ws.get(id).unwrap();
        assert_eq!(session.turns[1].items[0].text, "Looking again");
        assert!(session.turns[1].duration_ms.is_some());
        assert!(session.summary.unread() && !session.outdated());
    }

    #[test]
    fn a_committed_turn_is_not_counted_again_after_a_lost_acknowledgement() {
        let (_, mut live) = running();
        live.apply(Change::Finished(Outcome::Completed));
        let mut ws = Workspace::default();
        let id = ws.restore(
            "/work".into(),
            Record {
                activity: 1,
                meta: crate::SessionMeta {
                    conversation: Some(reference()),
                    ..Default::default()
                },
                ..Record::new()
            },
        );
        assert!(ws.adopt(id, live).is_none());
        assert_eq!(ws.get(id).unwrap().activity, 1);
    }

    #[test]
    fn completed_history_with_a_shared_live_item_is_only_a_partial_snapshot() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        let mut partial = past("Fix it", Outcome::Completed);
        partial.items.push(ItemSnapshot {
            id: "a".into(),
            info: ItemInfo::message(ItemStatus::Completed),
            text: Some("Look".into()),
        });
        history(
            &mut ws,
            id,
            vec![past("Earlier", Outcome::Completed), partial],
        );
        let turns = &ws.get(id).unwrap().turns;
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].id, run);
        assert_eq!(turns[1].items[0].text, "Looking");
    }

    #[test]
    fn a_repeated_prompt_keeps_the_previous_answer() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        ws.adopt(id, live).unwrap();
        history(&mut ws, id, vec![past("Fix it", Outcome::Completed)]);
        let turns = &ws.get(id).unwrap().turns;
        assert_eq!(turns.len(), 2);
        assert!(turns[1].active());
    }

    #[test]
    fn a_missing_history_never_hides_the_running_turn() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        ws.adopt(id, live).unwrap();
        ws.load_history(id).unwrap();
        ws.apply(AgentEvent::History {
            session: id,
            conversation: reference(),
            older: None,
            result: Err("Not saved yet".into()),
        });
        let session = ws.get(id).unwrap();
        assert_eq!(session.pagination.history, History::Ready);
        assert!(session.active_turn().is_some() && session.pagination.older_failed);
    }

    #[test]
    fn retrying_the_first_page_keeps_only_one_copy_of_the_live_turn() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        ws.load_history(id).unwrap();
        assert!(ws.apply(AgentEvent::History {
            session: id,
            conversation: reference(),
            older: None,
            result: Err("Not saved yet".into()),
        }));
        ws.load_older(id).unwrap();
        assert!(ws.apply(AgentEvent::History {
            session: id,
            conversation: reference(),
            older: None,
            result: Ok(vec![
                past("Before", Outcome::Completed),
                past("Fix it", Outcome::Interrupted)
            ]),
        }));
        let s = ws.get(id).unwrap();
        assert_eq!(
            s.turns
                .iter()
                .map(|t| t.prompt.as_str())
                .collect::<Vec<_>>(),
            ["Before", "Fix it"]
        );
        assert_eq!(s.active_turn().unwrap().id, run);
        assert!(!s.pagination.older_failed);
    }

    #[test]
    fn a_turn_that_ends_during_the_first_read_is_read_again() {
        let (_, live) = running();
        let (mut ws, id) = restored("", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        ws.load_history(id).unwrap();
        ws.apply(AgentEvent::turn(run, Change::Finished(Outcome::Completed)));
        ws.apply(AgentEvent::History {
            session: id,
            conversation: reference(),
            older: None,
            result: Ok(vec![past("Fix it", Outcome::Interrupted)]),
        });
        assert!(ws.get(id).unwrap().outdated());
    }

    #[test]
    fn text_in_transit_returns_to_the_draft_only_if_the_agent_rejects_it() {
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        ws.set_draft(id, "Hello".into());
        let submission = ws.submit(id).unwrap();
        let saved = ws.get(id).unwrap().draft_for_save();
        assert_eq!(saved, "Hello");
        let live = LiveTurn::submitted("local".into(), &submission);
        let (mut ws, id) = restored(&saved, None);
        let run = ws.adopt(id, live).unwrap();
        assert_eq!(ws.get(id).unwrap().draft, "");
        ws.apply(AgentEvent::turn(
            run,
            Change::Finished(Outcome::Failed("Offline".into())),
        ));
        assert_eq!(ws.get(id).unwrap().draft, "Hello");

        let (_, mut live) = running();
        live.request(&Action::Steer {
            run: live.run(),
            text: "Faster".into(),
            origin: None,
        });
        let (mut ws, id) = restored("Faster", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        assert_eq!(ws.get(id).unwrap().draft, "");
        ws.apply(AgentEvent::turn(run, Change::Steered(Err("Busy".into()))));
        assert_eq!(ws.get(id).unwrap().draft, "Faster");
    }

    #[test]
    fn a_thread_accepted_before_the_last_save_is_linked() {
        let (_, live) = running();
        let (mut ws, id) = restored("Fix it", None);
        ws.adopt(id, live).unwrap();
        let session = ws.get(id).unwrap();
        assert_eq!(session.meta.conversation, Some(reference()));
        assert_eq!(session.meta.title.as_deref(), Some("Fix it"));
        assert_eq!(session.draft, "");
    }

    #[test]
    fn an_answered_request_is_not_offered_again_and_items_keep_their_state() {
        let (_, mut live) = running();
        live.request(&Action::Respond(Response {
            run: live.run(),
            request: "run".into(),
            action: "approve".into(),
            text: None,
        }));
        live.apply(Change::Item(ItemSnapshot {
            id: "tool".into(),
            info: ItemInfo::message(ItemStatus::Completed),
            text: Some("done".into()),
        }));
        let (mut ws, id) = restored("", Some(reference()));
        let run = ws.adopt(id, live).unwrap();
        let turn = ws.get(id).unwrap().active_turn().unwrap();
        assert!(turn.requests[0].responding);
        assert_eq!(turn.items[1].info.status, ItemStatus::Completed);
        ws.apply(AgentEvent::turn(
            run,
            Change::Delta {
                item: "a".into(),
                text: "!".into(),
            },
        ));
        assert_eq!(ws.get(id).unwrap().turns[0].items[0].text, "Looking!");
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_without_a_unicode_name_reaches_the_other_process() {
        use std::os::unix::ffi::OsStringExt;
        let mut ws = Workspace::default();
        let id = ws.create(std::ffi::OsString::from_vec(vec![b'/', 0xff]).into());
        ws.set_draft(id, "Hello".into());
        let action = Action::Submit(ws.submit(id).unwrap());
        let wire = serde_json::to_vec(&action).unwrap();
        assert_eq!(serde_json::from_slice::<Action>(&wire).unwrap(), action);
    }

    #[test]
    fn shared_history_turn_preserves_origin_without_xml_framing() {
        let origin = Origin(serde_json::json!({ "kind": "report", "id": 7 }));
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        let sub = ws
            .follow_up(id, "plain prompt".into(), Some(origin.clone()))
            .unwrap();
        ws.apply(AgentEvent::turn(sub.run, Change::Started(reference())));
        ws.apply(AgentEvent::turn(
            sub.run,
            Change::Finished(Outcome::Completed),
        ));
        let shared = ws.get(id).unwrap().completed().next().unwrap();
        assert_eq!(shared.origin, Some(origin.clone()));
        assert_eq!(shared.history.prompt, "plain prompt");
        let wire = serde_json::to_value(&shared).unwrap();
        assert_eq!(wire["prompt"], "plain prompt");
        assert_eq!(wire["origin"], origin.0);
        let decoded: SharedHistoryTurn = serde_json::from_value(wire).unwrap();
        let restored = decoded.into_turn(id);
        assert_eq!(restored.prompt, "plain prompt");
        assert_eq!(restored.origin, Some(origin));
    }

    #[test]
    fn malformed_wire_turn_indices_never_panic() {
        let (_, live) = running();
        let mut value = serde_json::to_value(&live).unwrap();
        assert!(value["turn"].get("item_index").is_none());
        assert!(value["turn"].get("draft_revision").is_none());

        let mut poisoned_index = value.clone();
        poisoned_index["turn"]["item_index"] = serde_json::json!({ "a": 999, "bogus": 42 });
        let mut decoded: LiveTurn = serde_json::from_value(poisoned_index).unwrap();
        decoded.apply(Change::Delta {
            item: "a".into(),
            text: "!".into(),
        });
        assert_eq!(decoded.turn.items[0].text, "Looking!");

        let mut bad_legacy_steer = value.clone();
        bad_legacy_steer["turn"]["steering"] = serde_json::json!([0, 999]);
        assert!(serde_json::from_value::<LiveTurn>(bad_legacy_steer).is_err());

        let mut bad_steer_item = value.clone();
        bad_steer_item["turn"]["steering_item"] = serde_json::json!("missing-steer");
        assert!(serde_json::from_value::<LiveTurn>(bad_steer_item).is_err());

        value["turn"]["steering"] = serde_json::json!([0, 0]);
        let mut legacy_valid: LiveTurn = serde_json::from_value(value).unwrap();
        assert_eq!(legacy_valid.turn.steering_item.as_deref(), Some("a"));
        legacy_valid.apply(Change::Steered(Ok(())));
        assert_eq!(
            legacy_valid.turn.items[0].info.status,
            ItemStatus::Completed
        );

        let (_, finished_base) = running();
        let mut finished_wire = serde_json::to_value(&finished_base).unwrap();
        finished_wire["turn"]["status"] = serde_json::json!({ "Finished": "Completed" });
        let malformed_finished: LiveTurn = serde_json::from_value(finished_wire).unwrap();
        let (mut ws, id) = restored("", Some(reference()));
        assert!(ws.adopt(id, malformed_finished).is_none());
    }

    #[test]
    fn legacy_live_turn_preserves_draft_recovery_for_owners_and_strips_it_for_viewers() {
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        ws.set_draft(id, "Recover me".into());
        let submission = ws.submit(id).unwrap();
        let live = LiveTurn::submitted("local".into(), &submission);

        let mut legacy_sending = serde_json::to_value(&live).unwrap();
        legacy_sending.as_object_mut().unwrap().remove("from_draft");
        legacy_sending["turn"]["draft_revision"] = serde_json::json!(0);
        legacy_sending["turn"]["item_index"] = serde_json::json!({});

        let owner_sending: LiveTurn = serde_json::from_value(legacy_sending.clone()).unwrap();
        assert!(owner_sending.from_draft);
        let (mut owner_ws, owner_id) = restored("Recover me", None);
        let run = owner_ws.adopt(owner_id, owner_sending).unwrap();
        assert_eq!(owner_ws.get(owner_id).unwrap().draft, "");
        owner_ws.apply(AgentEvent::turn(
            run,
            Change::Finished(Outcome::Failed("offline".into())),
        ));
        assert_eq!(owner_ws.get(owner_id).unwrap().draft, "Recover me");

        let viewer_sending: SharedLiveTurn = serde_json::from_value(legacy_sending).unwrap();
        assert!(!viewer_sending.live().from_draft);
        let (mut viewer_ws, viewer_id) = restored("Recover me", None);
        let run = viewer_sending.adopt(&mut viewer_ws, viewer_id).unwrap();
        assert_eq!(viewer_ws.get(viewer_id).unwrap().draft, "Recover me");
        viewer_ws.apply(AgentEvent::turn(
            run,
            Change::Finished(Outcome::Failed("offline".into())),
        ));
        assert_eq!(viewer_ws.get(viewer_id).unwrap().draft, "Recover me");

        let (_, mut running_live) = running();
        running_live.request(&Action::Steer {
            run: running_live.run(),
            text: "Steer me".into(),
            origin: None,
        });
        let steer_idx = running_live.turn.items.len() - 1;
        let mut legacy_steer = serde_json::to_value(&running_live).unwrap();
        legacy_steer.as_object_mut().unwrap().remove("from_draft");
        legacy_steer
            .as_object_mut()
            .unwrap()
            .remove("steer_from_draft");
        legacy_steer["turn"]
            .as_object_mut()
            .unwrap()
            .remove("steering_item");
        legacy_steer["turn"]["steering"] = serde_json::json!([0, steer_idx]);

        let owner_steer: LiveTurn = serde_json::from_value(legacy_steer.clone()).unwrap();
        assert!(owner_steer.steer_from_draft);
        let (mut owner_ws, owner_id) = restored("Steer me", Some(reference()));
        let run = owner_ws.adopt(owner_id, owner_steer).unwrap();
        assert_eq!(owner_ws.get(owner_id).unwrap().draft, "");
        owner_ws.apply(AgentEvent::turn(run, Change::Steered(Err("busy".into()))));
        assert_eq!(owner_ws.get(owner_id).unwrap().draft, "Steer me");

        let viewer_steer: SharedLiveTurn = serde_json::from_value(legacy_steer).unwrap();
        assert!(!viewer_steer.live().steer_from_draft);
        let (mut viewer_ws, viewer_id) = restored("Steer me", Some(reference()));
        let run = viewer_steer.adopt(&mut viewer_ws, viewer_id).unwrap();
        assert_eq!(viewer_ws.get(viewer_id).unwrap().draft, "Steer me");
        viewer_ws.apply(AgentEvent::turn(run, Change::Steered(Err("busy".into()))));
        assert_eq!(viewer_ws.get(viewer_id).unwrap().draft, "Steer me");
    }
}
