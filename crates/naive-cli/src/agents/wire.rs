//! Messages between a workspace and a process that hosts its agents. Each
//! frame carries a 1-byte kind (0 for JSON), a big-endian u32 length, and the
//! JSON payload. Sessions travel by UUID, because each process numbers them in
//! its own way.
use std::io;

use naive_backend::{Provider, Registry};
use naive_client::{Action, AgentEvent, Capabilities, LiveTurn, OptionSpec, Uuid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// A whole conversation can travel in one message from its agent.
const LIMIT: u32 = 1 << 30;
const JSON: u8 = 0;

pub async fn send(out: &mut (impl AsyncWrite + Unpin), message: &impl Serialize) -> io::Result<()> {
    send_encoded(out, &serde_json::to_vec(message)?).await
}

pub async fn send_encoded(out: &mut (impl AsyncWrite + Unpin), json: &[u8]) -> io::Result<()> {
    let len = u32::try_from(json.len()).map_err(io::Error::other)?;
    let mut header = [0u8; 5];
    header[0] = JSON;
    header[1..5].copy_from_slice(&len.to_be_bytes());
    let mut h_off = 0usize;
    let mut p_off = 0usize;
    while h_off < header.len() || p_off < json.len() {
        let written = if h_off < header.len() {
            let slices = [
                io::IoSlice::new(&header[h_off..]),
                io::IoSlice::new(&json[p_off..]),
            ];
            out.write_vectored(&slices).await?
        } else {
            out.write(&json[p_off..]).await?
        };
        if written == 0 {
            return Err(io::Error::from(io::ErrorKind::WriteZero));
        }
        let from_header = written.min(header.len() - h_off);
        h_off += from_header;
        p_off += written - from_header;
    }
    out.flush().await
}

/// Return None at a clean end of stream. Dropping this future can lose part of a frame.
pub async fn receive<T: DeserializeOwned>(
    input: &mut (impl AsyncRead + Unpin),
) -> io::Result<Option<T>> {
    let mut kind = [0];
    if input.read(&mut kind).await? == 0 {
        return Ok(None);
    }
    if kind[0] != JSON {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let len = input.read_u32().await?;
    if len > LIMIT {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut payload = Vec::with_capacity((len as usize).min(64 * 1024));
    input.take(len.into()).read_to_end(&mut payload).await?;
    if payload.len() != len as usize {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    naive_protocol::frame::decode_body(&payload).map(Some)
}

/// Increase this after any change to the messages below or the types they
/// carry. Version 11 adds Retain for revoking deleted sessions' MCP grants.
/// Version 12 omits internal `Turn` indices and tracks draft recovery
/// explicitly on `LiveTurn`. Version 13 adds provider-level `Signal`.
pub const VERSION: u32 = 13;

/// Version 5 sends images unconditionally. Versions 3 and 4 send only handles.
/// Versions before 10 ignore the origin of a steer and deliver only its text.
/// Such a host cannot give the origin back if the workspace restarts again
/// before that turn ends. Versions before 11 do not accept Retain. Versions
/// before 12 send raw internal `Turn` indices and legacy draft markers that
/// the receiver now validates and rebuilds on decode.
pub fn compatible(version: u32) -> bool {
    (3..=VERSION).contains(&version)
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
    Signal(String, Value),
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
