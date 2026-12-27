//! Drive the bundled module through the same connection API as a live worker.
use super::{Output, Protocol as Connection};
use crate::Provider;
use naive_core::{
    Action, AgentEvent, Change, ConversationRef, Outcome, Record, RunId, SessionId, Status,
    Workspace,
};
use serde_json::{Value, json};

pub(super) const TALL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==";
pub(super) const WIDE_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGNgYPgPRAAFAgH/wSuWnwAAAABJRU5ErkJggg==";

struct Protocol(Connection);

impl Default for Protocol {
    fn default() -> Self {
        Self::with_suggestions(false)
    }
}

impl Protocol {
    fn with_suggestions(enabled: bool) -> Self {
        let mut conn = Connection::new(&Provider {
            name: "codex".into(),
            flags: [("prompt_suggestions".into(), enabled)].into(),
            module: "naive.backends.codex".into(),
            path: String::new(),
            dirs: Vec::new(),
        })
        .unwrap();
        assert!(!conn.ready());
        assert!(
            matches!(&conn.drain()[..], [Output::Send(req)] if req["method"]=="initialize" && req["id"]==0
                && req["params"]["capabilities"]["experimentalApi"].as_bool().unwrap_or(false) == enabled)
        );
        let init = conn.receive(json!({"id":0, "result":{}})).unwrap();
        assert!(
            matches!(&init[..], [Output::Send(msg)] if msg["method"]=="initialized" && msg["params"] == json!({}))
        );
        assert!(conn.ready());
        Self(conn)
    }

    fn command(&mut self, action: Action) -> Vec<Output> {
        self.0.command(action).unwrap()
    }
    fn receive(&mut self, message: Value) -> Vec<Output> {
        self.0.receive(message).unwrap()
    }
}

#[test]
fn setup_delivers_boolean_flags_to_plugins_before_initialization() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("demo.lua"),
        r#"
        return { connect = function(rpc, flags)
            assert(flags.streaming == true and flags.prompt_suggestions == false)
            assert(flags.model == nil and flags.unset == nil)
            return { submit = function() end }
        end }
    "#,
    )
    .unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    crate::Registry::install(&lua).unwrap();
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", dir.path().join("?.lua"))
        .unwrap();
    lua.load(
        r#"
        naive.backends.register("demo", "demo")
        naive.backends.setup("demo", { prompt_suggestions = false, model = "small" })
        naive.backends.setup("*", { prompt_suggestions = true, streaming = true })
    "#,
    )
    .exec()
    .unwrap();
    let registry = crate::Registry::finish(&lua).unwrap();
    assert_eq!(
        registry.options["demo"].values,
        [("model".into(), "small".into())].into()
    );
    assert!(!registry.options.contains_key("codex"));
    assert!(
        Connection::new(registry.get("demo").unwrap())
            .unwrap()
            .ready()
    );
    let mut codex = Connection::new(registry.get("codex").unwrap()).unwrap();
    assert!(matches!(&codex.drain()[..], [Output::Send(req)]
        if req["params"]["capabilities"]["experimentalApi"] == true));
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

fn apply(ws: &mut Workspace, output: Vec<Output>) {
    for out in output {
        let Output::Event(event) = out else {
            panic!("unexpected RPC")
        };
        assert!(ws.apply(event));
    }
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
    assert_eq!(first["params"]["sandbox"], "workspace-write");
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
                Output::Options(_) => panic!("options belong to describe"),
                Output::Process(_) => panic!("this backend has one process"),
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
fn sample_only_after_an_opted_in_draft_completes() {
    for (enabled, draft, status) in [
        (true, true, "completed"),
        (false, true, "completed"),
        (true, false, "completed"),
        (true, true, "interrupted"),
    ] {
        let mut p = Protocol::with_suggestions(enabled);
        let mut ws = Workspace::default();
        let id = ws.open("/a".into());
        ws.set_draft(id, "Review".into()).unwrap();
        let mut submission = ws.submit(id).unwrap();
        let run = submission.run;
        assert!(submission.from_draft);
        submission.from_draft = draft;
        p.command(Action::Submit(submission));
        p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
        let out = p.receive(json!({"method":"turn/completed","params":{
            "threadId":"a","turn":{"id":"current","status":status}
        }}));
        assert!(matches!(
            out.first(),
            Some(Output::Event(AgentEvent::Turn {
                change: Change::Finished(_),
                ..
            }))
        ));
        if !enabled || !draft || status != "completed" {
            assert_eq!(out.len(), 1);
            continue;
        }
        let Output::Send(req) = &out[1] else {
            panic!("{out:?}")
        };
        assert_eq!(req["method"], "thread/sample");
        assert_eq!(req["params"]["threadId"], "a");
        assert_eq!(req["params"]["expectedTurnId"], "current");
        assert_eq!(req["params"]["effort"], "low");
        let out =
            p.receive(json!({"id":req["id"],"result":{"sourceTurnId":"current","text":"Fix it"}}));
        assert!(
            matches!(&out[..], [Output::Event(AgentEvent::Signal {run: id, data})]
            if *id == run && data == &json!({"kind":"prompt_suggestion","text":"Fix it"}))
        );
    }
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
fn token_usage_reports_the_latest_request_against_a_known_window() {
    let (mut p, run) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let mut usage = |turn: &str, window: Value| {
        p.receive(
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"a","turnId":turn,
            "tokenUsage":{"total":{"totalTokens":900},"last":{"totalTokens":120},"modelContextWindow":window}}}),
        )
    };
    assert!(usage("current", Value::Null).is_empty());
    assert!(usage("stale", json!(400)).is_empty());
    let output = usage("current", json!(400));
    let [Output::Event(AgentEvent::Context { run: id, context })] = &output[..] else {
        panic!("{output:?}")
    };
    assert_eq!((*id, context.used, context.limit), (run, 120, 400));
}

#[test]
fn codex_counts_each_request_once_without_cache_hits() {
    let (mut p, run) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    for total in [900, 900, 1020] {
        p.receive(json!({"method":"thread/tokenUsage/updated","params":{
            "threadId":"a","turnId":"current","tokenUsage":{"total":{"totalTokens":total},
            "last":{"totalTokens":120,"cachedInputTokens":80}}}}));
    }
    let out = p.receive(json!({"method":"turn/completed","params":{
        "threadId":"a","turn":{"id":"current","status":"completed"}
    }}));
    assert!(
        matches!(out.first(), Some(Output::Event(AgentEvent::Signal {run: id, data}))
        if *id == run && data == &json!({"kind":"token_usage","tokens":80}))
    );
}

#[test]
fn approvals_answer_the_original_wire_id_with_exactly_what_was_chosen() {
    let (mut p, run) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let command = "item/commandExecution/requestApproval";
    let access = json!({"network":{"enabled":true},"fileSystem":null});
    let form = json!({"mode":"form","requestedSchema":{"type":"object","properties":{}}});
    let fields = json!({"mode":"form","requestedSchema":{"properties":{"token":{}}}});
    for (index, (method, params, action, expected)) in [
        (command, json!({}), "decline", json!({"decision":"decline"})),
        (command, json!({}), "approve", json!({"decision":"accept"})),
        (
            "item/fileChange/requestApproval",
            json!({}),
            "approve_session",
            json!({"decision":"acceptForSession"}),
        ),
        (
            "item/permissions/requestApproval",
            json!({"permissions":access}),
            "approve",
            json!({"permissions":access,"scope":"turn"}),
        ),
        (
            "item/permissions/requestApproval",
            json!({"permissions":access}),
            "decline",
            json!({"permissions":{},"scope":"turn"}),
        ),
        (
            "mcpServer/elicitation/request",
            form,
            "approve",
            json!({"action":"accept","_meta":null,"content":{}}),
        ),
        (
            "mcpServer/elicitation/request",
            fields,
            "decline",
            json!({"action":"decline","_meta":null,"content":null}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = if index % 2 == 0 {
            json!(index)
        } else {
            json!(index.to_string())
        };
        let mut params = params;
        params["threadId"] = json!("a");
        params["turnId"] = json!("current");
        let consent_only = params["requestedSchema"]["properties"]["token"].is_null();
        let output = p.receive(json!({"id":id,"method":method,"params":params}));
        let [
            Output::Event(AgentEvent::Turn {
                change: Change::Requested(r),
                ..
            }),
        ] = &output[..]
        else {
            panic!()
        };
        assert_eq!(r.actions.last().unwrap().id, "decline");
        assert_eq!(r.actions.len() > 1, consent_only);
        let reply = |action: &str| {
            Action::Respond(naive_core::Response {
                run,
                request: r.id.clone(),
                action: action.into(),
                text: None,
            })
        };
        assert!(p.command(reply("accept")).is_empty());
        let out = p.command(reply(action));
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
        assert!(p.command(reply(action)).is_empty());
    }
    let unknown=p.receive(json!({"id":9,"method":"item/tool/requestUserInput","params":{"threadId":"a","turnId":"current"}}));
    assert!(
        matches!(&unknown[..],[Output::Send(reply),Output::Event(AgentEvent::Turn{change:Change::Notice(_),..})] if reply.get("error").is_some())
    );
}

#[test]
fn codex_questions_collect_one_answer_per_id_and_expire_with_the_server_request() {
    let (mut p, run) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let ask = |id: Value| {
        json!({"id":id,"method":"item/tool/requestUserInput","params":{
            "threadId":"a","turnId":"current","itemId":"ask","isBlocking":false,
            "questions":[
                {"id":"format","header":"Format","question":"Which format?","isOther":true,
                 "options":[{"label":"CSV","description":"Spreadsheet"},{"label":"JSON","description":"Nested"}]},
                {"id":"scope","header":"Scope","question":"Which entries?","options":[{"label":"All"}]}
            ]
        }})
    };
    let respond = |id: &str, action: &str, text: Option<&str>| {
        Action::Respond(naive_core::Response {
            run,
            request: id.into(),
            action: action.into(),
            text: text.map(String::from),
        })
    };
    for (id, values, expected) in [
        (
            7,
            json!(["Parquet", "Café"]),
            json!({"format":{"answers":["Parquet"]},"scope":{"answers":["Café"]}}),
        ),
        (8, json!([false, 1]), json!({"scope":{"answers":["All"]}})),
        (9, json!([1, "invalid"]), json!({})),
        (10, json!([1]), json!({})),
        (
            0,
            json!([2, 1]),
            json!({"format":{"answers":["JSON"]},"scope":{"answers":["All"]}}),
        ),
    ] {
        let mut batch = ask(json!(id));
        if id == 7 {
            batch["params"]["questions"][1]["options"] = Value::Null;
        } else {
            batch["params"]["questions"][1]["isOther"] = json!(false);
        }
        let out = p.receive(batch.clone());
        let [
            Output::Event(AgentEvent::Turn {
                change: Change::Requested(request),
                ..
            }),
        ] = &out[..]
        else {
            panic!()
        };
        assert_eq!(request.kind, "question");
        assert_eq!(request.title, "Which format?");
        assert_eq!(
            request.data["questions"][0]["options"][1]["detail"],
            "Nested"
        );
        assert_eq!(request.data["questions"][1]["write"], id == 7);
        assert!(p.receive(batch).is_empty());
        assert!(p.command(respond(&request.id, "approve", None)).is_empty());
        let out = p.command(respond(&request.id, "submit", Some(&values.to_string())));
        let [
            Output::Event(AgentEvent::Turn {
                change: Change::Resolved(done),
                ..
            }),
            Output::Send(reply),
        ] = &out[..]
        else {
            panic!()
        };
        assert_eq!(done, &request.id);
        assert_eq!(reply, &json!({"id":id,"result":{"answers":expected}}));
        assert!(p.command(respond(&request.id, "decline", None)).is_empty());
    }

    let out = p.receive(ask(json!("0")));
    let [
        Output::Event(AgentEvent::Turn {
            change: Change::Requested(request),
            ..
        }),
    ] = &out[..]
    else {
        panic!()
    };
    let out = p.receive(
        json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":"0"}}),
    );
    assert!(
        matches!(&out[..],[Output::Event(AgentEvent::Turn{change:Change::Resolved(key),..})] if key==&request.id)
    );
    assert!(
        p.command(respond(&request.id, "submit", Some("[1,1]")))
            .is_empty()
    );
}

#[test]
fn an_edit_shows_its_diff_before_asking_and_after_restarting() {
    let (mut p, _) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let patch = json!({"type":"fileChange","id":"patch","status":"inProgress","changes":[
        {"path":"/work/app/src/main.rs","kind":{"type":"update"},"diff":"@@ -1 +1,2 @@\n-old\n+new\n+more"},
    ]});
    let item = |out: &[Output]| match out {
        [
            Output::Event(AgentEvent::Turn {
                change: Change::Item(item),
                ..
            }),
        ] => (item.info.title.clone(), item.text.clone().unwrap()),
        other => panic!("{other:?}"),
    };
    let params = |extra: Value| {
        let mut params = json!({"threadId":"a","turnId":"current"});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        params
    };
    let (title, text) =
        item(&p.receive(json!({"method":"item/started","params":params(json!({"item":patch}))})));
    assert_eq!(title, "Edit    app/src/main.rs  +2 -1");
    assert!(text.starts_with("/work/app/src/main.rs\n@@") && text.ends_with("+more"));
    let output = p.receive(json!({"id":7,"method":"item/fileChange/requestApproval",
        "params":params(json!({"itemId":"patch","reason":"Outside the sandbox"}))}));
    assert!(
        matches!(&output[..], [Output::Event(AgentEvent::Turn { change: Change::Requested(r), .. })]
        if r.description == "Edit app/src/main.rs +2 -1 · Outside the sandbox"
            && r.data == json!({"item":"patch"}))
    );
    let changes = json!([{"path":"/a","kind":{"type":"add"},"diff":"one\ntwo\n"},
        {"path":"/b","kind":{"type":"delete"},"diff":"gone\n"}]);
    let (title, text) = item(&p.receive(json!({"method":"item/fileChange/patchUpdated",
        "params":params(json!({"itemId":"patch","changes":changes}))})));
    assert_eq!(title, "Edit    /a and 1 more  +2 -1");
    let files = "/a\n@@ -0,0 +1,2 @@\n+one\n+two\n/b\n@@ -1,1 +0,0 @@\n-gone";
    assert_eq!(text, files);

    let (mut ws, session, mut p) = restored();
    let output = p.receive(json!({"id":1,"result":{"nextCursor":null,"data":[
        {"id":"t","status":"completed","items":[patch]}]}}));
    let Ok([Output::Event(event)]) = <[Output; 1]>::try_from(output) else {
        panic!()
    };
    assert!(ws.apply(event));
    let item = &ws.get(session).unwrap().turns[0].items[0];
    assert_eq!(item.info.kind, "edit");
    assert_ne!(item.info.status, naive_core::ItemStatus::Running);
}

/// Answer the catalog requests and return the published options.
fn describe(p: &mut Protocol, config: Value, models: Value) -> Vec<naive_core::OptionSpec> {
    let sent = p.0.describe().unwrap();
    assert!(matches!(&sent[..], [Output::Send(r)] if r["method"] == "config/read"));
    let sent = p.receive(json!({"id":1,"result":{"config":config}}));
    assert!(matches!(&sent[..], [Output::Send(r)] if r["method"] == "model/list"));
    let Ok([Output::Options(options)]) = <[Output; 1]>::try_from(p.receive(models)) else {
        panic!("missing options")
    };
    options
}

fn values(options: &[naive_core::OptionSpec]) -> naive_core::Settings {
    naive_core::resolve(options, &[])
        .into_iter()
        .map(|(spec, choice)| (spec.id.clone(), choice.id.clone()))
        .collect()
}

#[test]
fn options_combine_the_catalog_with_the_users_codex_config() {
    let model = |id: &str, default: bool| {
        json!({"id":id,"model":id,"displayName":id.to_uppercase(),"description":"Model","isDefault":default,
            "defaultReasoningEffort":"low","supportedReasoningEfforts":[
            {"reasoningEffort":"low","description":"Quick"},{"reasoningEffort":"high","description":"Deep"}]})
    };
    let models = json!({"id":2,"result":{"data":[model("small", false), model("large", true)],"nextCursor":null}});
    let options = describe(&mut Protocol::default(), json!({}), models.clone());
    assert_eq!(options[0].choices[1].label, "LARGE");
    let expect = |options: &[naive_core::OptionSpec], model: &str, reasoning: &str| {
        let values = values(options);
        assert_eq!(values["model"], model);
        assert_eq!(values["reasoning"], reasoning);
        assert_eq!(values["permissions"], "workspace");
    };
    expect(&options, "large", "low");
    let config = json!({"model":"small","model_reasoning_effort":"high"});
    let options = describe(&mut Protocol::default(), config, models.clone());
    expect(&options, "small", "high");
    let config = json!({"model":"private","model_reasoning_effort":"high"});
    let options = describe(&mut Protocol::default(), config, models);
    expect(&options, "private", "high");

    let error = json!({"id":2,"error":{"code":1,"message":"offline"}});
    let options = describe(&mut Protocol::default(), Value::Null, error);
    assert_eq!(values(&options).len(), 1);
}

#[test]
fn every_turn_sends_the_chosen_options_and_never_guesses_permissions() {
    let mut p = Protocol::default();
    describe(
        &mut p,
        json!({"model_reasoning_summary":"none",
            "features":{"default_mode_request_user_input":false},
            "sandbox_workspace_write":{"network_access":true,"writable_roots":["/cache"]}}),
        json!({"id":2,"error":{"code":1,"message":"offline"}}),
    );
    let mut ws = Workspace::default();
    let session = ws.open("/a".into());
    let mut send = |p: &mut Protocol, options: &[(&str, &str)]| {
        for (id, value) in options {
            ws.set_option(session, (*id).into(), (*value).into());
        }
        let (run, request) = submit(&mut ws, session, p);
        ws.apply(AgentEvent::Turn {
            run,
            change: Change::Started(ConversationRef {
                provider: "codex".into(),
                native_id: "a".into(),
            }),
        });
        ws.apply(AgentEvent::Turn {
            run,
            change: Change::Finished(Outcome::Completed),
        });
        ws.relocate(session, "/trees/one".into());
        request
    };
    let start = send(
        &mut p,
        &[
            ("model", "small"),
            ("reasoning", "high"),
            ("permissions", "read-only"),
        ],
    );
    assert!(start["params"]["config"]["features.default_mode_request_user_input"].is_null());
    assert_eq!(start["params"]["model"], "small");
    assert_eq!(start["params"]["sandbox"], "read-only");
    assert_eq!(start["params"]["approvalPolicy"], "on-request");
    let output = p.receive(json!({"id":3,"result":{"thread":{"id":"a"}}}));
    let [Output::Send(turn)] = &output[..] else {
        panic!()
    };
    assert_eq!(turn["params"]["effort"], "high");
    assert_eq!(turn["params"]["summary"], "none");
    assert_eq!(turn["params"]["sandboxPolicy"], json!({"type":"readOnly"}));

    let turn = send(&mut p, &[("permissions", "workspace"), ("model", "large")]);
    assert_eq!(turn["method"], "turn/start");
    assert_eq!(turn["params"]["model"], "large");
    assert_eq!(
        turn["params"]["sandboxPolicy"],
        json!({"type":"workspaceWrite","networkAccess":true,"writableRoots":["/cache"],
            "excludeSlashTmp":false,"excludeTmpdirEnvVar":false})
    );
    assert_eq!(turn["params"]["cwd"], "/trees/one");
    let turn = send(&mut p, &[("permissions", "full")]);
    assert_eq!(turn["params"]["sandboxPolicy"]["type"], "dangerFullAccess");
    assert_eq!(turn["params"]["approvalPolicy"], "never");

    ws.set_option(session, "permissions".into(), "everything".into());
    ws.set_draft(session, "test".into());
    let output = p.command(Action::Submit(ws.submit(session).unwrap()));
    assert!(
        matches!(&output[..], [Output::Event(AgentEvent::Turn { change: Change::Finished(Outcome::Failed(reason)), .. })]
        if reason.contains("everything"))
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
    restored_with_limit(1)
}

fn restored_with_limit(limit: usize) -> (Workspace, SessionId, Protocol) {
    let mut ws = Workspace::default();
    let session = ws.restore(
        "/app".into(),
        Record {
            draft: "saved draft".into(),
            conversation: Some(ConversationRef {
                provider: "codex".into(),
                native_id: "native".into(),
            }),
            ..Default::default()
        },
    );
    let mut p = Protocol::default();
    let output = p.command(ws.load_recent(session, limit).unwrap());
    assert!(
        matches!(&output[..],[Output::Send(r)] if r["method"]=="thread/turns/list" && r["params"]["threadId"]=="native" && r["params"]["sortDirection"]=="desc" && r["params"]["limit"]==limit)
    );
    (ws, session, p)
}

#[test]
fn retiring_codex_releases_each_writer_only_when_its_turn_ends() {
    let mut ws = Workspace::default();
    let mut p = Protocol::with_suggestions(true);
    assert!(
        p.0.command
            .as_ref()
            .unwrap()
            .iter()
            .any(|arg| arg == "thread_unload_delay_secs=0")
    );
    for thread in ["idle", "busy"] {
        let session = ws.open(format!("/{thread}").into());
        let (_, start) = submit(&mut ws, session, &mut p);
        let out = p.receive(json!({"id":start["id"], "result":{"thread":{"id":thread}}}));
        let [Output::Send(turn)] = &out[..] else {
            panic!()
        };
        apply(
            &mut ws,
            p.receive(json!({"id":turn["id"],"result":{"turn":{"id":"t"}}})),
        );
    }
    let complete = |thread| {
        json!({"method":"turn/completed","params":{
            "threadId":thread,"turn":{"id":"t","status":"completed"}
        }})
    };
    let unsubscribe = |out: &Output, thread: &str| {
        matches!(out, Output::Send(req)
        if req["method"] == "thread/unsubscribe" && req["params"]["threadId"] == thread)
    };
    let out = p.receive(complete("idle"));
    assert!(
        matches!(&out[..], [Output::Event(_), Output::Send(req)] if req["method"] == "thread/sample")
    );
    let out = p.0.retire().unwrap();
    assert!(matches!(&out[..], [req] if unsubscribe(req, "idle")));
    let out = p.receive(complete("busy"));
    assert!(matches!(&out[..], [req, Output::Event(AgentEvent::Turn {
        change: Change::Finished(Outcome::Completed), ..
    })] if unsubscribe(req, "busy")));
}

#[test]
fn only_a_refused_resume_can_retry_before_sending_the_prompt() {
    use crate::process::{Event, Exit, Request};
    for (cancel, still_locked) in [(false, false), (false, true), (true, false)] {
        let (mut ws, session, mut p) = restored();
        apply(&mut ws, p.receive(json!({"id":1,"result":{"data":[]}})));
        let (run, resume) = submit(&mut ws, session, &mut p);
        let locked = |id: &Value| {
            json!({"id":id,"error":{
                "code":-32600,"message":"thread native already has an active writer"
            }})
        };
        let wait = p.receive(locked(&resume["id"]));
        let [Output::Process(Request::Start(id, _))] = &wait[..] else {
            panic!("{wait:?}")
        };
        if cancel {
            assert!(p.command(Action::Interrupt(run)).is_empty());
        }
        let out = p.0.process(*id, Event::Exited(Exit::default())).unwrap();
        if cancel {
            assert!(matches!(
                &out[..],
                [Output::Event(AgentEvent::Turn {
                    change: Change::Finished(Outcome::Interrupted),
                    ..
                })]
            ));
            continue;
        }
        let [Output::Send(retry)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(retry["method"], "thread/resume");
        assert_eq!(retry["params"], resume["params"]);
        if still_locked {
            apply(&mut ws, p.receive(locked(&retry["id"])));
            assert_eq!(ws.get(session).unwrap().draft, "test");
        } else {
            let out = p.receive(json!({"id":retry["id"],"result":{"thread":{"id":"native"}}}));
            assert!(
                matches!(&out[..], [Output::Send(req)] if req["method"] == "turn/start"
                && req["params"]["threadId"] == "native")
            );
        }
    }
}

#[test]
fn paged_history_is_read_before_resuming_and_sending() {
    let (mut ws, session, mut p) = restored_with_limit(2);
    let first = p.receive(
        json!({"id":1,"result":{"data":[{"status":"completed","items":[
        {"type":"userMessage","content":[{"type":"text","text":"hello"}]},
        {"type":"agentMessage","id":"msg","text":"world"},
        {"type":"userMessage","id":"more","content":[{"type":"text","text":"follow up"}]}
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
    assert_eq!(saved.turns[1].prompt, "hello");
    assert_eq!(saved.turns[1].items[0].text, "world");
    assert_eq!(saved.turns[1].items[1].info.kind, "prompt");
    assert_eq!(saved.turns[1].items[1].text, "follow up");
    assert_eq!(
        saved.turns[0].status,
        Status::Finished(Outcome::Interrupted)
    );
    assert_eq!(saved.draft, "saved draft");
    assert!(p.0.runs.is_empty());
    let (run, resume) = submit(&mut ws, session, &mut p);
    assert_eq!(run.index, 2);
    assert_eq!(resume["method"], "thread/resume");
    assert_eq!(resume["params"]["threadId"], "native");
    assert_eq!(resume["params"]["sandbox"], "workspace-write");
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
            flags: Default::default(),
            module: "example".into(),
            path: dir.path().join("?.lua").to_str().unwrap().into(),
            dirs: Vec::new(),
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
fn adapters_can_report_their_own_progress_keys() {
    let (_, _, output) = local_adapter(
        r#"
        return { connect = function() return {
          submit = function(run)
            assert(not pcall(function() run:progress("") end))
            run:progress("indexing")
          end,
        } end }
        "#,
    );
    assert!(matches!(&output[..], [Output::Event(AgentEvent::Turn {
        change: Change::Progress(key), ..
    })] if key == "indexing"));
}

#[test]
fn a_history_request_carries_no_servers() {
    let (mut protocol, ..) = local_adapter(
        r#"
        return { capabilities = { history = true }, connect = function() return {
          submit = function() end,
          history = function(...)
            local kinds, done = {}, select(2, ...)
            for i = 1, select('#', ...) do kinds[i] = type((select(i, ...))) end
            done(nil, table.concat(kinds, " "))
          end,
        } end }
        "#,
    );
    let mut ws = Workspace::default();
    let conversation = Some(ConversationRef {
        provider: "example".into(),
        native_id: "native".into(),
    });
    let session = ws.restore(
        "/a".into(),
        Record {
            conversation,
            ..Default::default()
        },
    );
    let output = protocol.command(ws.load_history(session).unwrap());
    let [Output::Event(AgentEvent::History { result, .. })] = &output[..] else {
        panic!("{output:?}")
    };
    assert_eq!(
        result.as_ref().unwrap_err(),
        "string function nil number string boolean"
    );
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
                text: None,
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
        text: None,
    }));
    assert!(
        matches!(&events[..], [Output::Event(AgentEvent::Turn { change: Change::Resolved(id), .. })] if id == "old")
    );
}

#[test]
fn reasoning_starts_before_any_summary_arrives() {
    let (mut p, _) = starting();
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let events = p.receive(json!({"method":"item/started","params":{
        "threadId":"a","turnId":"current","item":{"type":"reasoning","id":"r","summary":[]}}}));
    let [
        Output::Event(AgentEvent::Turn {
            change: Change::Item(item),
            ..
        }),
    ] = events.as_slice()
    else {
        panic!()
    };
    assert_eq!(item.info.title, "Thinking…");
    assert_eq!(item.info.status, naive_core::ItemStatus::Running);
    assert_eq!(item.text, None);
}

#[test]
fn reasoning_streams_only_summary_parts_and_restores_the_final_snapshot() {
    use naive_core::ItemStatus;
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let session = ws.open("/app".into());
    submit(&mut ws, session, &mut p);
    let start = p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    assert!(matches!(&start[..], [Output::Send(r)] if r["params"]["summary"]=="auto"));
    let mut receive = |method: &str, mut params: Value| {
        params["threadId"] = json!("a");
        params["turnId"] = json!("current");
        p.receive(json!({"method":method,"params":params}))
    };
    let empty = json!({"type":"reasoning","id":"empty","summary":[],"content":["ignored"],
        "startedAtMs":1000,"completedAtMs":1352});
    let summary = json!({"type":"reasoning","id":"r","summary":["First","Second"],
        "content":["ignored"],"startedAtMs":500,"completedAtMs":12500});
    receive("item/started", json!({"item":empty}));
    receive(
        "item/reasoning/textDelta",
        json!({"itemId":"empty","delta":"ignored"}),
    );
    receive("item/completed", json!({"item":empty}));
    receive(
        "item/started",
        json!({"item":{"id":"r","type":"reasoning","summary":[]}}),
    );
    for (index, delta) in [(0, "Fir"), (0, "st"), (1, "draft")] {
        receive(
            "item/reasoning/summaryTextDelta",
            json!({"itemId":"r","summaryIndex":index,"delta":delta}),
        );
    }
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    let items = &ws.get(session).unwrap().latest().unwrap().items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].info.title, "Thought for <1s");
    assert_eq!(items[0].info.status, ItemStatus::Completed);
    assert!(items[0].text.is_empty());
    assert!(!items[0].is_foldable());
    assert_eq!(items[1].info.kind, "thinking");
    assert_eq!(items[1].info.status, ItemStatus::Running);
    assert_eq!(items[1].text, "First\n\ndraft");
    apply(
        &mut ws,
        p.receive(json!({"method":"item/completed","params":{
        "threadId":"a","turnId":"current","item":summary}})),
    );
    let live = &ws.get(session).unwrap().latest().unwrap().items[1];
    assert_eq!(live.info.title, "Thought for 12s");
    assert_eq!(live.info.status, ItemStatus::Completed);
    assert_eq!(live.text, "First\n\nSecond");

    let (mut saved, id, mut p) = restored();
    apply(
        &mut saved,
        p.receive(json!({"id":1,"result":{"data":[
        {"status":"completed","items":[empty,summary]}]}})),
    );
    let items = &saved.get(id).unwrap().turns[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].info.title, "Thought for <1s");
    assert!(items[0].text.is_empty());
    assert_eq!(items[1].info, live.info);
    assert_eq!(items[1].text, live.text);
}

fn item_event(method: &str, item: &Value) -> Value {
    json!({"method":method,"params":{"threadId":"a","turnId":"current","item":item}})
}

#[test]
fn retry_and_compaction_are_temporary_and_leave_notices_alone() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let session = ws.open("/app".into());
    submit(&mut ws, session, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    let error = |retry: bool, message: &str| {
        json!({"method":"error","params":{"threadId":"a","turnId":"current",
            "willRetry":retry,"error":{"message":message}}})
    };
    fn turn(ws: &Workspace) -> &naive_core::Turn {
        ws.sessions()[0].active_turn().unwrap()
    }
    apply(&mut ws, p.receive(error(false, "Check permissions")));
    apply(&mut ws, p.receive(error(true, "Waiting for the network")));
    assert!(p.receive(error(true, "Reconnecting…")).is_empty());
    assert_eq!(turn(&ws).activity.as_deref(), Some("reconnecting"));
    assert_eq!(turn(&ws).notice.as_deref(), Some("Check permissions"));
    let delta = |method: &str, id: &str| {
        json!({"method":method,"params":{
            "threadId":"a","turnId":"current","itemId":id,"delta":"ok"
        }})
    };
    apply(
        &mut ws,
        p.receive(delta("item/commandExecution/outputDelta", "cmd")),
    );
    assert_eq!(turn(&ws).activity.as_deref(), Some("reconnecting"));
    apply(&mut ws, p.receive(delta("item/agentMessage/delta", "m")));
    assert_eq!(turn(&ws).activity, None);

    let compact = json!({"type":"contextCompaction","id":"c"});
    apply(&mut ws, p.receive(item_event("item/started", &compact)));
    assert_eq!(turn(&ws).activity.as_deref(), Some("compacting"));
    assert_eq!(turn(&ws).items.len(), 2);
    apply(&mut ws, p.receive(item_event("item/completed", &compact)));
    apply(&mut ws, p.receive(item_event("item/completed", &compact)));
    assert_eq!(turn(&ws).activity, None);
    assert_eq!(turn(&ws).notice.as_deref(), Some("Check permissions"));
    assert_eq!(turn(&ws).items.len(), 3);
    let marker = &turn(&ws).items[2];
    assert_eq!(marker.info.kind, "compaction");

    let (mut saved, id, mut p) = restored();
    apply(
        &mut saved,
        p.receive(
            json!({"id":1,"result":{"data":[{"status":"completed","items":[
                {"type":"agentMessage","id":"before","text":"before"},compact,
                {"type":"agentMessage","id":"after","text":"after"}
            ]}]}}),
        ),
    );
    let items = &saved.get(id).unwrap().turns[0].items;
    assert_eq!(items.len(), 3);
    assert_eq!(items[1].info, marker.info);
    assert_eq!(items[1].id, marker.id);
}

#[test]
fn mcp_calls_match_in_live_and_saved_turns() {
    use naive_core::ItemStatus;

    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let session = ws.open("/app".into());
    submit(&mut ws, session, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    let url = "https://github.com/example/app/pull/23";
    let mut link = json!({"type":"mcpToolCall","id":"link","server":"naive","tool":"link_pull_request",
        "arguments":{"url":url},"status":"inProgress","result":null,"error":null});
    apply(&mut ws, p.receive(item_event("item/started", &link)));
    let running = &ws.get(session).unwrap().latest().unwrap().items[0];
    assert_eq!(running.info.status, ItemStatus::Running);
    assert_eq!(running.info.title, "naive · link_pull_request");

    link["status"] = json!("completed");
    link["result"] = json!({"content":[{"type":"text","text":"linked"}],
        "structuredContent":{"state":"linked"}});
    let failed = json!({"type":"mcpToolCall","id":"failed","server":"other","tool":"lookup",
        "status":"failed","error":{"message":"Unavailable"},"result":null});
    let structured = json!({"type":"mcpToolCall","id":"links","server":"naive","tool":"list_links",
        "status":"completed","result":{"content":[],"structuredContent":{"links":{}}}});
    let task = json!({"type":"mcpToolCall","id":"task","server":"naive","tool":"delegate_task",
        "arguments":{"task":"Review the\nparser"},"status":"completed","result":{"content":[],
        "structuredContent":{"session_id":"0a-1","agent":"claude","model":"opus"}}});
    for item in [&link, &failed, &structured, &task] {
        apply(&mut ws, p.receive(item_event("item/completed", item)));
    }
    let live = &ws.get(session).unwrap().latest().unwrap().items;
    assert_eq!(live.len(), 4);
    assert_eq!(live[3].info.kind, "agent");
    assert_eq!(
        live[3].info.title,
        "Agent   Review the parser · claude opus"
    );
    assert_eq!(
        live[3].info.data["agent"],
        json!({"session":"0a-1","title":"Review the parser","spawn":true})
    );
    assert_eq!(live[0].info.kind, "tool");
    assert_eq!(live[0].info.status, ItemStatus::Completed);
    assert_eq!(live[0].info.data["input"]["url"], url);
    assert_eq!(live[0].text, "linked");
    assert_eq!(live[1].info.status, ItemStatus::Failed);
    assert_eq!(live[1].text, "Unavailable");
    assert_eq!(live[2].text, r#"{"links":{}}"#);

    let (mut saved, id, mut p) = restored();
    apply(
        &mut saved,
        p.receive(json!({"id":1,"result":{"data":[{"status":"completed",
            "items":[link,failed,structured,task]}]}})),
    );
    let items = &saved.get(id).unwrap().turns[0].items;
    assert_eq!(items.len(), live.len());
    for (a, b) in items.iter().zip(live) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.info, b.info);
        assert_eq!(a.text, b.text);
    }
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
    let delta = |id: &str, text: &str| {
        json!({"method":"item/commandExecution/outputDelta",
        "params":{"threadId":"a","turnId":"current","itemId":id,"delta":text}})
    };
    assert!(p.receive(item_event("item/started", &read)).is_empty());
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    apply(&mut ws, p.receive(item_event("item/started", &shell)));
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
    apply(&mut ws, p.receive(item_event("item/started", &reply)));
    for item in [&failed, &finished, &search, &reply] {
        apply(&mut ws, p.receive(item_event("item/completed", item)));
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

#[test]
fn steer_requires_confirmation_for_the_same_turn() {
    let (mut p, run) = starting();
    assert!(p.0.capabilities.steer);
    p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}}));
    let steer = || Action::Steer {
        run,
        text: "also test".into(),
    };
    let output = p.command(steer());
    assert!(
        matches!(&output[..], [Output::Send(request)] if request == &json!({
            "id":3,"method":"turn/steer","params":{
                "threadId":"a","expectedTurnId":"current","input":[{"type":"text","text":"also test"}]
            }
        }))
    );
    for msg in [
        json!({"id":3,"error":{"code":-32600,"message":"rejected"}}),
        json!({"id":4,"result":{"turnId":"other"}}),
    ] {
        assert!(
            matches!(&p.receive(msg)[..], [Output::Event(AgentEvent::Turn {
            run: id, change: Change::Steered(Err(_))
        })] if *id == run)
        );
        assert!(matches!(&p.command(steer())[..], [Output::Send(_)]));
    }
    let output = p.receive(json!({"id":5,"result":{"turnId":"current"}}));
    assert!(matches!(&output[..], [Output::Event(AgentEvent::Turn {
        run: id, change: Change::Steered(Ok(()))
    })] if *id == run));
}

#[test]
fn recent_codex_turns_are_available_before_requesting_older_pages() {
    let (mut ws, session, mut p) = restored();
    let data = json!([{
        "status":"completed", "items":[{"type":"userMessage","content":[{"text":"recent"}]}]
    }]);
    let mut page = p.receive(json!({"id":1,"result":{"data":data,"nextCursor":"older"}}));
    let Output::Event(event) = page.pop().unwrap() else {
        panic!()
    };
    assert!(ws.apply(event));
    assert_eq!(ws.get(session).unwrap().turns[0].prompt, "recent");
    let request = p.command(ws.load_older(session).unwrap());
    assert!(
        matches!(&request[..], [Output::Send(r)] if r["params"]["cursor"] == "older" && r["params"]["limit"] == 10)
    );
    assert!(ws.load_older(session).is_none());
    let mut page = p.receive(json!({"id":2,"result":{"data":[{"status":"completed","items":[]}]}}));
    let Output::Event(event) = page.pop().unwrap() else {
        panic!()
    };
    assert!(ws.apply(event));
    assert_eq!(ws.get(session).unwrap().turns[1].prompt, "recent");
    assert!(ws.load_older(session).is_none());
}

#[test]
fn codex_injects_the_session_server_on_start_and_resume() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    for (i, method) in ["thread/start", "thread/resume"].into_iter().enumerate() {
        let id = ws.open(format!("/project/{i}").into());
        ws.set_draft(id, "test".into()).unwrap();
        let mut submission = ws.submit(id).unwrap();
        if i == 1 {
            submission.conversation = Some(ConversationRef {
                provider: "codex".into(),
                native_id: "saved".into(),
            });
        }
        let server =
            json!({"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":i.to_string()}});
        submission.integration = Some(Box::new(json!({
            "server":server,"instructions":"Session rules",
            "servers":{
                "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer key"}},
                "my-db":{"command":"db-mcp","args":["--read-only"],"env":{"DATABASE_URL":"postgres://app"}},
                "bare":{"command":"server"},
            },
        })));
        let output = p.command(Action::Submit(submission));
        let [Output::Send(req)] = &output[..] else {
            panic!()
        };
        assert_eq!(req["method"], method);
        assert_eq!(req["params"]["config"]["mcp_servers.naive"], server);
        assert_eq!(
            req["params"]["config"]["mcp_servers.docs"],
            json!({"url":"https://example.com/mcp","http_headers":{"Authorization":"Bearer key"}})
        );
        assert_eq!(
            req["params"]["config"]["mcp_servers.my-db"],
            json!({"command":"db-mcp","args":["--read-only"],"env":{"DATABASE_URL":"postgres://app"}})
        );
        assert_eq!(
            req["params"]["config"]["mcp_servers.bare"],
            json!({"command":"server"})
        );
        assert_eq!(
            req["params"]["config"]["features.default_mode_request_user_input"],
            true
        );
        assert_eq!(req["params"]["developerInstructions"], "Session rules");
    }
}

#[test]
fn codex_diagnostics_hide_the_private_values_of_the_servers() {
    let failed = |output: Vec<Output>| {
        let [
            Output::Event(AgentEvent::Turn {
                change: Change::Finished(Outcome::Failed(reason)),
                ..
            }),
        ] = &output[..]
        else {
            panic!("{output:?}")
        };
        reason.clone()
    };
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let first = ws.open("/a".into());
    ws.set_draft(first, "test".into()).unwrap();
    let mut submission = ws.submit(first).unwrap();
    submission.integration = Some(Box::new(json!({
        "server":{"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":"naive-token"}},
        "servers":{
            "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer header-key"}},
            "db":{"command":"db-mcp","env":{"DATABASE_URL":"postgres://app:pw@db"}},
        },
    })));
    p.command(Action::Submit(submission));
    let refused = p.receive(json!({"id":1,"error":{"message":
        "docs refused Bearer header-key, header-key, naive-token and postgres://app:pw@db"}}));
    assert_eq!(
        failed(refused),
        "docs refused [private], [private], [private] and [private]"
    );

    let second = ws.open("/b".into());
    submit(&mut ws, second, &mut p);
    p.receive(json!({"id":2,"result":{"thread":{"id":"a"}}}));
    p.receive(json!({"id":3,"result":{"turn":{"id":"current"}}}));
    let notice = p.receive(
        json!({"method":"error","params":{"threadId":"a","turnId":"current",
        "willRetry":false,"error":{"message":"retry with header-key"}}}),
    );
    assert!(
        matches!(&notice[..], [Output::Event(AgentEvent::Turn { change: Change::Notice(text), .. })]
            if text == "retry with [private]"),
        "{notice:?}"
    );
    let tool = p.receive(item_event(
        "item/completed",
        &json!({"type":"mcpToolCall","id":"x","server":"docs","tool":"search","status":"failed",
            "error":{"message":"sent header-key"},"result":null}),
    ));
    assert!(format!("{tool:?}").contains("sent [private]"), "{tool:?}");
    let ended = p.receive(
        json!({"method":"turn/completed","params":{"threadId":"a","turn":{
        "id":"current","status":"failed","error":{"message":"stopped by naive-token"}}}}),
    );
    assert_eq!(failed(ended), "stopped by [private]");
}

#[test]
fn restored_codex_errors_hide_the_private_values_of_an_earlier_turn() {
    let mut ws = Workspace::default();
    let conversation = Some(ConversationRef {
        provider: "codex".into(),
        native_id: "native".into(),
    });
    let session = ws.restore(
        "/app".into(),
        Record {
            conversation,
            ..Default::default()
        },
    );
    let mut p = Protocol::default();
    let other = ws.open("/b".into());
    ws.set_draft(other, "test".into()).unwrap();
    let mut submission = ws.submit(other).unwrap();
    submission.integration = Some(Box::new(json!({"servers":{
        "db":{"command":"db-mcp","env":{"DATABASE_URL":"postgres://app:pw@db"}},
    }})));
    p.command(Action::Submit(submission));
    p.command(ws.load_history(session).unwrap());
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"data":[{"status":"failed",
            "error":{"message":"no route to postgres://app:pw@db"},
            "items":[{"type":"agentMessage","id":"m","text":"It is postgres://app:pw@db"}]}]}})),
    );
    let turn = &ws.get(session).unwrap().turns[0];
    assert_eq!(
        turn.status,
        Status::Finished(Outcome::Failed("no route to [private]".into()))
    );
    assert_eq!(turn.items[0].text, "It is postgres://app:pw@db");
}

#[test]
fn returning_to_codex_reuses_its_thread_after_another_agent_answers() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let id = ws.open("/a".into());
    let (run, _) = submit(&mut ws, id, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    let accept = |ws: &mut Workspace, run, provider: &str| {
        let reference = ConversationRef {
            provider: provider.into(),
            native_id: "a".into(),
        };
        for change in [
            Change::Started(reference),
            Change::Finished(Outcome::Completed),
        ] {
            assert!(ws.apply(AgentEvent::Turn { run, change }));
        }
    };
    accept(&mut ws, run, "codex");
    assert!(ws.set_backend(id, "claude".into(), true));
    let other = ws.follow_up(id, "continue".into(), None).unwrap();
    assert_eq!(other.conversation, None);
    accept(&mut ws, other.run, "claude");
    assert!(ws.set_backend(id, "codex".into(), true));
    let mut returning = ws.follow_up(id, "test".into(), None).unwrap();
    returning.conversation = Some(
        ws.get(id)
            .unwrap()
            .previous_segment()
            .unwrap()
            .conversation
            .clone(),
    );
    let [Output::Send(request)] = &p.command(Action::Submit(returning))[..] else {
        panic!()
    };
    assert_eq!(request["method"], "turn/start");
    assert_eq!(request["params"]["threadId"], "a");
}

#[test]
fn codex_resumes_a_cached_thread_with_new_instructions() {
    let mut p = Protocol::default();
    let mut ws = Workspace::default();
    let id = ws.open("/app".into());
    submit(&mut ws, id, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"native"}}}));
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"turn"}}})),
    );
    apply(
        &mut ws,
        p.receive(
            json!({"method":"turn/completed","params":{"threadId":"native",
        "turn":{"id":"turn","status":"completed","items":[]}}}),
        ),
    );
    let mut next = ws.follow_up(id, "after".into(), None).unwrap();
    next.integration = Some(Box::new(json!({"refresh":true,"instructions":"New rules"})));
    let [Output::Send(req)] = &p.command(Action::Submit(next))[..] else {
        panic!()
    };
    assert_eq!(req["method"], "thread/resume");
    assert_eq!(req["params"]["threadId"], "native");
    assert_eq!(req["params"]["developerInstructions"], "New rules");
}

#[test]
fn a_thread_can_continue_in_another_session_after_its_turn_ends() {
    let mut p = Protocol::default();
    let mut ws = Workspace::default();
    let first = ws.open("/app".into());
    let (_, _) = submit(&mut ws, first, &mut p);
    let started = p.receive(json!({"id":1,"result":{"thread":{"id":"native"}}}));
    assert!(matches!(&started[..], [Output::Send(r)] if r["method"]=="turn/start"));
    let out = p.receive(json!({"id":2,"result":{"turn":{"id":"turn"}}}));
    apply(&mut ws, out);
    let out = p.receive(
        json!({"method":"turn/completed","params":{"threadId":"native",
        "turn":{"id":"turn","status":"completed","items":[]}}}),
    );
    apply(&mut ws, out);

    let second = ws.restore(
        "/app".into(),
        Record {
            conversation: Some(ConversationRef {
                provider: "codex".into(),
                native_id: "native".into(),
            }),
            ..Record::new()
        },
    );
    p.command(ws.load_history(second).unwrap());
    let out = p.receive(json!({"id":3,"result":{"data":[]}}));
    apply(&mut ws, out);
    let (_, resume) = submit(&mut ws, second, &mut p);
    assert_eq!(resume["method"], "thread/resume");
    let out = p.receive(json!({"id":4,"result":{"thread":{"id":"native"}}}));
    assert!(matches!(&out[..], [Output::Send(r)] if r["method"]=="turn/start"));
}

#[test]
fn restored_files_reserve_the_same_space_as_live_images() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.png");
    image::RgbImage::new(320, 240).save(&path).unwrap();
    let encoded = STANDARD.encode(std::fs::read(&path).unwrap());
    let view = json!({"type":"imageView","id":"view","path":path});
    let mcp = json!({"type":"mcpToolCall","id":"shot","server":"browser","tool":"capture",
        "status":"completed","result":{"content":[
            {"type":"image","data":"!"},{"type":"image","data":encoded},{"type":"text","text":"caption"},
            {"type":"image","data":TALL_PNG},{"type":"image","data":encoded}]}});
    let missing = json!({"type":"imageView","id":"missing","path":dir.path().join("missing.png")});
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let session = ws.open("/app".into());
    submit(&mut ws, session, &mut p);
    p.receive(json!({"id":1,"result":{"thread":{"id":"a"}}}));
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"current"}}})),
    );
    apply(&mut ws, p.receive(item_event("item/started", &view)));
    assert!(
        ws.get(session).unwrap().latest().unwrap().items[0]
            .info
            .data["thumbnail"]
            .is_null()
    );
    let reply = json!({"type":"agentMessage","id":"reply",
        "text":format!("![Screenshot](<{}>)", path.display())});
    for item in [&view, &mcp, &missing, &reply] {
        apply(&mut ws, p.receive(item_event("item/completed", item)));
    }
    let live = &ws.get(session).unwrap().latest().unwrap().items;
    assert_eq!(live.len(), 4);
    let thumb = &live[0].info.data["thumbnail"];
    assert_eq!(thumb["width"], 320);
    assert_eq!(thumb["rows"], 80);
    assert_eq!(live[1].info.data["thumbnail"], *thumb);
    let data = &live[1].info.data;
    assert_eq!(data["thumbnail_index"], 2);
    assert_eq!(data["images"][0]["index"], 4);
    assert_eq!(data["images"][0]["thumbnail"]["height"], 2);
    assert_eq!(data["images"][1]["index"], 5);
    assert_eq!(data["images"][1]["thumbnail"], *thumb);
    assert_eq!(live[1].text, "[Image]\n[Image]\ncaption\n[Image]\n[Image]");
    assert!(live[2].info.data["thumbnail"].is_null());
    assert!(live[2].text.ends_with("missing.png"));
    assert_eq!(live[3].info.data["images"][0]["thumbnail"], *thumb);

    let (mut saved, id, mut p) = restored();
    apply(
        &mut saved,
        p.receive(json!({"id":1,"result":{"data":[{"status":"completed",
            "items":[view,mcp,missing,reply]}]}})),
    );
    let items = &saved.get(id).unwrap().turns[0].items;
    assert_eq!(items.len(), live.len());
    for (a, b) in items.iter().zip(live) {
        assert_eq!(a.text, b.text);
    }
    assert_eq!(items[1].info, live[1].info);
    assert_eq!(items[2].info, live[2].info);
    let pending = &items[0].info.data["thumbnail"];
    assert_eq!(items[3].info.data["images"][0]["thumbnail"], *pending);
    assert_eq!(pending["source"]["path"], path.to_str().unwrap());
    assert!(pending["graphic"].is_null());
    for key in ["width", "height", "columns", "rows"] {
        assert_eq!(pending[key], thumb[key]);
    }
}

#[cfg(unix)]
#[test]
fn video_previews_use_the_session_path_and_skip_remote_or_missing_media() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo clip.MP4");
    image::RgbImage::new(64, 36)
        .save_with_format(&path, image::ImageFormat::Png)
        .unwrap();
    let p = Protocol::default();
    let lua = &p.0.lua;
    lua.load(
        r#"
        local system = naive.system
        calls = 0
        naive.system = function(argv, opts)
            assert(argv[1] == "ffmpeg")
            assert(opts.stdin_path:match("/demo clip.MP4$"))
            calls = calls + 1
            return system({"cat"}, opts)
        end
    "#,
    )
    .exec()
    .unwrap();
    let link = "[demo](demo%20clip.MP4)";
    let text = format!(
        "{link} {link} [bad](missing.webm) ![web](https://example.org/a.mov) `[code](clip.mkv)`"
    );
    let history = super::message_data(lua, &text, dir.path().to_str(), true).unwrap();
    assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 0);
    assert_eq!(history["images"].as_array().unwrap().len(), 1);
    let pending = &history["images"][0];
    assert_eq!(pending["video"], json!(path));
    assert_eq!(pending["thumbnail"]["source"]["video"], true);
    assert_eq!(pending["thumbnail"]["source"]["path"], json!(path));
    let data = super::message_data(lua, &text, dir.path().to_str(), false).unwrap();
    assert_eq!(data["images"].as_array().unwrap().len(), 1);
    let entry = &data["images"][0];
    assert_eq!(entry["offset"], link.len());
    assert_eq!(entry["video"], json!(path));
    assert_eq!(entry["thumbnail"]["width"], 64);
    assert!(super::message_data(lua, link, None, false).is_none());
    assert_eq!(
        super::message_data(lua, link, dir.path().to_str(), false).unwrap(),
        data
    );
    assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 1);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(100))
        .unwrap();
    assert_eq!(
        super::message_data(lua, link, dir.path().to_str(), false).unwrap(),
        data
    );
    assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 2);
    std::fs::write(path, b"invalid frame").unwrap();
    assert!(super::message_data(lua, link, dir.path().to_str(), false).is_none());
    assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 3);
}

#[cfg(unix)]
#[test]
fn worker_system_captures_binary_output_and_reports_missing_programs() {
    let p = Protocol::default();
    p.0.lua
        .load(
            r#"
        local result = naive.system({"printf", [[\000\377]]})
        assert(result.stdout == string.char(0, 255))
        assert(result.code == 0 and result.stderr == "" and not result.error)
        local missing = naive.system({"naive-no-such-command"})
        assert(missing.error and not missing.code and missing.stdout == "")
    "#,
        )
        .exec()
        .unwrap();
}

#[test]
fn worker_stat_reports_file_and_directory_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample");
    std::fs::write(&path, b"abc").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(100))
        .unwrap();
    let p = Protocol::default();
    let lua = &p.0.lua;
    lua.globals()
        .set("root", dir.path().to_str().unwrap())
        .unwrap();
    lua.load(
        r#"
        assert(naive.fs.stat(root).type == "directory")
        local stat = naive.fs.stat(root .. "/sample")
        assert(stat.type == "file" and stat.size == 3)
        assert(math.type(stat.mtime) == "integer" and stat.mtime == 100000000000)
        assert(naive.fs.stat(root .. "/missing") == nil)
    "#,
    )
    .exec()
    .unwrap();
}

#[test]
fn follow_an_existing_agent_without_sending_or_overwriting_a_draft() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let parent = ws.open("/work".into());
    let (_, start) = submit(&mut ws, parent, &mut p);
    let out = p.receive(json!({"id": start["id"], "result":{"thread":{"id":"root"}}}));
    let [Output::Send(request)] = &out[..] else {
        panic!()
    };
    apply(
        &mut ws,
        p.receive(json!({"id":request["id"],"result":{"turn":{"id":"p1"}}})),
    );
    apply(&mut ws, p.receive(json!({"method":"item/completed","params":{
        "threadId":"root","turnId":"p1","item":{"id":"s","type":"collabAgentToolCall",
        "tool":"spawnAgent","receiverThreadIds":["child"],"prompt":"Check tests","agentsStates":{}}
    }})));
    let agent = &ws.get(parent).unwrap().latest().unwrap().items[0];
    assert_eq!(agent.info.data["agent"]["id"], "child");
    let child = ws.restore(
        "/work".into(),
        Record {
            parent: Some(parent),
            conversation: Some(ConversationRef {
                provider: "codex".into(),
                native_id: "child".into(),
            }),
            draft: "Unsent".into(),
            ..Default::default()
        },
    );
    let mut action = ws.load_history(child).unwrap();
    let Action::LoadHistory { follow, .. } = &mut action else {
        panic!()
    };
    *follow = true;
    let out = p.command(action);
    let [Output::Send(request)] = &out[..] else {
        panic!()
    };
    assert_eq!(request["method"], "thread/resume");
    assert_eq!(request["params"]["threadId"], "child");
    apply(
        &mut ws,
        p.receive(json!({"id":request["id"],"result":{"thread":{
            "id":"child","turns":[{"id":"c1","status":"inProgress","items":[
                {"id":"u","type":"userMessage","content":[{"text":"Check tests"}]},
                {"id":"a","type":"agentMessage","text":"Reading"}
            ]}]
        }}})),
    );
    let session = ws.get(child).unwrap();
    assert_eq!(session.draft, "Unsent");
    let run = session.active_turn().unwrap().id;
    apply(
        &mut ws,
        p.receive(json!({"method":"item/agentMessage/delta","params":{
            "threadId":"child","turnId":"c1","itemId":"a","delta":" tests"
        }})),
    );
    assert_eq!(
        ws.get(child).unwrap().latest().unwrap().items[0].text,
        "Reading tests"
    );
    let out = p.command(Action::Interrupt(run));
    assert!(
        matches!(&out[..], [Output::Send(req)] if req["params"]["threadId"]=="child" && req["params"]["turnId"]=="c1")
    );
    apply(
        &mut ws,
        p.receive(json!({"method":"turn/completed","params":{
            "threadId":"child","turn":{"id":"c1","status":"completed"}
        }})),
    );
    assert!(ws.get(parent).unwrap().busy());
    let (_, next) = submit(&mut ws, child, &mut p);
    assert_eq!(next["method"], "turn/start");
    assert_eq!(next["params"]["threadId"], "child");
}

#[test]
fn following_a_mismatched_thread_does_not_start_a_turn() {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let id = ws.restore(
        "/work".into(),
        Record {
            conversation: Some(ConversationRef {
                provider: "codex".into(),
                native_id: "expected".into(),
            }),
            draft: "Unsent".into(),
            ..Default::default()
        },
    );
    let mut action = ws.load_history(id).unwrap();
    let Action::LoadHistory { follow, .. } = &mut action else {
        panic!()
    };
    *follow = true;
    let out = p.command(action);
    let [Output::Send(request)] = &out[..] else {
        panic!()
    };
    apply(
        &mut ws,
        p.receive(json!({"id":request["id"],"result":{"thread":{
            "id":"other","turns":[{"id":"c1","status":"inProgress","items":[]}]
        }}})),
    );
    let session = ws.get(id).unwrap();
    assert!(matches!(session.history, naive_core::History::Failed(_)));
    assert!(session.turns.is_empty());
    assert_eq!(session.draft, "Unsent");
}

fn codex_with_server() -> (Workspace, Protocol, SessionId) {
    let mut ws = Workspace::default();
    let mut p = Protocol::default();
    let id = ws.open("/app".into());
    p.command(Action::Submit(server_turn(&mut ws, id, "one")));
    p.receive(json!({"id":1,"result":{"thread":{"id":"saved"}}}));
    apply(
        &mut ws,
        p.receive(json!({"id":2,"result":{"turn":{"id":"first"}}})),
    );
    apply(&mut ws, p.receive(server_turn_completed("first")));
    (ws, p, id)
}

fn server_turn_completed(id: &str) -> Value {
    json!({"method":"turn/completed","params":{
        "threadId":"saved","turn":{"id":id,"status":"completed"}
    }})
}

fn server_turn(ws: &mut Workspace, id: SessionId, revision: &str) -> naive_core::Submission {
    ws.set_draft(id, "test".into()).unwrap();
    let mut submission = ws.submit(id).unwrap();
    submission.integration = Some(Box::new(
        json!({"servers":{"docs":{"url":"https://example.com","revision":revision}}}),
    ));
    submission
}

fn closing_server(ws: &mut Workspace, p: &mut Protocol, id: SessionId) -> (RunId, u64) {
    use crate::process::Request;
    let submission = server_turn(ws, id, "two");
    let run = submission.run;
    let output = p.command(Action::Submit(submission));
    let [Output::Send(unsubscribe)] = &output[..] else {
        panic!("{output:?}")
    };
    assert_eq!(unsubscribe["method"], "thread/unsubscribe");
    assert_eq!(unsubscribe["params"]["threadId"], "saved");
    let output = p.receive(json!({"id":unsubscribe["id"],"result":{"status":"unsubscribed"}}));
    let [Output::Process(Request::Start(timer, _))] = &output[..] else {
        panic!("{output:?}")
    };
    (run, *timer)
}

#[test]
fn codex_interrupt_during_close_never_sends_the_prompt() {
    use crate::process::{Event, Exit, Request};
    let (mut ws, mut p, id) = codex_with_server();
    let (run, timer) = closing_server(&mut ws, &mut p, id);
    let out = p.command(Action::Interrupt(run));
    assert!(
        matches!(&out[..], [Output::Process(Request::Kill(t)), Output::Event(AgentEvent::Turn {
        change: Change::Finished(Outcome::Interrupted), ..
    })] if *t == timer)
    );
    assert!(
        p.receive(json!({"method":"thread/closed","params":{"threadId":"saved"}}))
            .is_empty()
    );
    assert!(
        p.0.process(timer, Event::Exited(Exit::default()))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn retiring_codex_finishes_a_revision_before_releasing_the_thread() {
    use crate::process::{Event, Exit, Request};
    let (mut ws, mut p, id) = codex_with_server();
    let (_, timer) = closing_server(&mut ws, &mut p, id);
    assert!(p.0.retire().unwrap().is_empty());
    let closed = |thread: &str| json!({"method":"thread/closed","params":{"threadId":thread}});
    assert!(p.receive(closed("other")).is_empty());
    let out = p.receive(closed("saved"));
    let [
        Output::Process(Request::Kill(t)),
        Output::Event(AgentEvent::Signal { .. }),
        Output::Send(resume),
    ] = &out[..]
    else {
        panic!("{out:?}")
    };
    assert_eq!(*t, timer);
    assert_eq!(resume["method"], "thread/resume");
    assert!(
        p.0.process(timer, Event::Exited(Exit::default()))
            .unwrap()
            .is_empty()
    );
    let out = p.receive(json!({"id":resume["id"],"result":{"thread":{"id":"saved"}}}));
    let [Output::Send(turn)] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(turn["method"], "turn/start");
    apply(
        &mut ws,
        p.receive(json!({"id":turn["id"],"result":{"turn":{"id":"second"}}})),
    );
    let out = p.receive(server_turn_completed("second"));
    assert!(
        matches!(&out[..], [Output::Send(req), Output::Event(AgentEvent::Turn {
        change: Change::Finished(Outcome::Completed), ..
    })] if req["method"] == "thread/unsubscribe" && req["params"]["threadId"] == "saved")
    );
}

#[test]
fn codex_resumes_a_revised_server_on_the_shared_connection() {
    use crate::process::{Event, Exit, Request};
    let (mut ws, mut p, id) = codex_with_server();
    for (turn_id, status) in [("second", "active"), ("third", "idle")] {
        let (_, timer) = closing_server(&mut ws, &mut p, id);
        let output = p.0.process(timer, Event::Exited(Exit::default())).unwrap();
        let [
            Output::Event(AgentEvent::Signal { data, .. }),
            Output::Send(resume),
        ] = &output[..]
        else {
            panic!("{output:?}")
        };
        assert_eq!(data, &json!({"kind":"mcp_connect","name":"docs"}));
        assert_eq!(resume["method"], "thread/resume");
        assert_eq!(resume["params"]["threadId"], "saved");
        assert_eq!(
            resume["params"]["config"]["mcp_servers.docs"],
            json!({"url":"https://example.com"})
        );
        let wait = p.receive(json!({"id":resume["id"],"error":{"code":-32600,
            "message":"thread saved is closing; retry thread/resume after the thread is closed"}}));
        let [Output::Process(Request::Start(timer, _))] = &wait[..] else {
            panic!("{wait:?}")
        };
        let retry = p.0.process(*timer, Event::Exited(Exit::default())).unwrap();
        let [Output::Send(request)] = &retry[..] else {
            panic!("{retry:?}")
        };
        assert_eq!(request["method"], "thread/resume");
        assert_eq!(request["params"], resume["params"]);
        let output = p.receive(
            json!({"id":request["id"],"result":{"thread":{"id":"saved","status":{"type":status}}}}),
        );
        let [Output::Send(turn)] = &output[..] else {
            panic!("{output:?}")
        };
        assert_eq!(turn["method"], "turn/start");
        apply(
            &mut ws,
            p.receive(json!({"id":turn["id"],"result":{"turn":{"id":turn_id}}})),
        );
        apply(&mut ws, p.receive(server_turn_completed(turn_id)));
    }
    let same = p.command(Action::Submit(server_turn(&mut ws, id, "two")));
    assert!(matches!(&same[..], [Output::Send(request)] if request["method"] == "turn/start"));
}
