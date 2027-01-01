//! Messages between a workspace and its agent host, addressed by session UUID.
use std::io;

use naive_backend::{Provider, Registry};
use naive_client::{Action, AgentEvent, Capabilities, LiveTurn, OptionSpec, Uuid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

/// A whole conversation can travel in one message from its agent.
const LIMIT: u32 = 1 << 30;

pub fn encode(message: &impl Serialize) -> io::Result<Vec<u8>> {
    naive_protocol::frame::encode_with_limit(message, LIMIT)
}

pub async fn send(out: &mut (impl AsyncWrite + Unpin), message: &impl Serialize) -> io::Result<()> {
    out.write_all(&encode(message)?).await?;
    out.flush().await
}

pub async fn receive<T: DeserializeOwned>(
    input: &mut (impl AsyncRead + Unpin),
) -> io::Result<Option<T>> {
    crate::transport::receive(input, LIMIT).await
}

/// Increase this when the frames or the types they carry change.
pub const VERSION: u32 = 13;

pub fn compatible(version: u32) -> bool {
    version == VERSION
}

/// Capture this at startup, before an update can replace the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Executable(u64, u64, i64, i64);

impl Executable {
    pub async fn current() -> Option<Self> {
        tokio::task::spawn_blocking(Self::metadata)
            .await
            .ok()
            .flatten()
    }

    fn metadata() -> Option<Self> {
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
    pub fn accepts(&self, registry: &Registry, executable: Option<Executable>) -> bool {
        self.executable.is_some()
            && self.executable == executable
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
    /// Revoke MCP grants for any session not in this live set.
    Retain(Vec<Uuid>),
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
    Image(Box<naive_media::ImageHeader>),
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

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{
        Change, ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus, Outcome,
        RequestAction, Response,
    };
    use naive_core::Workspace;
    use serde_json::json;

    #[tokio::test]
    async fn agent_frames_interoperate_with_the_workspace_codec() {
        use naive_protocol::frame;
        let mut bytes = Vec::new();
        send(&mut bytes, &Reply::Welcome(VERSION)).await.unwrap();
        let mut input = bytes.as_slice();
        assert!(matches!(
            frame::decode(&mut input).unwrap(),
            Some(Reply::Welcome(VERSION))
        ));
        assert!(input.is_empty());
        let bytes = frame::encode(&Request::Attach).unwrap();
        let mut input = bytes.as_slice();
        assert!(matches!(
            receive(&mut input).await.unwrap(),
            Some(Request::Attach)
        ));
        assert!(receive::<Request>(&mut input).await.unwrap().is_none());
        for len in [1, 3, bytes.len() - 1] {
            let error = receive::<Request>(&mut &bytes[..len]).await.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        }
        let oversized = (LIMIT + 1).to_be_bytes();
        let error = receive::<Request>(&mut oversized.as_slice())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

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
        let turn_uuid = submission.turn_uuid;
        let sent = json!([
            action(Action::Submit(submission)),
            action(Action::Respond(Response {
                run,
                request: "r".into(),
                action: "a".into(),
                text: None
            })),
            action(Action::Interrupt(run)),
            action(Action::Steer {
                run,
                text: "s".into(),
                origin: Some(naive_client::Origin(json!({ "kind": "k" }))),
            }),
            Request::CachedImages(vec!["k".into()]),
            Request::Forget(uuid, 0),
            Request::Retain(vec![uuid]),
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
                joined_uuid: None,
                native_turn_id: None,
                duration_ms: Some(0),
            }),
            event(AgentEvent::History {
                session: id,
                conversation: conversation(),
                older: None,
                result: Ok(vec![HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
                    prompt: "q".into(),
                    items: vec![item()],
                    outcome: Outcome::Completed,
                }]),
            }),
        ]);
        let started_at = received[4]["Turn"][1]["turn"]["started_at"].clone();
        assert!(started_at.is_i64());
        let message =
            json!({ "kind": "message", "status": "Completed", "title": "", "data": null });
        let zero = "00000000-0000-0000-0000-000000000000";
        let at = json!({ "session": 0, "index": 0 });
        let thread = json!({ "provider": "p", "native_id": "n" });
        let act = |action: Value| json!({ "Action": { "session": zero, "provider": "p", "action": action } });
        assert_eq!(VERSION, 13);
        assert_eq!(
            sent,
            json!([
                act(json!({ "Submit": {
                    "turn_uuid":turn_uuid,"activity":0,"conversation": null, "run": at, "directory": "/work", "text": "Go",
                    "origin":null,"from_draft":true,"options": {}, "title_seed": null, "integration": null,
                } })),
                act(json!({ "Respond": { "run": at, "request": "r", "action": "a", "text": null } })),
                act(json!({ "Interrupt": at })),
                act(json!({ "Steer": { "run": at, "text": "s", "origin": { "kind": "k" } } })),
                { "CachedImages": ["k"] },
                { "Forget": [zero, 0] },
                { "Retain": [zero] },
                "Stop", "Attach", "StopIfIdle", "Park", "Retire",
            ])
        );
        assert_eq!(
            received,
            json!([
                { "Welcome": 13 },
                { "CheckImages": ["k"] },
                { "Image": image() },
                { "Handoff": { "executable": [1,2,3,4], "providers": [], "next": 5 } },
                { "Turn": [zero, {
                    "activity":0,"provider": "p", "conversation": thread, "outcome": null,
                    "from_draft": true,
                    "turn": {
                        "uuid":turn_uuid,"id": at, "prompt": "Go", "prompt_status": "Completed", "status": "Running",
                        "started_at": started_at,
                        "items": [{ "id": "i", "info": message, "text": "t", "revision": 1 }],
                        "requests": [{
                            "data": null, "id": "r", "kind": "k", "title": "t", "description": "d",
                            "actions": [{ "id": "a", "label": "l", "detail": null }], "responding": false,
                        }],
                        "origin":null,"provider_change":null,"activity":null,"notice": null, "progress": null,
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
