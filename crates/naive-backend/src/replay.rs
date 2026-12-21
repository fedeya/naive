//! Drive the bundled module through the same connection API as a live worker.
use super::{Output, Protocol as Connection};
use crate::Provider;
use naive_core::{
    Action, AgentEvent, Change, ConversationRef, Outcome, RunId, SessionId, Status, Workspace,
};
use serde_json::{Value, json};

struct Protocol(Connection);

impl Default for Protocol {
    fn default() -> Self {
        let mut conn = Connection::new(&Provider {
            name: "codex".into(),
            module: "naive.backends.codex".into(),
            path: String::new(),
        })
        .unwrap();
        assert!(!conn.ready());
        assert!(
            matches!(&conn.drain()[..], [Output::Send(req)] if req["method"]=="initialize" && req["id"]==0)
        );
        let init = conn.receive(json!({"id":0, "result":{}})).unwrap();
        assert!(
            matches!(&init[..], [Output::Send(msg)] if msg["method"]=="initialized" && msg["params"] == json!({}))
        );
        assert!(conn.ready());
        Self(conn)
    }
}

impl Protocol {
    fn command(&mut self, action: Action) -> Vec<Output> {
        self.0.command(action).unwrap()
    }
    fn receive(&mut self, message: Value) -> Vec<Output> {
        self.0.receive(message).unwrap()
    }
}

fn submit(ws: &mut Workspace, session: SessionId, protocol: &mut Protocol) -> (RunId, Value) {
    ws.set_draft(session, "test".into()).unwrap();
    let prompt = ws.submit(session).unwrap();
    let run = prompt.run;
    let output = protocol.command(Action::Submit(prompt));
    let [Output::Send(request)] = output.as_slice() else {
        panic!("missing RPC")
    };
    (run, request.clone())
}

#[test]
fn replay_interleaved_projects_interrupt_and_followup() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let a = ws.open("/a".into());
    let b = ws.open("/b".into());
    let (_, first) = submit(&mut ws, a, &mut p);
    let (other, second) = submit(&mut ws, b, &mut p);
    assert_eq!(first["params"]["cwd"], "/a");
    assert_eq!(second["params"]["cwd"], "/b");
    assert_eq!(first["params"]["sandbox"], "read-only");
    assert_eq!(first["params"]["approvalsReviewer"], "user");
    assert_eq!(first["params"]["ephemeral"], false);
    let mut chunks = String::new();
    let mut interrupt_sent = false;
    let mut continued = false;
    for line in include_str!("../tests/fixtures/two-projects.jsonl").lines() {
        let msg: Value = serde_json::from_str(line).unwrap();
        for out in p.receive(msg) {
            match out {
                Output::Send(req) => assert_eq!(req["method"], "turn/start"),
                Output::Event(ev) => {
                    if let AgentEvent::Turn {
                        run,
                        change: Change::Delta { text, .. },
                    } = &ev
                        && run.session == a
                        && run.index == 0
                    {
                        chunks.push_str(text);
                    }
                    assert!(ws.apply(ev));
                }
            }
        }
        if !interrupt_sent
            && ws
                .sessions()
                .iter()
                .all(|s| s.latest().unwrap().status == Status::Running)
        {
            let stop = p.command(Action::Interrupt(other));
            let [Output::Send(stop)] = &stop[..] else {
                panic!()
            };
            assert_eq!(
                stop,
                &json!({"id":5,"method":"turn/interrupt","params":{"threadId":"thread0","turnId":"turn2"}})
            );
            // The recording omits empty acknowledgment bodies.
            p.receive(json!({"id":5,"result":{}}));
            interrupt_sent = true;
        }
        if !continued && ws.get(a).unwrap().active_turn().is_none() {
            let (_, followup) = submit(&mut ws, a, &mut p);
            assert_eq!(followup["method"], "turn/start");
            assert_eq!(followup["params"]["threadId"], "thread1");
            continued = true;
        }
    }
    assert!(continued && interrupt_sent);
    let turns = &ws.get(a).unwrap().turns;
    assert_eq!(turns[0].items.len(), 1);
    assert_eq!(turns[0].items[0].text, chunks);
    assert_eq!(turns[1].items[0].text, "25");
    assert_eq!(turns[1].status, Status::Finished(Outcome::Completed));
    assert_eq!(
        ws.get(b).unwrap().latest().unwrap().status,
        Status::Finished(Outcome::Interrupted)
    );
    assert!(p.0.runs.is_empty());
}

fn starting() -> (Protocol, RunId) {
    let mut p = Protocol::default();
    let mut ws = Workspace::default();
    let id = ws.open("/a".into());
    let (run, _) = submit(&mut ws, id, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    (p, run)
}

#[test]
fn early_events_wait_for_the_matching_turn_and_final_text_replaces_deltas() {
    let (mut p, run) = starting();
    for turn in ["stale", "current"] {
        assert!(
            p.receive(json!({"method":"item/agentMessage/delta","params":{
                "threadId":"a","turnId":turn,"itemId":"i","delta":"partial"
            }}))
            .is_empty()
        );
    }
    let output = p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    assert!(
        matches!(&output[..],[Output::Event(AgentEvent::Turn{change:Change::Started(_),..}),Output::Event(AgentEvent::Turn{run:id,change:Change::Delta{..}})] if *id==run)
    );
    let out = p.receive(json!({"method":"item/completed","params":{
        "threadId":"a","turnId":"current","item":{"type":"agentMessage","id":"i","text":"final"}
    }}));
    assert!(
        matches!(&out[..],[Output::Event(AgentEvent::Turn{change:Change::Final{text,..},..})] if text=="final")
    );
}

#[test]
fn approval_needs_an_explicit_decline_with_the_original_wire_id() {
    let (mut p, run) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    for (method, id, expected) in [
        (
            "item/commandExecution/requestApproval",
            json!(7),
            json!({"decision":"decline"}),
        ),
        (
            "item/fileChange/requestApproval",
            json!("7"),
            json!({"decision":"decline"}),
        ),
        (
            "item/permissions/requestApproval",
            json!(8),
            json!({"permissions":{},"scope":"turn"}),
        ),
        (
            "mcpServer/elicitation/request",
            json!("mcp"),
            json!({"action":"decline","_meta":null,"content":null}),
        ),
    ] {
        let output = p
            .receive(json!({"id":id,"method":method,"params":{"threadId":"a","turnId":"current"}}));
        let [
            Output::Event(AgentEvent::Turn {
                change: Change::Requested(r),
                ..
            }),
        ] = &output[..]
        else {
            panic!()
        };
        assert_eq!(r.actions.len(), 1);
        assert_eq!(r.actions[0].id, "decline");
        let reply = |action: &str| {
            Action::Respond(naive_core::Response {
                run,
                request: r.id.clone(),
                action: action.into(),
            })
        };
        assert!(p.command(reply("accept")).is_empty());
        let decline = || reply("decline");
        let out = p.command(decline());
        let [
            Output::Send(response),
            Output::Event(AgentEvent::Turn {
                change: Change::Resolved(_),
                ..
            }),
        ] = &out[..]
        else {
            panic!()
        };
        assert_eq!(response, &json!({"id":id,"result":expected}));
        assert!(p.command(decline()).is_empty());
    }
    let unknown=p.receive(json!({"id":9,"method":"item/tool/requestUserInput","params":{"threadId":"a","turnId":"current"}}));
    assert!(
        matches!(&unknown[..],[Output::Send(reply),Output::Event(AgentEvent::Turn{change:Change::Notice(_),..})] if reply.get("error").is_some())
    );
}

#[test]
fn failed_start_does_not_acknowledge_or_retry() {
    let (mut p, _) = starting();
    let out = p.receive(json!({"id":2,"error":{"message":"login required"}}));
    assert!(
        matches!(&out[..],[Output::Event(AgentEvent::Turn{change:Change::Finished(Outcome::Failed(reason)),..})] if reason=="login required")
    );
    assert!(p.0.runs.is_empty());
}

fn restored() -> (Workspace, SessionId, Protocol) {
    let mut ws = Workspace::default();
    let session = ws.restore(
        "/app".into(),
        "saved draft".into(),
        Some(ConversationRef {
            provider: "codex".into(),
            native_id: "native".into(),
        }),
        None,
        0,
    );
    let mut p = Protocol::default();
    let output = p.command(ws.load_history(session).unwrap());
    assert!(
        matches!(&output[..],[Output::Send(r)] if r["method"]=="thread/turns/list" && r["params"]["threadId"]=="native" && r["params"]["sortDirection"]=="asc")
    );
    (ws, session, p)
}

#[test]
fn paged_history_is_read_before_resuming_and_sending() {
    let (mut ws, session, mut p) = restored();
    let first = p.receive(
        json!({"id":1,"result":{"data":[{"status":"completed","items":[
        {"type":"userMessage","content":[{"type":"text","text":"hello"}]},
        {"type":"agentMessage","id":"msg","text":"world"}
    ]}],"nextCursor":"cursor"}}),
    );
    assert!(
        matches!(&first[..],[Output::Send(r)] if r["params"]["cursor"]=="cursor" && r["method"]=="thread/turns/list")
    );
    assert!(ws.submit(session).is_none());
    let mut page =
        p.receive(json!({"id":2,"result":{"data":[{"status":"inProgress","items":[]}]}}));
    let Output::Event(ev) = page.pop().unwrap() else {
        panic!()
    };
    assert!(ws.apply(ev));
    let saved = ws.get(session).unwrap();
    assert_eq!(saved.turns[0].prompt, "hello");
    assert_eq!(saved.turns[0].items[0].text, "world");
    assert_eq!(
        saved.turns[1].status,
        Status::Finished(Outcome::Interrupted)
    );
    assert_eq!(saved.draft, "saved draft");
    assert!(p.0.runs.is_empty());
    let (run, resume) = submit(&mut ws, session, &mut p);
    assert_eq!(run.index, 2);
    assert_eq!(resume["method"], "thread/resume");
    assert_eq!(resume["params"]["threadId"], "native");
    assert_eq!(resume["params"]["sandbox"], "read-only");
    assert_eq!(resume["params"]["approvalsReviewer"], "user");
    assert_eq!(resume["params"]["cwd"], "/app");
    assert_eq!(resume["params"]["excludeTurns"], true);
    let turn = p.receive(json!({"id":3,"result":{"thread":{"id":"native"}}}));
    assert!(
        matches!(&turn[..],[Output::Send(r)] if r["method"]=="turn/start" && r["params"]["threadId"]=="native")
    );
}

#[test]
fn missing_or_mismatched_thread_never_starts_a_replacement_or_sends_the_prompt() {
    let (mut ws, session, mut p) = restored();
    let mut out = p.receive(json!({"id":1,"error":{"message":"missing"}}));
    let Output::Event(ev) = out.pop().unwrap() else {
        panic!()
    };
    assert!(ws.apply(ev));
    assert_eq!(ws.get(session).unwrap().draft, "saved draft");
    assert!(ws.submit(session).is_none());
    p.command(ws.load_history(session).unwrap());
    let mut out = p.receive(json!({"id":2,"result":{"data":[]}}));
    let Output::Event(ev) = out.pop().unwrap() else {
        panic!()
    };
    ws.apply(ev);
    for reply in [
        json!({"id":3,"error":{"message":"missing"}}),
        json!({"id":4,"result":{"thread":{"id":"other"}}}),
    ] {
        let action = Action::Submit(ws.submit(session).unwrap());
        assert!(
            matches!(&p.command(action)[..],[Output::Send(req)] if req["method"]=="thread/resume")
        );
        let out = p.receive(reply);
        assert_eq!(out.len(), 1);
        let Output::Event(ev) = out.into_iter().next().unwrap() else {
            panic!()
        };
        assert!(ws.apply(ev));
        let s = ws.get(session).unwrap();
        assert_eq!(s.draft, "saved draft");
        assert_eq!(s.conversation.as_ref().unwrap().native_id, "native");
        assert!(p.0.runs.is_empty());
    }
}

#[test]
fn interrupt_before_acknowledgment_targets_only_the_original_turn() {
    let mut ws = Workspace::default();
    let id = ws.open("/a".into());
    let mut p = Protocol::default();
    let (run, _) = submit(&mut ws, id, &mut p);
    assert!(p.command(Action::Interrupt(run)).is_empty());
    let output = p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    assert!(matches!(
        &output[..],
        [Output::Event(AgentEvent::Turn {
            change: Change::Finished(Outcome::Interrupted),
            ..
        })]
    ));
    let (mut p, run) = starting();
    assert!(p.command(Action::Interrupt(run)).is_empty());
    let output = p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    assert!(
        matches!(&output[..], [Output::Event(AgentEvent::Turn {change: Change::Started(_), ..}), Output::Send(request)] if request["method"]=="turn/interrupt" && request["params"]["turnId"]=="current")
    );
}

fn local_adapter(source: &str) -> (Protocol, RunId, Vec<Output>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("example.lua"), source).unwrap();
    let mut protocol = Protocol(
        Connection::new(&Provider {
            name: "example".into(),
            module: "example".into(),
            path: dir.path().join("?.lua").to_str().unwrap().into(),
        })
        .unwrap(),
    );
    let mut ws = Workspace::default();
    let session = ws.open("/a".into());
    ws.set_draft(session, "test".into()).unwrap();
    let submission = ws.submit(session).unwrap();
    let run = submission.run;
    let output = protocol.command(Action::Submit(submission));
    (protocol, run, output)
}

#[test]
fn malformed_actions_do_not_reserve_ids_and_resolved_ids_cannot_be_reused() {
    let (mut protocol, run, output) = local_adapter(
        r#"
        return {
          capabilities = { respond = true },
          connect = function() return {
            submit = function(run)
              run:started("thread")
              local a = { id = "a", label = "Choose A" }
              local function offer(actions)
                run:request { id = "one", kind = "choice", title = "Choose", actions = actions }
              end
              assert(not pcall(offer, {}))
              assert(not pcall(offer, {a, a}))
              assert(not pcall(offer, {a, [3] = { id = "b", label = "B" }}))
              assert(not pcall(offer, {{ id = "b", label = " " }}))
              assert(not pcall(offer, {{ id = 2, label = "B" }}))
              offer({a})
              run:resolved("one")
              offer({a})
            end,
            respond = function() error("stale reply") end,
          } end,
        }
    "#,
    );
    assert!(matches!(
        &output[..],
        [
            _,
            Output::Event(AgentEvent::Turn {
                change: Change::Requested(_),
                ..
            }),
            Output::Event(AgentEvent::Turn {
                change: Change::Resolved(_),
                ..
            })
        ]
    ));
    assert!(
        protocol
            .command(Action::Respond(naive_core::Response {
                run,
                request: "one".into(),
                action: "a".into(),
            }))
            .is_empty()
    );
}

#[test]
fn older_decline_handlers_receive_only_the_original_request_id() {
    let (mut protocol, run, output) = local_adapter(
        r#"
        return {
          capabilities = { decline = true },
          connect = function() return {
            submit = function(run)
              run:started("thread")
              run:requested("old", "Review changes")
            end,
            decline = function(run, id)
              assert(id == "old")
              run:resolved(id)
            end,
          } end,
        }
    "#,
    );
    let [
        _,
        Output::Event(AgentEvent::Turn {
            change: Change::Requested(request),
            ..
        }),
    ] = &output[..]
    else {
        panic!()
    };
    assert_eq!(request.actions.len(), 1);
    assert_eq!(request.actions[0].id, "decline");
    let events = protocol.command(Action::Respond(naive_core::Response {
        run,
        request: request.id.clone(),
        action: "decline".into(),
    }));
    assert!(
        matches!(&events[..], [Output::Event(AgentEvent::Turn { change: Change::Resolved(id), .. })] if id == "old")
    );
}

#[test]
fn commands_keep_their_order_and_identity_across_streaming_and_history() {
    use naive_core::ItemStatus;

    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let session = ws.open("/app".into());
    submit(&mut ws, session, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    let read = json!({"type":"commandExecution","id":"read","status":"inProgress",
        "command":"cat sample.txt","cwd":"/app","commandActions":[{"type":"read","name":"sample.txt","path":"/app/sample.txt"}],
        "aggregatedOutput":null,"exitCode":null,"durationMs":null});
    let shell = json!({"type":"commandExecution","id":"shell","command":"cargo test",
        "commandActions":[],"status":"inProgress"});
    let event = |method: &str, item: &Value| {
        json!({"method":method,"params":{
        "threadId":"a","turnId":"current","item":item}})
    };
    let delta = |id: &str, text: &str| {
        json!({"method":"item/commandExecution/outputDelta",
        "params":{"threadId":"a","turnId":"current","itemId":id,"delta":text}})
    };
    let apply = |ws: &mut Workspace, output: Vec<Output>| {
        for out in output {
            let Output::Event(e) = out else {
                panic!("unexpected RPC")
            };
            assert!(ws.apply(e));
        }
    };
    assert!(p.receive(event("item/started", &read)).is_empty());
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    apply(&mut ws, p.receive(event("item/started", &shell)));
    apply(&mut ws, p.receive(delta("shell", "tests")));
    apply(&mut ws, p.receive(delta("read", "partial")));
    apply(&mut ws, p.receive(delta("shell", " failed")));
    let running = &ws.get(session).unwrap().latest().unwrap().items;
    assert_eq!(running[0].info.status, ItemStatus::Running);
    assert_eq!(running[0].text, "partial");
    assert_eq!(running[1].text, "tests failed");

    let mut finished = read;
    finished["status"] = json!("completed");
    finished["aggregatedOutput"] = json!("hello");
    finished["durationMs"] = json!(17);
    finished["exitCode"] = json!(0);
    let mut failed = shell;
    failed["status"] = json!("failed");
    failed["exitCode"] = json!(101);
    failed["aggregatedOutput"] = Value::Null;
    let search = json!({"type":"commandExecution","id":"search","command":"rg foo","status":"completed",
        "commandActions":[{"type":"search","query":"foo","path":null}],"aggregatedOutput":"foo.rs"});
    let reply = json!({"type":"agentMessage","id":"reply","text":"done"});
    apply(&mut ws, p.receive(event("item/started", &reply)));
    for item in [&failed, &finished, &search, &reply] {
        apply(&mut ws, p.receive(event("item/completed", item)));
    }
    apply(&mut ws, p.receive(delta("read", "late")));
    apply(
        &mut ws,
        p.receive(json!({"method":"turn/completed","params":{
        "threadId":"a","turn":{"id":"current","status":"completed","items":[reply]}}})),
    );
    let live = &ws.get(session).unwrap().latest().unwrap().items;
    assert_eq!(live.len(), 4);
    assert_eq!(live[0].info.title, "Read    sample.txt");
    assert_eq!(live[0].info.data["cwd"], "/app");
    assert_eq!(live[0].info.data["duration_ms"], 17);
    assert_eq!(live[0].info.data["actions"][0]["path"], "/app/sample.txt");
    assert_eq!(live[0].text, "hello");
    assert_eq!(live[1].info.status, ItemStatus::Failed);
    assert_eq!(live[1].info.data["exit_code"], 101);
    assert_eq!(live[1].text, "tests failed");
    assert_eq!(live[3].info.title, "Search  foo");
    assert_eq!(live[3].text, "foo.rs");
    assert_eq!(live[2].text, "done");

    failed["aggregatedOutput"] = json!("tests failed");
    let (mut other, id, mut p) = restored();
    apply(
        &mut other,
        p.receive(json!({"id":1,"result":{"data":[{"status":"completed",
        "items":[finished, failed, reply, search]}]}})),
    );
    let saved = &other.get(id).unwrap().turns[0].items;
    assert_eq!(saved.len(), live.len());
    for (a, b) in saved.iter().zip(live) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.info, b.info);
        assert_eq!(a.text, b.text);
    }
}

#[test]
fn empty_output_clears_partials_and_unresolved_tools_stop_at_turn_end() {
    use naive_core::ItemStatus;
    let (_, _, output) = local_adapter(
        r#"
        return { connect = function() return { submit = function(run)
          run:started("test")
          run:item({id="a", kind="build", title="Build", status="running"})
          run:delta("a", "partial")
          run:item({id="a", kind="build", title="Build", status="declined", text=""})
          run:item({id="b", kind="task", title="Task", status="running"})
          run:finish("interrupted")
        end } end }
    "#,
    );
    let mut ws = Workspace::default();
    let id = ws.open("/a".into());
    ws.set_draft(id, "test".into());
    ws.submit(id).unwrap();
    for out in output {
        let Output::Event(event) = out else { panic!() };
        assert!(ws.apply(event));
    }
    let items = &ws.get(id).unwrap().turns[0].items;
    assert_eq!(items[0].info.status, ItemStatus::Declined);
    assert!(items[0].text.is_empty());
    assert_eq!(items[1].info.status, ItemStatus::Interrupted);
}
