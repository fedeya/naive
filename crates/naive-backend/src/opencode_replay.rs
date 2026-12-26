//! Replay API and ACP messages from OpenCode without starting the CLI or using an account.
use super::{Output, Protocol};
use crate::{Provider, process};
use naive_core::{
    Action, AgentEvent, ConversationRef, ItemStatus, Outcome, Record, Response, Status, Workspace,
};
use serde_json::{Value, json};

fn connect() -> Protocol {
    let p = Protocol::new(&Provider {
        name: "opencode".into(),
        module: "naive.backends.opencode".into(),
        path: String::new(),
        dirs: Vec::new(),
        flags: Default::default(),
    })
    .unwrap();
    assert!(p.ready() && p.command.is_none() && p.capabilities.steer);
    p
}

struct Agent {
    protocol: Protocol,
    process: u64,
}

impl Agent {
    fn new() -> Self {
        Self {
            protocol: connect(),
            process: 0,
        }
    }

    fn begin(&mut self, action: Action, steering: bool, ws: &mut Workspace) -> Value {
        let session = action.session();
        let mut output = self.protocol.command(action).unwrap().into_iter();
        let Some(Output::Event(event)) = output.next() else {
            panic!("expected connection progress")
        };
        assert!(ws.apply(event));
        assert_eq!(
            ws.get(session)
                .unwrap()
                .latest()
                .unwrap()
                .progress
                .as_deref(),
            Some("connecting")
        );
        self.handshake(output.as_slice(), steering, ws)
    }

    fn handshake(&mut self, output: &[Output], steering: bool, ws: &mut Workspace) -> Value {
        let [
            Output::Process(process::Request::Start(id, spec)),
            Output::Process(process::Request::Send(target, init)),
        ] = output
        else {
            panic!("{output:?}")
        };
        assert_eq!(spec.argv, ["opencode", "acp"]);
        assert!(spec.env.is_empty());
        assert_eq!(id, target);
        self.process = *id;
        assert_eq!(init["jsonrpc"], "2.0");
        assert_eq!(init["method"], "initialize");
        assert_eq!(init["params"]["protocolVersion"], 1);
        send(
            ws,
            self.receive(json!({"id":init["id"],"result":{
                "protocolVersion":1, "_meta":{"steering":{"supported":steering}},
                "agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}
            }}))
            .unwrap(),
        )
    }

    fn command(&mut self, action: Action) -> mlua::Result<Vec<Output>> {
        self.protocol.command(action)
    }

    fn receive(&mut self, message: Value) -> mlua::Result<Vec<Output>> {
        self.protocol
            .process(self.process, process::Event::Message(message))
    }
}

fn send(ws: &mut Workspace, output: Vec<Output>) -> Value {
    let [message] = apply(ws, output).try_into().unwrap();
    assert_eq!(message["jsonrpc"], "2.0");
    message
}

fn apply(ws: &mut Workspace, output: Vec<Output>) -> Vec<Value> {
    let mut messages = vec![];
    for item in output {
        match item {
            Output::Event(AgentEvent::Directory { path, .. }) => {
                messages.push(json!({"directory": path}));
            }
            Output::Event(AgentEvent::Signal { data, .. }) => {
                assert_eq!(data, json!({"kind":"mcp_connect","name":"docs"}))
            }
            Output::Event(event) => assert!(ws.apply(event)),
            Output::Process(process::Request::Send(_, message)) => messages.push(message),
            // Every turn ends by asking where the session is.
            Output::Process(process::Request::Start(_, spec)) => {
                assert_eq!(spec.argv[..3], ["opencode", "api", "GET"]);
            }
            Output::Process(
                process::Request::Close(_)
                | process::Request::CloseAfter(..)
                | process::Request::Kill(_),
            ) => {}
            other => panic!("{other:?}"),
        }
    }
    messages
}

fn update(p: &mut Agent, ws: &mut Workspace, update: Value) {
    let output = p
        .receive(json!({"method":"session/update","params":{"sessionId":"s","update":update}}))
        .unwrap();
    assert!(apply(ws, output).is_empty());
}

#[test]
fn discover_models_without_opening_a_session() {
    let mut p = connect();
    let output = p.describe().unwrap();
    let [
        Output::Process(process::Request::Start(id, spec)),
        Output::Process(process::Request::Close(_)),
    ] = &output[..]
    else {
        panic!("{output:?}")
    };
    assert!(spec.plain_text);
    assert_eq!(spec.argv, ["opencode", "models", "--standalone"]);
    for line in ["warning", "provider/model"] {
        p.process(*id, process::Event::Message(json!(line)))
            .unwrap();
    }
    let result = p
        .process(
            *id,
            process::Event::Exited(process::Exit {
                code: Some(0),
                ..Default::default()
            }),
        )
        .unwrap();
    let [Output::Options(specs)] = &result[..] else {
        panic!("{result:?}")
    };
    assert_eq!(specs[0].choices.len(), 2);
    assert_eq!(specs[0].choices[1].id, "provider/model");
}

#[test]
fn configure_stream_approve_and_cancel() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.open("/project".into());
    ws.set_draft(id, "hello".into());
    let mut submission = ws.submit(id).unwrap();
    submission
        .options
        .insert("model".into(), "provider/model".into());
    submission
        .options
        .insert("permissions".into(), "full".into());
    submission.options.insert("reasoning".into(), "high".into());
    let run = submission.run;
    let new = p.begin(Action::Submit(submission), true, &mut ws);
    assert_eq!(new["method"], "session/new");
    assert_eq!(new["params"], json!({"cwd":"/project","mcpServers":[]}));
    let set = send(
        &mut ws,
        p.receive(json!({"id":new["id"],"result":{"sessionId":"s"}}))
            .unwrap(),
    );
    assert_eq!(set["method"], "session/set_config_option");
    assert_eq!(
        set["params"],
        json!({"sessionId":"s","configId":"model","value":"provider/model"})
    );
    let output = p.receive(json!({"id":set["id"],"result":{"configOptions":[{"id":"model","currentValue":"provider/model"}]}})).unwrap();
    let prompt = &apply(&mut ws, output)[0];
    assert_eq!(prompt["method"], "session/prompt");
    assert!(prompt["id"].is_number());
    let session = ws.get(id).unwrap();
    assert_eq!(
        session.latest().unwrap().progress.as_deref(),
        Some("working")
    );
    assert!(session.conversation.is_none());
    assert_eq!(
        prompt["params"]["prompt"],
        json!([{"type":"text","text":"hello"}])
    );
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Checking"}}),
    );
    assert_eq!(
        ws.get(id).unwrap().latest().unwrap().progress.as_deref(),
        None
    );
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"usage_update","used":50,"size":200,"cost":{"amount":0.1,"currency":"USD"}}),
    );
    let context = ws.get(id).unwrap().context.unwrap();
    assert_eq!((context.used, context.limit), (50, 200));
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"tool_call","toolCallId":"shell","kind":"execute","title":"pwd","status":"pending"}),
    );
    let permission = json!({"id":0,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"shell","title":"pwd"},
        "options":[{"optionId":"once","kind":"allow_once","name":"Allow once"},{"optionId":"reject","kind":"reject_once","name":"Reject"}]}});
    apply(&mut ws, p.receive(permission).unwrap());
    let request = &ws.get(id).unwrap().latest().unwrap().requests[0];
    assert_eq!(request.actions[1].id, "decline");
    let items = &ws.get(id).unwrap().latest().unwrap().items;
    assert_eq!(request.data["item"], items.last().unwrap().id);
    let response = ws
        .respond(Response {
            run,
            request: request.id.clone(),
            action: "approve".into(),
            text: None,
        })
        .unwrap();
    let reply = apply(&mut ws, p.command(response).unwrap());
    assert_eq!(
        reply[0],
        json!({"jsonrpc":"2.0","id":0,"result":{"outcome":{"outcome":"selected","optionId":"once"}}})
    );
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"tool_call_update","toolCallId":"shell","status":"completed","content":[{"type":"content","content":{"type":"text","text":"/project"}}]}),
    );
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"tool_call","toolCallId":"read","title":"sample.png","status":"completed",
            "content":[{"type":"content","content":{"type":"image","mimeType":"image/png",
                "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg=="}}]}),
    );
    for change in [
        json!({"sessionUpdate":"tool_call","toolCallId":"task","title":"naive_delegate_task","status":"pending","rawInput":{}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"task","status":"in_progress","rawInput":{"task":"Review"}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"task","title":"Delegate","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":r#"{"agent":"claude","session_id":"0a-1"}"#}}]}),
    ] {
        update(&mut p, &mut ws, change);
    }
    for text in ["a", "b"] {
        update(
            &mut p,
            &mut ws,
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
        );
    }
    let cancel = send(&mut ws, p.command(Action::Interrupt(run)).unwrap());
    assert_eq!(
        cancel,
        json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}})
    );
    apply(
        &mut ws,
        p.receive(json!({"id":prompt["id"],"result":{"stopReason":"cancelled"}}))
            .unwrap(),
    );
    let turn = ws.get(id).unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Interrupted));
    assert_eq!(turn.items[0].info.status, ItemStatus::Completed);
    assert_eq!(turn.items[1].info.kind, "command");
    assert_eq!(turn.items[1].text, "/project");
    assert_eq!(turn.items[2].info.data["thumbnail"]["height"], 2);
    assert_eq!(turn.items[3].info.kind, "agent");
    assert_eq!(turn.items[3].info.title, "Agent   Review · claude");
    assert_eq!(turn.items[3].info.data["agent"]["session"], "0a-1");
    assert_eq!(turn.items[4].text, "ab");
    assert!(turn.requests.is_empty());
}

fn saved_session() -> (Workspace, naive_core::SessionId) {
    let mut ws = Workspace::default();
    let id = ws.restore(
        "/other".into(),
        Record {
            conversation: Some(ConversationRef {
                provider: "opencode".into(),
                native_id: "s".into(),
            }),
            ..Default::default()
        },
    );
    (ws, id)
}

fn page_request(output: &[Output], query: &str) -> u64 {
    let [
        Output::Process(process::Request::Start(id, spec)),
        Output::Process(process::Request::Close(closed)),
    ] = output
    else {
        panic!("{output:?}")
    };
    assert_eq!(closed, id);
    assert_eq!(spec.cwd.as_deref(), Some("/other"));
    assert_eq!(
        spec.argv,
        [
            "opencode",
            "api",
            "GET",
            &format!("/api/session/s/message?{query}"),
            "--standalone"
        ]
    );
    *id
}

fn page(p: &mut Protocol, id: u64, data: Value, next: Value) -> Vec<Output> {
    let response = json!({"data": data, "cursor":{"next":next}});
    assert!(
        p.process(id, process::Event::Message(response))
            .unwrap()
            .is_empty()
    );
    p.process(
        id,
        process::Event::Exited(process::Exit {
            code: Some(0),
            ..Default::default()
        }),
    )
    .unwrap()
}

#[test]
fn pages_end_at_prompts_even_when_a_turn_spans_requests() {
    let (mut ws, id) = saved_session();
    let mut p = connect();
    let first = p.command(ws.load_history(id).unwrap()).unwrap();
    let request = page_request(&first, "order=desc&limit=3");
    let more = page(
        &mut p,
        request,
        json!([
            {"id":"idle","type":"idle","outcome":"succeeded"},
            {"id":"answer","type":"assistant","content":[{"type":"text","text":"done"}]},
            {"id":"work","type":"assistant","content":[
                {"type":"reasoning","text":"plan"},
                {"type":"tool","name":"bash","id":"a","state":{"status":"completed","input":{"command":"pwd"},
                "metadata":{"exit":0},"content":[{"type":"text","text":"/other"}]}}
            ]}
        ]),
        json!("older+/="),
    );
    let request = page_request(&more, "cursor=older%2B%2F%3D&limit=6");
    let split = json!([
        {"id":"u2","type":"user","text":"second"},
        {"id":"fail","type":"idle","outcome":"failed","error":{"message":"limit"}},
        {"id":"u1","type":"user","text":"first"}
    ]);
    let output = page(&mut p, request, split.clone(), Value::Null);
    apply(&mut ws, output);
    let turns = &ws.get(id).unwrap().turns;
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].prompt, "second");
    let items = &turns[0].items;
    assert_eq!(items[0].info.kind, "thinking");
    assert_eq!(items[1].info.kind, "command");
    assert_eq!(items[1].info.data["command"], "pwd");
    assert_eq!(items[1].text, "/other");
    assert_eq!(items[2].text, "done");
    let older = p.command(ws.load_older(id).unwrap()).unwrap();
    let request = page_request(&older, "cursor=older%2B%2F%3D&limit=30");
    apply(&mut ws, page(&mut p, request, split, Value::Null));
    let turns = &ws.get(id).unwrap().turns;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].prompt, "first");
    assert_eq!(
        turns[0].status,
        Status::Finished(Outcome::Failed("limit".into()))
    );
    assert_eq!(turns[1].prompt, "second");
    assert!(ws.load_older(id).is_none());
}

#[test]
fn a_failed_older_page_never_prepends_a_full_replay() {
    let (mut ws, id) = saved_session();
    let mut p = connect();
    let first = p.command(ws.load_history(id).unwrap()).unwrap();
    let request = page_request(&first, "order=desc&limit=3");
    apply(
        &mut ws,
        page(
            &mut p,
            request,
            json!([{"id":"u","type":"user","text":"latest"}]),
            json!("older"),
        ),
    );
    let older = p.command(ws.load_older(id).unwrap()).unwrap();
    let request = page_request(&older, "cursor=older&limit=30");
    let result = p
        .process(request, process::Event::Exited(process::Exit::default()))
        .unwrap();
    apply(&mut ws, result);
    assert_eq!(ws.get(id).unwrap().turns.len(), 1);
    assert!(ws.load_older(id).is_some());
}

#[test]
fn load_in_original_directory_and_resume_without_replaying_twice() {
    let mut p = Agent::new();
    let (mut ws, id) = saved_session();
    let output = p.command(ws.load_history(id).unwrap()).unwrap();
    let request = page_request(&output, "order=desc&limit=3");
    let fallback = p
        .protocol
        .process(
            request,
            process::Event::Exited(process::Exit {
                code: Some(1),
                ..Default::default()
            }),
        )
        .unwrap();
    let load = p.handshake(&fallback, true, &mut ws);
    assert_eq!(load["method"], "session/load");
    assert_eq!(
        load["params"],
        json!({"cwd":"/other","sessionId":"s","mcpServers":[]})
    );
    for (event, message, text) in [
        ("user_message_chunk", "q", "one"),
        ("agent_message_chunk", "a", "yes"),
        ("agent_message_chunk", "a", "!"),
        ("user_message_chunk", "q2", "two"),
    ] {
        update(
            &mut p,
            &mut ws,
            json!({"sessionUpdate":event,"messageId":message,"content":{"type":"text","text":text}}),
        );
    }
    apply(
        &mut ws,
        p.receive(json!({"id":load["id"],"result":{}})).unwrap(),
    );
    let turns = &ws.get(id).unwrap().turns;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].items[0].text, "yes!");
    assert_eq!(turns[1].status, Status::Finished(Outcome::Interrupted));
    ws.set_draft(id, "three".into());
    let submission = ws.submit(id).unwrap();
    let resume = p.begin(Action::Submit(submission), true, &mut ws);
    assert_eq!(resume["method"], "session/resume");
    assert_eq!(resume["params"]["sessionId"], "s");
    assert_eq!(
        ws.get(id).unwrap().latest().unwrap().progress.as_deref(),
        Some("resuming")
    );
    let output = p.receive(json!({"id":resume["id"],"result":{}})).unwrap();
    let prompt = &apply(&mut ws, output)[0];
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(prompt["params"]["sessionId"], "s");
    let session = ws.get(id).unwrap();
    assert_eq!(
        session.latest().unwrap().progress.as_deref(),
        Some("working")
    );
    assert_eq!(session.draft_for_save(), "three");
    apply(
        &mut ws,
        p.receive(json!({"id":prompt["id"],"error":{"code":-32000,"message":"Sign in"}}))
            .unwrap(),
    );
    assert_eq!(ws.get(id).unwrap().draft, "three");
}

#[test]
fn resume_follows_a_session_that_opencode_moved_to_another_project() {
    for moves_again in [false, true] {
        let mut p = Agent::new();
        let (mut ws, id) = saved_session();
        let output = p.command(ws.load_history(id).unwrap()).unwrap();
        let request = page_request(&output, "order=desc&limit=3");
        let loaded = page(&mut p.protocol, request, json!([]), Value::Null);
        apply(&mut ws, loaded);
        ws.set_draft(id, "continue".into());
        let submission = ws.submit(id).unwrap();
        let resume = p.begin(Action::Submit(submission), true, &mut ws);
        assert_eq!(resume["params"]["cwd"], "/other");

        // Recorded from OpenCode 2.6.7 after `POST /api/session/s/move`.
        let rejection = |request: &Value, directory: &str| {
            let cwd = &request["params"]["cwd"];
            json!({"id":request["id"],"error":{"code":-32602,
                "message":format!("Invalid params: session s does not belong to cwd: {}", cwd.as_str().unwrap()),
                "data":{"sessionId":"s","cwd":cwd,"directory":directory}}})
        };
        let retry = send(&mut ws, p.receive(rejection(&resume, "/moved")).unwrap());
        assert_eq!(retry["method"], "session/resume");
        assert_eq!(
            retry["params"],
            json!({"cwd":"/moved","sessionId":"s","mcpServers":[]})
        );

        if moves_again {
            let output = p.receive(rejection(&retry, "/again")).unwrap();
            assert!(apply(&mut ws, output).is_empty());
            let session = ws.get(id).unwrap();
            assert!(matches!(
                session.latest().unwrap().status,
                Status::Finished(Outcome::Failed(_))
            ));
            assert_eq!(session.draft, "continue");
        } else {
            let output = p.receive(json!({"id":retry["id"],"result":{}})).unwrap();
            let sent = apply(&mut ws, output);
            assert_eq!(sent[0], json!({"directory":"/moved"}));
            assert_eq!(sent[1]["method"], "session/prompt");
            assert_eq!(sent[1]["params"]["sessionId"], "s");
        }
    }
}

#[test]
fn a_finished_turn_reports_where_opencode_works_now() {
    for (location, expected) in [
        (
            json!({"data":{"location":{"directory":"/project-wt"}}}),
            Some("/project-wt"),
        ),
        (json!({"data":{"location":{"directory":"/project"}}}), None),
        (json!({"error":"unknown request"}), None),
    ] {
        let mut p = Agent::new();
        let mut ws = Workspace::default();
        let id = ws.open("/project".into());
        ws.set_draft(id, "work".into());
        let submission = ws.submit(id).unwrap();
        let run = submission.run;
        let new = p.begin(Action::Submit(submission), true, &mut ws);
        let prompt = send(
            &mut ws,
            p.receive(json!({"id":new["id"],"result":{"sessionId":"s"}}))
                .unwrap(),
        );
        let end = p
            .receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
            .unwrap();
        let (process, spec) = end
            .iter()
            .find_map(|output| match output {
                Output::Process(process::Request::Start(id, spec)) => Some((*id, spec)),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            spec.argv,
            ["opencode", "api", "GET", "/api/session/s", "--standalone"]
        );
        p.protocol
            .process(process, process::Event::Message(location))
            .unwrap();
        let output = p
            .protocol
            .process(process, process::Event::Exited(Default::default()))
            .unwrap();
        let expected: Vec<_> = expected
            .map(|path| AgentEvent::Directory {
                run,
                path: path.into(),
            })
            .into_iter()
            .collect();
        let events: Vec<_> = output
            .into_iter()
            .map(|output| match output {
                Output::Event(event) => event,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(events, expected);
    }
}

#[test]
fn interrupt_before_session_creation_never_sends_the_prompt() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.open("/app".into());
    ws.set_draft(id, "draft".into());
    let submission = ws.submit(id).unwrap();
    let run = submission.run;
    let new = p.begin(Action::Submit(submission), true, &mut ws);
    let interrupted = p.command(Action::Interrupt(run)).unwrap();
    assert!(matches!(
        &interrupted[0],
        Output::Process(process::Request::Kill(_))
    ));
    assert!(apply(&mut ws, interrupted).is_empty());
    let output = p
        .receive(json!({"id":new["id"],"result":{"sessionId":"s"}}))
        .unwrap();
    assert!(apply(&mut ws, output).is_empty());
    let session = ws.get(id).unwrap();
    assert!(session.conversation.is_none());
    assert_eq!(session.draft, "draft");
}

#[test]
fn never_ignore_a_restrictive_permission_default() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.open("/project".into());
    ws.set_draft(id, "draft".into());
    ws.set_option(id, "permissions".into(), "read-only".into());
    let output = p.command(Action::Submit(ws.submit(id).unwrap())).unwrap();
    assert!(apply(&mut ws, output).is_empty());
    let session = ws.get(id).unwrap();
    assert!(matches!(
        session.latest().unwrap().status,
        Status::Finished(Outcome::Failed(_))
    ));
    assert_eq!(session.draft, "draft");
}

fn steering(supported: bool) -> (Agent, Workspace, naive_core::SessionId, Value, Vec<Output>) {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.create("/app".into());
    ws.set_draft(id, "first".into());
    let new = p.begin(Action::Submit(ws.submit(id).unwrap()), supported, &mut ws);
    let prompt = send(
        &mut ws,
        p.receive(json!({"id":new["id"],"result":{"sessionId":"s"}}))
            .unwrap(),
    );
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"before"}}),
    );
    ws.set_draft(id, "follow-up".into());
    let output = p.command(ws.steer(id, None, None).unwrap()).unwrap();
    (p, ws, id, prompt, output)
}

#[test]
fn steer_joins_the_running_prompt_without_a_second_submission() {
    let (mut p, mut ws, id, prompt, output) = steering(true);
    let steer = send(&mut ws, output);
    assert_eq!(steer["method"], "_session/steering");
    assert_eq!(
        steer["params"],
        json!({"sessionId":"s","prompt":[{"type":"text","text":"follow-up"}]})
    );
    assert_eq!(ws.get(id).unwrap().draft_for_save(), "follow-up");
    let ack = p
        .receive(json!({"id":steer["id"],"result":{"outcome":"injected"}}))
        .unwrap();
    assert!(apply(&mut ws, ack).is_empty());
    assert!(ws.get(id).unwrap().draft_for_save().is_empty());
    update(
        &mut p,
        &mut ws,
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"after"}}),
    );
    let end = p
        .receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
        .unwrap();
    assert!(apply(&mut ws, end).is_empty());
    let turn = ws.get(id).unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(
        turn.items
            .iter()
            .map(|i| i.text.as_str())
            .collect::<Vec<_>>(),
        ["before", "follow-up", "after"]
    );
}

#[test]
fn follow_up_waits_for_the_turn_to_end_and_for_explicit_redirection() {
    for supported in [true, false] {
        let (mut p, mut ws, id, prompt, output) = steering(supported);
        let ended = p
            .receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
            .unwrap();
        let next = if supported {
            assert!(ended.is_empty());
            let steer = send(&mut ws, output);
            send(&mut ws, p.receive(json!({"id":steer["id"],"result":{"outcome":"promptRequired","reason":"noRunningTurn"}})).unwrap())
        } else {
            assert!(output.is_empty());
            send(&mut ws, ended)
        };
        assert_eq!(next["method"], "session/prompt");
        assert_eq!(
            ws.get(id).unwrap().latest().unwrap().progress.as_deref(),
            Some("working")
        );
        assert_eq!(next["params"]["prompt"][0]["text"], "follow-up");
        assert_eq!(ws.get(id).unwrap().draft_for_save(), "follow-up");
        let end = p
            .receive(json!({"id":next["id"],"result":{"stopReason":"end_turn"}}))
            .unwrap();
        assert!(apply(&mut ws, end).is_empty());
        let session = ws.get(id).unwrap();
        assert!(session.draft.is_empty());
        assert_eq!(
            session.latest().unwrap().items[1].info.status,
            ItemStatus::Completed
        );
    }
}

#[test]
fn rejected_steering_restores_the_draft_without_retrying() {
    let (mut p, mut ws, id, prompt, output) = steering(true);
    let steer = send(&mut ws, output);
    let rejected = p
        .receive(json!({"id":steer["id"],"error":{"code":-32602,"message":"Rejected"}}))
        .unwrap();
    assert!(apply(&mut ws, rejected).is_empty());
    let session = ws.get(id).unwrap();
    assert_eq!(session.draft, "follow-up");
    assert_eq!(
        session.active_turn().unwrap().notice.as_deref(),
        Some("Rejected")
    );
    let end = p
        .receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
        .unwrap();
    assert!(apply(&mut ws, end).is_empty());
}

#[test]
fn same_directory_uses_separate_mcp_bridges_and_assistant_only_instructions() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let mut processes = vec![];
    for name in ["a", "b"] {
        let id = ws.create("/app".into());
        ws.set_draft(id, "work".into());
        let mut submission = ws.submit(id).unwrap();
        let token = format!("private-{name}");
        submission.integration = Some(Box::new(json!({
            "server":{"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":token}},
            "servers":{
                "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer key"}},
                "db":{"command":"db-mcp","env":{"USER":"app","DATABASE_URL":"postgres://app"}},
                "browser":{"command":"npx","args":["-y","browser-mcp"]},
            },
            "instructions":format!("instructions-{name}")
        })));
        let new = p.begin(Action::Submit(submission), true, &mut ws);
        assert!(!processes.contains(&p.process));
        processes.push(p.process);
        assert_eq!(
            new["params"]["mcpServers"],
            json!([
                {"name":"naive","command":"/bin/naive","args":["mcp"],
                    "env":[{"name":"NAIVE_MCP_TOKEN","value":token}]},
                {"name":"browser","command":"npx","args":["-y","browser-mcp"],"env":[]},
                {"name":"db","command":"db-mcp","args":[],"env":[
                    {"name":"DATABASE_URL","value":"postgres://app"},{"name":"USER","value":"app"}]},
                {"type":"http","name":"docs","url":"https://example.com/mcp",
                    "headers":[{"name":"Authorization","value":"Bearer key"}]},
            ])
        );
        let prompt = send(
            &mut ws,
            p.receive(json!({"id":new["id"],"result":{"sessionId":name}}))
                .unwrap(),
        );
        assert_eq!(
            prompt["params"],
            json!({"sessionId":name,"prompt":[
                {"type":"text","text":"work"},
                {"type":"text","text":format!("instructions-{name}"),"annotations":{"audience":["assistant"]}}
            ]})
        );
    }
}

#[test]
fn opencode_diagnostics_hide_the_private_values_of_the_servers() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.create("/app".into());
    ws.set_draft(id, "work".into());
    let mut submission = ws.submit(id).unwrap();
    submission.integration = Some(Box::new(json!({
        "server":{"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":"naive-token"}},
        "servers":{
            "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer header-key"}},
            "db":{"command":"db-mcp","env":{"DATABASE_URL":"postgres://app:pw@db"}},
        },
    })));
    let new = p.begin(Action::Submit(submission), true, &mut ws);
    let output = p
        .receive(
            json!({"id":new["id"],"error":{"message":"Internal error","data":{"message":
            "docs refused Bearer header-key, header-key, naive-token and postgres://app:pw@db"}}}),
        )
        .unwrap();
    apply(&mut ws, output);
    assert_eq!(
        ws.get(id).unwrap().latest().unwrap().status,
        Status::Finished(Outcome::Failed(
            "docs refused [private], [private], [private] and [private]".into()
        ))
    );
}

#[test]
fn restored_opencode_errors_hide_the_private_values_of_an_earlier_turn() {
    let (mut ws, id) = saved_session();
    let mut p = connect();
    // Any turn of this worker teaches it the values.
    let other = ws.create("/app".into());
    ws.set_draft(other, "work".into());
    let mut submission = ws.submit(other).unwrap();
    submission.integration = Some(Box::new(json!({"servers":{
        "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer header-key"}},
    }})));
    p.command(Action::Submit(submission)).unwrap();
    let load = ws.load_history(id).unwrap();
    let request = page_request(&p.command(load).unwrap(), "order=desc&limit=3");
    let output = page(
        &mut p,
        request,
        json!([
            {"id":"fail","type":"idle","outcome":"failed","error":{"message":"refused header-key"}},
            {"id":"answer","type":"assistant","content":[
                {"type":"text","text":"I read header-key"},
                {"type":"tool","name":"bash","id":"a","state":{"status":"completed","input":{"command":"cat key"},
                "metadata":{"exit":0},"content":[{"type":"text","text":"header-key"}]}}
            ]},
            {"id":"u1","type":"user","text":"first"}
        ]),
        Value::Null,
    );
    apply(&mut ws, output);
    let turn = &ws.get(id).unwrap().turns[0];
    assert_eq!(
        turn.status,
        Status::Finished(Outcome::Failed("refused [private]".into()))
    );
    // What the agent wrote and what its tools returned is the transcript.
    assert_eq!(turn.items[0].text, "I read header-key");
    assert_eq!(turn.items[1].text, "header-key");
}

#[test]
fn native_title_is_bound_to_the_first_prompt_even_if_it_arrives_after_the_turn() {
    for late in [false, true] {
        let mut p = Agent::new();
        let mut ws = Workspace::default();
        let id = ws.open("/project".into());
        ws.set_draft(id, "Revisá las vistas\nDetalles".into());
        let mut submission = ws.submit(id).unwrap();
        submission.title_seed = Some("Revisá las vistas".into());
        let new = p.begin(Action::Submit(submission), true, &mut ws);
        let prompt = send(
            &mut ws,
            p.receive(json!({"id":new["id"],"result":{"sessionId":"s"}}))
                .unwrap(),
        );
        let title = json!({"sessionUpdate":"session_info_update","title":"  Arreglar vistas  "});
        if !late {
            update(&mut p, &mut ws, title.clone());
            assert!(ws.get(id).unwrap().title.is_none());
        }
        update(
            &mut p,
            &mut ws,
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"OK"}}),
        );
        let end = p
            .receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
            .unwrap();
        assert_eq!(
            end.iter()
                .any(|o| matches!(o, Output::Process(process::Request::CloseAfter(..)))),
            late
        );
        apply(&mut ws, end);
        assert!(ws.get(id).unwrap().active_turn().is_none());
        if late {
            assert_eq!(
                ws.get(id).unwrap().title.as_deref(),
                Some("Revisá las vistas")
            );
            update(
                &mut p,
                &mut ws,
                json!({"sessionUpdate":"session_info_update","title":"bad\ntitle"}),
            );
            assert_eq!(
                ws.get(id).unwrap().title.as_deref(),
                Some("Revisá las vistas")
            );
            update(&mut p, &mut ws, title);
        }
        assert_eq!(
            ws.get(id).unwrap().title.as_deref(),
            Some("Arreglar vistas")
        );
        update(
            &mut p,
            &mut ws,
            json!({"sessionUpdate":"session_info_update","title":"Another title"}),
        );
        assert_eq!(
            ws.get(id).unwrap().title.as_deref(),
            Some("Arreglar vistas")
        );
    }
}

#[test]
fn opencode_resumes_with_current_servers_on_every_revision() {
    let mut p = Agent::new();
    let mut ws = Workspace::default();
    let id = ws.create("/app".into());
    let mut previous = None;
    for revision in ["first", "second"] {
        ws.set_draft(id, "test".into());
        let mut submission = ws.submit(id).unwrap();
        submission.integration = Some(Box::new(
            json!({"servers":{"docs":{"url":"https://example.com","revision":revision}}}),
        ));
        let req = p.begin(Action::Submit(submission), true, &mut ws);
        assert_eq!(
            req["method"],
            if previous.is_some() {
                "session/resume"
            } else {
                "session/new"
            }
        );
        assert_ne!(previous, Some(p.process));
        previous = Some(p.process);
        assert_eq!(
            req["params"]["mcpServers"],
            json!([{"type":"http","name":"docs","url":"https://example.com","headers":[]}])
        );
        let prompt = send(
            &mut ws,
            p.receive(json!({"id":req["id"],"result":{"sessionId":"s"}}))
                .unwrap(),
        );
        apply(
            &mut ws,
            p.receive(json!({"id":prompt["id"],"result":{"stopReason":"end_turn"}}))
                .unwrap(),
        );
    }
}
