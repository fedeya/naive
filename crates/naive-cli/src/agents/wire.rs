//! Messages between a workspace and a process that hosts its agents. Both use
//! the frames of `protocol`. Sessions travel by UUID, because each process
//! numbers them in its own way.
use naive_backend::Provider;
use naive_client::{Action, AgentEvent, Capabilities, LiveTurn, OptionSpec, Uuid};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Increase this after any change to the messages below or the types they
/// carry. An update cannot continue the turns of another version.
pub const VERSION: u32 = 3;

/// From the workspace.
#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    // Other versions must still understand this one.
    Stop,
    /// Only a workspace can consume live events and queued calls.
    Attach,
    StopIfIdle,
    /// What the first workspace registered in init.lua. It never changes.
    Open(Vec<Provider>),
    Connect(String),
    Action {
        session: Uuid,
        provider: String,
        action: Box<Action>,
    },
    ToolResult(u64, Result<Value, String>),
    /// The workspace has recorded the end of this turn.
    Forget(Uuid, usize),
}

/// From the agents.
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    // Always first. Other versions must still understand this one.
    Welcome(u32),
    Busy,
    /// Everything that happened so far in a turn nobody has settled.
    Turn(Uuid, Box<LiveTurn>),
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
            Request::Forget(uuid, 0),
            Request::Stop,
            Request::Attach,
            Request::StopIfIdle,
        ]);
        let received = json!([
            Reply::Welcome(VERSION),
            Reply::Turn(uuid, Box::new(live)),
            event(AgentEvent::Turn {
                run,
                change: Change::Finished(Outcome::Failed("f".into())),
            }),
            event(AgentEvent::History {
                session: id,
                conversation: conversation(),
                older: None,
                result: Ok(vec![HistoricalTurn {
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
        assert_eq!(VERSION, 3);
        assert_eq!(
            sent,
            json!([
                act(json!({ "Submit": {
                    "activity":0,"conversation": null, "run": at, "directory": "/work", "text": "Go",
                    "origin":null,"from_draft":true,"options": {}, "title_seed": null, "integration": null,
                } })),
                act(json!({ "Respond": { "run": at, "request": "r", "action": "a", "text": null } })),
                act(json!({ "Interrupt": at })),
                { "Forget": [zero, 0] },
                "Stop", "Attach", "StopIfIdle",
            ])
        );
        assert_eq!(
            received,
            json!([
                { "Welcome": 3 },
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
