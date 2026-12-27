//! Messages between a workspace and a process that hosts its agents. Both use
//! the frames of `protocol`. Sessions travel by UUID, because each process
//! numbers them in its own way.
use naive_backend::{Provider, Registry};
use naive_client::{Action, AgentEvent, Capabilities, LiveTurn, OptionSpec, Uuid};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Increase this after any change to the messages below or the types they
/// carry. Version 8 interleaves events between live image blocks.
pub const VERSION: u32 = 8;

pub const BLOCK: usize = 64 << 10;
pub const CONTROL_LIMIT: u32 = 16 << 10;
pub const BURST: usize = 4;

/// Versions 6 and 7 check the cache and send contiguous images.
/// Version 7 adds optional turn durations.
/// Version 5 sends images unconditionally. Versions 3 and 4 send only handles.
pub fn compatible(version: u32) -> bool {
    version == VERSION || (VERSION == 8 && matches!(version, 3..=7))
}

/// Capture this at startup, before an update can replace the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Executable(u64, u64, i64, i64);

impl Executable {
    pub fn current() -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let file = std::env::current_exe().ok()?.metadata().ok()?;
        Some(Self(
            file.dev(),
            file.ino(),
            file.mtime(),
            file.mtime_nsec(),
        ))
    }
}

/// A parked process waits for the workspace to decide whether to retire it.
/// Even an idle process must deliver Ready before it exits.
#[derive(Debug, Serialize, Deserialize)]
pub struct Handoff {
    pub executable: Option<Executable>,
    pub providers: Vec<Provider>,
    pub next: usize,
}

impl Handoff {
    pub fn accepts(&self, registry: &Registry) -> bool {
        self.executable.is_some()
            && self.executable == Executable::current()
            && registry.names().len() == self.providers.len()
            && self
                .providers
                .iter()
                .all(|p| registry.get(&p.name) == Some(p))
    }
}

/// From the workspace.
#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Stop,
    /// Only a workspace can consume live events and queued calls.
    Attach,
    StopIfIdle,
    /// Wait briefly for the next workspace even when idle.
    Park,
    /// Finish outstanding turns, then exit.
    Retire,
    /// What the first workspace registered in init.lua. It never changes.
    Open(Vec<Provider>),
    Connect(String),
    Action {
        session: Uuid,
        provider: String,
        action: Box<Action>,
    },
    ToolResult(u64, Result<Value, String>),
    /// Subset of the last CheckImages that needs no transfer.
    CachedImages(Vec<String>),
    /// The workspace has recorded the end of this turn.
    Forget(Uuid, usize),
}

/// From the agents.
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Welcome(u32),
    Busy,
    Handoff(Handoff),
    /// Everything that happened so far in a turn nobody has settled.
    Turn(Uuid, Box<LiveTurn>),
    /// One batch per live event. Replay never waits for a cache check.
    CheckImages(Vec<String>),
    /// Followed by exactly the PNG and source bytes declared in the header.
    Image(Box<naive_backend::ImageHeader>),
    /// PNG and source each use BLOCK-sized slices with a final short slice.
    /// Each slice starts with its big-endian u32 length. A zero instead
    /// introduces one framed event for another session, up to BURST per slice.
    LiveImage(Uuid, Box<naive_backend::ImageHeader>),
    /// The state is complete. Events follow.
    Ready,
    Capabilities(String, Capabilities),
    Options(String, Vec<OptionSpec>),
    Agent(Uuid, AgentEvent),
    Disconnected(String, String),
    ToolCall {
        id: u64,
        session: Uuid,
        name: String,
        args: Value,
    },
}

impl Reply {
    pub fn live_session(&self) -> Option<Uuid> {
        match self {
            Self::Agent(session, _) | Self::ToolCall { session, .. } => Some(*session),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{
        Change, ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus, Outcome,
        RequestAction, Response,
    };
    use naive_core::Workspace;
    use serde_json::json;

    /// A turn can cross from any build to a later one. If this test fails, so
    /// would that turn. Increase `VERSION` and then update what is expected.
    #[test]
    fn messages_only_change_together_with_the_version() {
        let mut ws = Workspace::default();
        let id = ws.create("/work".into());
        let uuid = Uuid::nil();
        ws.set_draft(id, "Go".into());
        let submission = ws.submit(id).unwrap();
        let run = submission.run;
        let conversation = || ConversationRef {
            provider: "p".into(),
            native_id: "n".into(),
        };
        let item = || ItemSnapshot {
            id: "i".into(),
            info: ItemInfo::message(ItemStatus::Completed),
            text: Some("t".into()),
        };
        let mut live = LiveTurn::submitted("p".into(), &submission);
        live.apply(Change::Started(conversation()));
        live.apply(Change::Item(item()));
        live.apply(Change::Requested(naive_client::Request {
            data: Value::Null,
            id: "r".into(),
            kind: "k".into(),
            title: "t".into(),
            description: "d".into(),
            actions: vec![RequestAction {
                id: "a".into(),
                label: "l".into(),
                detail: None,
            }],
            responding: false,
        }));
        let action = |action| Request::Action {
            session: uuid,
            provider: "p".into(),
            action: Box::new(action),
        };
        let event = |event| Reply::Agent(uuid, event);
        let sent = json!([
            action(Action::Submit(submission)),
            action(Action::Respond(Response {
                run,
                request: "r".into(),
                action: "a".into(),
                text: None
            })),
            action(Action::Interrupt(run)),
            Request::CachedImages(vec!["k".into()]),
            Request::Forget(uuid, 0),
            Request::Stop,
            Request::Attach,
            Request::StopIfIdle,
            Request::Park,
            Request::Retire,
        ]);
        let image = || {
            json!({
                "key": "k", "original": [2, 1], "size": [2, 1], "rgba": "samples",
                "dimensions": [2, 1], "png": 40, "source": 0,
            })
        };
        let received = json!([
            Reply::Welcome(VERSION),
            Reply::CheckImages(vec!["k".into()]),
            Reply::Image(serde_json::from_value(image()).unwrap()),
            Reply::LiveImage(uuid, serde_json::from_value(image()).unwrap()),
            Reply::Handoff(Handoff {
                executable: Some(Executable(1, 2, 3, 4)),
                providers: vec![],
                next: 5
            }),
            Reply::Turn(uuid, Box::new(live)),
            event(AgentEvent::turn(
                run,
                Change::Finished(Outcome::Failed("f".into()))
            )),
            event(AgentEvent::Turn {
                run,
                change: Change::Finished(Outcome::Completed),
                duration_ms: Some(0),
            }),
            event(AgentEvent::History {
                session: id,
                conversation: conversation(),
                older: None,
                result: Ok(vec![HistoricalTurn {
                    duration_ms: None,
                    prompt: "q".into(),
                    items: vec![item()],
                    outcome: Outcome::Completed,
                }]),
            }),
        ]);
        let message =
            json!({ "kind": "message", "status": "Completed", "title": "", "data": null });
        let zero = "00000000-0000-0000-0000-000000000000";
        let at = json!({ "session": 0, "index": 0 });
        let thread = json!({ "provider": "p", "native_id": "n" });
        let act = |action: Value| json!({ "Action": { "session": zero, "provider": "p", "action": action } });
        assert_eq!(VERSION, 8);
        assert_eq!((BLOCK, CONTROL_LIMIT, BURST), (64 << 10, 16 << 10, 4));
        assert_eq!(
            sent,
            json!([
                act(json!({ "Submit": {
                    "activity":0,"conversation": null, "run": at, "directory": "/work", "text": "Go",
                    "origin":null,"from_draft":true,"options": {}, "title_seed": null, "integration": null,
                } })),
                act(json!({ "Respond": { "run": at, "request": "r", "action": "a", "text": null } })),
                act(json!({ "Interrupt": at })),
                { "CachedImages": ["k"] },
                { "Forget": [zero, 0] },
                "Stop", "Attach", "StopIfIdle", "Park", "Retire",
            ])
        );
        assert_eq!(
            received,
            json!([
                { "Welcome": 8 },
                { "CheckImages": ["k"] },
                { "Image": image() },
                { "LiveImage": [zero, image()] },
                { "Handoff": { "executable": [1,2,3,4], "providers": [], "next": 5 } },
                { "Turn": [zero, {
                    "activity":0,"provider": "p", "conversation": thread, "outcome": null,
                    "turn": {
                        "id": at, "prompt": "Go", "prompt_status": "Completed", "status": "Running",
                        "items": [{ "id": "i", "info": message, "text": "t", "revision": 1 }],
                        "item_index": { "i": 0 },
                        "requests": [{
                            "data": null, "id": "r", "kind": "k", "title": "t", "description": "d",
                            "actions": [{ "id": "a", "label": "l", "detail": null }], "responding": false,
                        }],
                        "origin":null,"provider_change":null,"activity":null,"notice": null, "progress": null, "draft_revision": 0, "steering": null,
                    },
                }] },
                { "Agent": [zero, { "Turn": { "run": at, "change": { "Finished": { "Failed": "f" } } } }] },
                { "Agent": [zero, { "Turn": { "run": at, "change": { "Finished": "Completed" }, "duration_ms": 0 } }] },
                { "Agent": [zero, { "History": {
                    "session": 0, "conversation": thread, "older": null,
                    "result": { "Ok": [{
                        "prompt": "q", "outcome": "Completed",
                        "items": [{ "id": "i", "info": message, "text": "t" }],
                    }] },
                } }] },
            ])
        );
    }
}
