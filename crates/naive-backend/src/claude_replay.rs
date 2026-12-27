//! Drive the Claude Code adapter with messages recorded from the real CLI.
use super::{
    Output, Protocol,
    replay::{TALL_PNG, WIDE_PNG},
};
use crate::{
    Provider,
    process::{Event, Exit, Request, Spec},
};
use naive_core::{
    Action, AgentEvent, ItemStatus, Outcome, Response, RunId, SessionId, Status, Workspace,
};
use serde_json::{Value, json};

const CONVERSATION: &str = "0f7dd6d8-1111-4222-8333-444455556666";

struct Agent {
    protocol: Protocol,
    workspace: Workspace,
    session: SessionId,
    process: u64,
    /// Everything sent to a process.
    sent: Vec<Value>,
    started: Vec<Spec>,
    killed: Vec<u64>,
    directories: Vec<String>,
}

impl Agent {
    fn new() -> Self {
        Self::with_suggestions(false)
    }

    fn with_suggestions(enabled: bool) -> Self {
        let protocol = Protocol::new(&Provider {
            name: "claude".into(),
            module: "naive.backends.claude".into(),
            path: String::new(),
            dirs: Vec::new(),
            flags: [("prompt_suggestions".into(), enabled)].into(),
        })
        .unwrap();
        assert!(protocol.ready() && protocol.command.is_none());
        let mut workspace = Workspace::default();
        let session = workspace.open("/app".into());
        Self {
            protocol,
            workspace,
            session,
            process: 0,
            sent: vec![],
            started: vec![],
            killed: vec![],
            directories: vec![],
        }
    }

    fn apply(&mut self, output: Vec<Output>) {
        for item in output {
            match item {
                Output::Event(AgentEvent::Directory { path, .. }) => self.directories.push(path),
                Output::Event(AgentEvent::Signal { data, .. }) if data["kind"] == "token_usage" => {
                }
                Output::Event(AgentEvent::Signal { data, .. }) => {
                    assert_eq!(data, json!({"kind":"mcp_connect","name":"docs"}))
                }
                Output::Event(event) => assert!(self.workspace.apply(event)),
                Output::Process(Request::Start(id, spec)) => {
                    self.process = id;
                    self.started.push(spec);
                }
                Output::Process(Request::Send(_, message)) => self.sent.push(message),
                Output::Process(Request::Kill(id)) => self.killed.push(id),
                other => panic!("{other:?}"),
            }
        }
    }

    fn act(&mut self, action: Action) {
        let output = self.protocol.command(action).unwrap();
        self.apply(output);
    }

    fn submit(&mut self, text: &str) -> RunId {
        self.workspace.set_draft(self.session, text.into());
        let submission = self.workspace.submit(self.session).unwrap();
        let run = submission.run;
        self.act(Action::Submit(submission));
        run
    }

    fn submit_with(&mut self, text: &str, integration: Value) {
        self.workspace.set_draft(self.session, text.into());
        let mut submission = self.workspace.submit(self.session).unwrap();
        submission.integration = Some(Box::new(integration));
        self.act(Action::Submit(submission));
    }

    fn receive(&mut self, mut message: Value) {
        message["session_id"] = CONVERSATION.into();
        let event = Event::Message(message);
        let output = self.protocol.process(self.process, event).unwrap();
        self.apply(output);
    }

    fn exit(&mut self, exit: Exit) {
        let output = self.protocol.process(self.process, Event::Exited(exit));
        self.apply(output.unwrap());
    }

    fn prompt(&self) -> String {
        let prompt = self.sent.iter().rfind(|m| m["type"] == "user").unwrap();
        prompt["uuid"].as_str().unwrap().into()
    }

    fn steer(&mut self, text: &str) -> String {
        self.workspace.set_draft(self.session, text.into());
        let action = self.workspace.steer(self.session, None, None).unwrap();
        self.act(action);
        assert_eq!(self.sent.last().unwrap()["message"]["content"], text);
        self.prompt()
    }

    fn begin(&mut self) {
        let uuid = self.prompt();
        self.receive(json!({"type":"command_lifecycle","command_uuid":uuid,"state":"queued"}));
        assert_eq!(self.turn().status, Status::Sending);
        self.receive(json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started"}));
        assert_eq!(self.turn().status, Status::Running);
    }

    fn assistant(&mut self, block: Value) {
        self.receive(json!({"type":"assistant","parent_tool_use_id":null,
            "message":{"id":"msg","content":[block]}}));
    }

    fn tool(&mut self, id: &str, name: &str, input: &Value) {
        self.assistant(json!({"type":"tool_use","id":id,"name":name,"input":input}));
    }

    fn output(&mut self, id: &str, text: &str, error: bool, detail: Value) {
        self.receive(
            json!({"type":"user","parent_tool_use_id":null,"tool_use_result":detail,
            "message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":id,"content":text,"is_error":error}]}}),
        );
    }

    fn ask(&mut self, id: &str, tool: &str, name: &str, input: &Value, extra: Value) {
        let mut request =
            json!({"subtype":"can_use_tool","tool_use_id":tool,"tool_name":name,"input":input});
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        self.receive(json!({"type":"control_request","request_id":id,"request":request}));
    }

    fn respond(&mut self, action: &str) {
        self.respond_with_text(action, None);
    }

    fn respond_with_text(&mut self, action: &str, text: Option<&str>) {
        let turn = self.turn();
        let response = Response {
            run: turn.id,
            request: turn.requests[0].id.clone(),
            action: action.into(),
            text: text.map(String::from),
        };
        let action = self.workspace.respond(response).unwrap();
        self.act(action);
    }

    fn finish(&mut self) {
        let uuid = self.prompt();
        self.receive(
            json!({"type":"result","subtype":"success","is_error":false,"result":"done",
            "terminal_reason":"completed","user_message_uuid":uuid}),
        );
    }

    fn turn(&self) -> &naive_core::Turn {
        self.workspace.get(self.session).unwrap().latest().unwrap()
    }

    fn outcome(&self) -> &Outcome {
        let Status::Finished(outcome) = &self.turn().status else {
            panic!("the turn is still running")
        };
        outcome
    }

    /// The decision in the last answer to the CLI.
    fn decision(&self) -> &Value {
        &self.sent.last().unwrap()["response"]["response"]
    }

    fn actions(&self) -> Vec<&str> {
        let actions = &self.turn().requests[0].actions;
        actions.iter().map(|a| a.id.as_str()).collect()
    }
}

fn pair<'a>(spec: &'a Spec, flag: &str) -> Option<&'a str> {
    let at = spec.argv.iter().position(|arg| arg == flag)?;
    spec.argv.get(at + 1).map(String::as_str)
}

#[test]
fn claude_suggestion_follows_the_result_once() {
    let mut agent = Agent::with_suggestions(true);
    let run = agent.submit("Review");
    assert_eq!(
        pair(&agent.started[0], "--prompt-suggestions"),
        Some("true")
    );
    agent.begin();
    let suggestion =
        json!({"type":"prompt_suggestion","session_id":CONVERSATION,"suggestion":"Fix it"});
    agent.receive(suggestion.clone());
    agent.finish();
    let out = agent
        .protocol
        .process(agent.process, Event::Message(suggestion.clone()))
        .unwrap();
    assert!(
        matches!(&out[..], [Output::Event(AgentEvent::Signal {run: id, data})]
        if *id == run && data == &json!({"kind":"prompt_suggestion","text":"Fix it"}))
    );
    agent.receive(suggestion);

    agent.receive(json!({"type":"system","subtype":"background_tasks_changed",
        "tasks":[{"task_id":"server"}]}));
    let next = agent
        .workspace
        .follow_up(agent.session, "Continue".into(), None)
        .unwrap();
    agent.act(Action::Submit(next));
    assert!(agent.killed.is_empty());
    agent.begin();
    agent.finish();
    agent.receive(json!({"type":"prompt_suggestion","suggestion":"Ignore this"}));
}

#[test]
fn temporary_activity_clears_before_the_turn_ends() {
    let mut agent = Agent::new();
    agent.submit("review");
    agent.begin();
    let compact = json!({"type":"system","subtype":"status","status":"compacting"});
    agent.receive(compact.clone());
    assert_eq!(agent.turn().activity.as_deref(), Some("compacting"));
    assert!(agent.turn().notice.is_none());
    agent.receive(json!({"type":"system","subtype":"status","status":null}));
    assert_eq!(agent.turn().activity, None);
    assert!(agent.turn().items.is_empty());
    agent.receive(compact);
    agent.receive(json!({"type":"system","subtype":"compact_boundary"}));
    assert_eq!(agent.turn().activity, None);
    assert_eq!(agent.turn().items.len(), 1);
    assert_eq!(agent.turn().items[0].info.kind, "compaction");

    agent.receive(json!({"type":"system","subtype":"api_retry","attempt":1,"max_retries":3}));
    agent.receive(json!({"type":"stream_event","event":{"type":"ping"}}));
    assert_eq!(agent.turn().activity.as_deref(), Some("retrying"));
    agent.receive(
        json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"msg"}}}),
    );
    assert_eq!(agent.turn().activity, None);
    assert!(agent.turn().notice.is_none());
    assert_eq!(agent.turn().status, Status::Running);

    agent.receive(json!({"type":"system","subtype":"api_retry","attempt":2,"max_retries":3}));
    agent.finish();
    assert_eq!(agent.turn().activity, None);
}

#[test]
fn thinking_is_separate_from_answers_and_skips_signatures_and_hidden_blocks() {
    let mut agent = Agent::new();
    agent.submit("review");
    agent.begin();
    let stream = |event: Value| json!({"type":"stream_event","event":event});
    agent.receive(stream(
        json!({"type":"message_start","message":{"id":"msg"}}),
    ));
    agent.receive(stream(
        json!({"type":"content_block_start","content_block":{"type":"thinking","thinking":""}}),
    ));
    agent.receive(stream(
        json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"draft"}}),
    ));
    agent.receive(stream(json!({"type":"content_block_delta","delta":{"type":"signature_delta","signature":"ignored"}})));
    let first = &agent.turn().items[0];
    assert_eq!(first.info.kind, "thinking");
    assert_eq!(first.info.status, ItemStatus::Running);
    assert_eq!(first.text, "draft");
    agent.receive(stream(json!({"type":"content_block_stop"})));
    agent.assistant(json!({"type":"thinking","thinking":"final","signature":"ignored"}));
    agent.assistant(json!({"type":"redacted_thinking","data":"ignored"}));
    agent.assistant(json!({"type":"thinking","thinking":""}));
    agent.receive(stream(json!({"type":"content_block_start","content_block":{"type":"thinking","thinking":"another"}})));
    agent.receive(stream(json!({"type":"content_block_stop"})));
    agent.finish();
    let items = &agent.turn().items;
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].text, "final");
    assert_eq!(items[0].info.status, ItemStatus::Completed);
    assert_eq!(items[1].text, "another");
    assert_eq!(items[1].info.status, ItemStatus::Completed);
    assert_eq!(items[2].info.kind, "message");
    assert_eq!(items[2].text, "done");
}

#[test]
fn a_turn_streams_text_and_tools_and_ignores_other_turns() {
    let mut agent = Agent::new();
    agent.submit("fix it");
    let spec = &agent.started[0];
    assert_eq!(spec.argv[0], "claude");
    assert_eq!(spec.cwd.as_deref(), Some("/app"));
    assert_eq!(pair(spec, "--permission-mode"), Some("manual"));
    assert_eq!(pair(spec, "--permission-prompt-tool"), Some("stdio"));
    assert_eq!(pair(spec, "--resume"), None);
    assert_eq!(pair(spec, "--model"), None);
    assert_eq!(agent.sent[0]["message"]["content"], "fix it");

    agent.assistant(json!({"type":"text","text":"from another turn"}));
    agent.receive(json!({"type":"result","is_error":false,"result":"from another turn"}));
    agent.begin();
    let conversation = agent
        .workspace
        .get(agent.session)
        .unwrap()
        .conversation
        .clone();
    assert_eq!(conversation.unwrap().native_id, CONVERSATION);

    let stream =
        |event: Value| json!({"type":"stream_event","parent_tool_use_id":null,"event":event});
    agent.receive(stream(
        json!({"type":"message_start","message":{"id":"msg"}}),
    ));
    for (index, words) in [["Loo", "king"], ["Rea", "dy"]].iter().enumerate() {
        agent.receive(stream(
            json!({"type":"content_block_start","index":index,"content_block":{"type":"text","text":""}}),
        ));
        for word in words {
            agent.receive(stream(
                json!({"type":"content_block_delta","index":index,"delta":{"type":"text_delta","text":word}}),
            ));
        }
        agent.assistant(json!({"type":"text","text":words.concat()}));
        agent.receive(stream(json!({"type":"content_block_stop","index":index})));
    }
    let texts: Vec<_> = agent
        .turn()
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.text.as_str()))
        .collect();
    assert_eq!(texts, [("msg:1", "Looking"), ("msg:2", "Ready")]);

    let command = json!({"command":"cargo test"});
    agent.tool("bash", "Bash", &command);
    agent.receive(json!({"type":"assistant","parent_tool_use_id":"bash",
        "message":{"id":"sub","content":[{"type":"text","text":"from a subagent"}]}}));
    agent.output("bash", "Exit code 101\n1 failed", true, json!("Error"));
    let item = &agent.turn().items[2];
    assert_eq!(
        (item.info.title.as_str(), item.info.status),
        ("Shell   cargo test", ItemStatus::Failed)
    );
    assert_eq!(item.info.data["exit_code"], 101);
    agent.tool("mcp", "mcp__linear__get_issue", &json!({"id":"NAI-1"}));
    assert_eq!(agent.turn().items[3].info.title, "linear · get_issue");
    agent.output("mcp", "found", false, Value::Null);
    let input = json!({"session_id":"0a-1","message":"Hi"});
    for (id, server) in [("send", "naive"), ("other", "linear")] {
        agent.tool(id, &format!("mcp__{server}__send_message"), &input);
        agent.output(id, r#"{"session_id":"0a-1"}"#, false, Value::Null);
    }
    let items = &agent.turn().items;
    assert_eq!(items[4].info.kind, "tool");
    assert_eq!(
        items[4].info.data["agent"],
        json!({"session":"0a-1","spawn":false})
    );
    assert_eq!(items[5].info.data.get("agent"), None);
    agent.finish();
    assert_eq!(agent.outcome(), &Outcome::Completed);
    assert_eq!(agent.turn().items.len(), 6);
}

#[test]
fn edits_show_their_diff_before_and_after_approval() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    let before: String = (1..=9).map(|n| format!("line {n}\n")).collect();
    std::fs::write(&path, before).unwrap();
    let mut agent = Agent::new();
    agent.submit("edit");
    agent.begin();
    let input = json!({"file_path":path,"old_string":"line 6","new_string":"six\nand a half"});
    agent.tool("edit", "Edit", &input);
    let item = &agent.turn().items[0];
    assert!(
        item.info.title.ends_with("notes.txt  +2 -1"),
        "{}",
        item.info.title
    );
    let diff = "@@ -3,7 +3,8 @@\n line 3\n line 4\n line 5\n-line 6\n+six\n+and a half\n line 7\n line 8\n line 9";
    assert_eq!(item.text, format!("{}\n{diff}", path.display()));

    let mode = json!([{"type":"setMode","mode":"acceptEdits","destination":"session"}]);
    agent.ask(
        "ask",
        "edit",
        "Edit",
        &input,
        json!({"permission_suggestions":mode}),
    );
    assert_eq!(agent.turn().requests[0].data, json!({"item":"edit"}));
    assert_eq!(agent.actions(), ["approve", "approve_session", "decline"]);
    agent.respond("approve_session");
    assert_eq!(agent.decision()["behavior"], "allow");
    assert_eq!(agent.decision()["updatedInput"], input);
    assert_eq!(agent.decision()["updatedPermissions"], mode);
    agent.output("edit", "updated", false, json!({"filePath":path,"structuredPatch":[
        {"oldStart":6,"oldLines":1,"newStart":6,"newLines":2,"lines":["-line 6","+six","+and a half"]}]}));
    assert!(
        agent.turn().items[0]
            .text
            .contains("@@ -6,1 +6,2 @@\n-line 6")
    );
    assert_eq!(agent.turn().items[0].info.status, ItemStatus::Completed);

    let input = json!({"file_path":dir.path().join("new.txt"),"content":"a\nb\n"});
    agent.tool("write", "Write", &input);
    assert!(agent.turn().items[1].info.title.starts_with("Create  "));
    agent.ask("ask2", "write", "Write", &input, json!({}));
    assert_eq!(agent.actions(), ["approve", "decline"]);
    agent.respond("decline");
    assert_eq!(agent.decision()["behavior"], "deny");
    let message = agent.decision()["message"].as_str().unwrap().to_owned();
    agent.output("write", &message, true, Value::Null);
    let item = &agent.turn().items[1];
    assert_eq!(item.info.status, ItemStatus::Declined);
    assert!(item.text.ends_with("@@ -0,0 +1,2 @@\n+a\n+b"));
}

#[test]
fn a_session_approval_never_widens_beyond_the_command() {
    let mut agent = Agent::new();
    agent.submit("touch");
    agent.begin();
    let input = json!({"command":"touch x"});
    agent.ask(
        "ask",
        "bash",
        "Bash",
        &input,
        json!({"permission_suggestions":[
        {"type":"addRules","behavior":"allow","destination":"localSettings",
         "rules":[{"toolName":"Bash","ruleContent":"touch x"}]},
        {"type":"setMode","mode":"acceptEdits","destination":"session"}]}),
    );
    assert_eq!(agent.turn().requests[0].description, "touch x");
    agent.respond("approve_session");
    let updates = agent.decision()["updatedPermissions"].as_array().unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        (&updates[0]["type"], &updates[0]["destination"]),
        (&json!("addRules"), &json!("session"))
    );

    agent.ask("gone", "bash", "Bash", &input, json!({}));
    agent.receive(json!({"type":"control_cancel_request","request_id":"gone"}));
    assert!(agent.turn().requests.is_empty());
    agent.finish();
    agent.ask("late", "bash", "Bash", &input, json!({}));
    assert_eq!(agent.decision()["behavior"], "deny");
    agent.receive(
        json!({"type":"control_request","request_id":"x","request":{"subtype":"unknown"}}),
    );
    assert_eq!(agent.sent.last().unwrap()["response"]["subtype"], "error");
}

#[test]
fn questions_and_plans_become_requests() {
    let mut agent = Agent::new();
    agent.submit("ask me");
    agent.begin();
    let input = json!({"questions":[
        {"question":"Indent?","options":[{"label":"Tabs","description":"Wide"},{"label":"Spaces"}]},
        {"question":"Which?","options":[{"label":"a"},{"label":"b"}]},
        {"question":"Where?"}]});
    agent.ask("ask", "tool", "AskUserQuestion", &input, json!({}));
    let request = &agent.turn().requests[0];
    assert_eq!(request.title, "Indent?");
    assert_eq!(request.data["questions"][0]["options"][0]["detail"], "Wide");
    assert_eq!(request.data["questions"][2]["write"], true);
    assert_eq!(agent.actions(), ["submit", "decline"]);
    agent.respond_with_text("submit", Some(r#"[2,"Both","São Paulo"]"#));
    assert_eq!(
        agent.decision()["updatedInput"]["answers"],
        json!({"Indent?":"Spaces","Which?":"Both","Where?":"São Paulo"})
    );
    assert!(agent.turn().requests.is_empty());

    let plan = json!({"plan":"# Plan\n\nDo it."});
    agent.tool("plan", "ExitPlanMode", &json!({}));
    agent.ask("plan", "plan", "ExitPlanMode", &plan, json!({}));
    assert_eq!(agent.turn().items[0].text, "# Plan\n\nDo it.");
    assert_eq!(agent.turn().items[0].info.kind, "message");
    agent.respond("approve");
    assert_eq!(agent.decision()["updatedPermissions"][0]["mode"], "default");
    agent.finish();
    agent.submit("next");
    assert_eq!(
        agent.sent.last().unwrap()["request"]["subtype"],
        "set_permission_mode"
    );
}

#[test]
fn interruptions_work_at_any_point_of_a_turn() {
    let mut agent = Agent::new();
    let run = agent.submit("one");
    agent.act(Action::Interrupt(run));
    let request = &agent.sent.last().unwrap()["request"];
    assert_eq!(
        request,
        &json!({"subtype":"interrupt","cancel_queued":true})
    );
    let uuid = agent.prompt();
    agent.receive(json!({"type":"command_lifecycle","command_uuid":uuid,"state":"cancelled"}));
    assert_eq!(agent.outcome(), &Outcome::Interrupted);

    let run = agent.submit("two");
    assert_eq!(
        agent.started.len(),
        1,
        "the process waits for the next prompt"
    );
    agent.begin();
    agent.tool("bash", "Bash", &json!({"command":"sleep 30"}));
    agent.act(Action::Interrupt(run));
    agent.output(
        "bash",
        "The user doesn't want to proceed with this tool use. STOP",
        true,
        Value::Null,
    );
    let uuid = agent.prompt();
    agent.receive(
        json!({"type":"result","subtype":"error_during_execution","is_error":true,
        "errors":["[ede_diagnostic]"],"terminal_reason":"aborted_tools","user_message_uuid":uuid}),
    );
    assert_eq!(agent.outcome(), &Outcome::Interrupted);
    assert_eq!(agent.turn().items[0].info.status, ItemStatus::Interrupted);
}

#[test]
fn new_options_apply_before_the_prompt_or_fail_the_turn() {
    let mut agent = Agent::new();
    let session = agent.session;
    agent.submit("one");
    agent.begin();
    agent.finish();

    let set = |agent: &mut Agent, option: &str, value: &str| {
        agent
            .workspace
            .set_option(session, option.into(), value.into());
    };
    set(&mut agent, "permissions", "workspace");
    let count = agent.sent.len();
    agent.submit("two");
    assert_eq!(
        agent.sent.len(),
        count + 1,
        "the prompt waits for the new mode"
    );
    let id = agent.sent[count]["request_id"].clone();
    assert_eq!(agent.sent[count]["request"]["mode"], "acceptEdits");
    agent.receive(json!({"type":"control_response","response":{"subtype":"error","request_id":id,"error":"Not allowed"}}));
    assert_eq!(agent.outcome(), &Outcome::Failed("Not allowed".into()));
    agent.submit("two");
    let id = agent.sent.last().unwrap()["request_id"].clone();
    agent.receive(
        json!({"type":"control_response","response":{"subtype":"success","request_id":id}}),
    );
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "two");
    agent.begin();
    agent.finish();

    set(&mut agent, "permissions", "full");
    set(&mut agent, "model", "haiku");
    set(&mut agent, "reasoning", "low");
    let count = agent.sent.len();
    agent.submit("three");
    assert_eq!((agent.killed.len(), agent.sent.len()), (1, count));
    agent.exit(Exit::default());
    let spec = agent.started.last().unwrap();
    assert_eq!(pair(spec, "--resume"), Some(CONVERSATION));
    assert_eq!(pair(spec, "--model"), Some("haiku"));
    assert_eq!(pair(spec, "--effort"), Some("low"));
    assert_eq!(pair(spec, "--permission-mode"), Some("bypassPermissions"));
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "three");
    agent.begin();
    agent.finish();

    set(&mut agent, "permissions", "everything");
    agent.submit("four");
    assert!(matches!(agent.outcome(), Outcome::Failed(reason) if reason.contains("everything")));
}

#[test]
fn worktrees_move_the_session_but_shell_directories_do_not() {
    let mut agent = Agent::new();
    let init =
        |cwd: &str| json!({"type":"system","subtype":"init","cwd":cwd,"permissionMode":"default"});
    agent.submit("one");
    agent.begin();
    agent.receive(init("/app"));
    agent.finish();
    agent.submit("two");
    agent.begin();
    agent.receive(init("/app/web"));
    assert!(agent.directories.is_empty());

    agent.tool("enter", "EnterWorktree", &json!({"name":"fix"}));
    agent.output(
        "enter",
        "Created",
        false,
        json!({"worktreePath":"/trees/fix","message":"Created"}),
    );
    assert_eq!(agent.directories, ["/trees/fix"]);
    agent.finish();
    agent.workspace.relocate(agent.session, "/trees/fix".into());
    agent.submit("three");
    assert!(agent.killed.is_empty());
    agent.begin();
    agent.tool("exit", "ExitWorktree", &json!({"action":"keep"}));
    agent.output(
        "exit",
        "Exited",
        false,
        json!({"worktreePath":"/trees/fix","originalCwd":"/app","restoredCwd":"/app"}),
    );
    assert_eq!(agent.directories, ["/trees/fix", "/app"]);
    agent.finish();
    agent.workspace.relocate(agent.session, "/app".into());

    agent.workspace.relocate(agent.session, "/trees/own".into());
    agent.submit("four");
    assert_eq!(agent.killed.len(), 1);
    agent.exit(Exit::default());
    let spec = agent.started.last().unwrap();
    assert_eq!(spec.cwd.as_deref(), Some("/trees/own"));
    assert_eq!(pair(spec, "--resume"), Some(CONVERSATION));
    agent.begin();
    agent.receive(init("/trees/other"));
    assert_eq!(agent.directories.last().unwrap(), "/trees/other");
}

#[test]
fn failures_explain_themselves_and_the_next_prompt_starts_again() {
    let mut agent = Agent::new();
    agent.submit("one");
    agent.receive(
        json!({"type":"result","subtype":"error_during_execution","is_error":true,
        "errors":["No conversation found"]}),
    );
    agent.exit(Exit {
        code: Some(1),
        stderr: "noise".into(),
        error: None,
    });
    assert_eq!(
        agent.outcome(),
        &Outcome::Failed("No conversation found".into())
    );

    agent.submit("two");
    agent.exit(Exit {
        error: Some("claude · not found".into()),
        ..Default::default()
    });
    assert_eq!(
        agent.outcome(),
        &Outcome::Failed("claude · not found".into())
    );

    agent.submit("three");
    agent.begin();
    let uuid = agent.prompt();
    agent.receive(
        json!({"type":"assistant","error":"model_not_found","parent_tool_use_id":null,
        "message":{"id":"x","content":[{"type":"text","text":"Unknown model"}]}}),
    );
    agent.receive(
        json!({"type":"result","subtype":"success","is_error":true,"result":"Unknown model",
        "terminal_reason":"api_error","user_message_uuid":uuid}),
    );
    assert_eq!(agent.outcome(), &Outcome::Failed("Unknown model".into()));
    assert!(agent.turn().items.is_empty(), "the error appears once");
    assert_eq!(agent.started.len(), 3);
}

#[test]
fn claude_counts_final_message_usage_without_cache_hits() {
    let mut agent = Agent::new();
    let run = agent.submit("Review");
    agent.begin();
    for id in ["a", "b"] {
        agent.receive(
            json!({"type":"stream_event","event":{"type":"message_start","message":{"id":id}}}),
        );
        for output in [3, 8] {
            agent.receive(
                json!({"type":"stream_event","event":{"type":"message_delta",
                "usage":{"input_tokens":2,"cache_creation_input_tokens":30,
                "cache_read_input_tokens":60,"output_tokens":output}}}),
            );
        }
    }
    let message = json!({"type":"result","is_error":false,"user_message_uuid":agent.prompt()});
    let out = agent
        .protocol
        .process(agent.process, Event::Message(message))
        .unwrap();
    assert!(out.iter().any(
        |event| matches!(event, Output::Event(AgentEvent::Signal {run: id, data})
        if *id == run && data == &json!({"kind":"token_usage","tokens":80}))
    ));
}

#[test]
fn context_use_combines_the_window_of_the_model_with_the_last_message() {
    let mut agent = Agent::new();
    let context = |agent: &Agent| {
        let session = agent.workspace.get(agent.session).unwrap();
        session.context.map(|c| (c.used, c.limit))
    };
    let usage = |agent: &mut Agent, parent: Value, cached: u64| {
        agent.receive(json!({"type":"stream_event","parent_tool_use_id":parent,"event":{
            "type":"message_delta","delta":{},"usage":{"input_tokens":2,"cache_creation_input_tokens":30,
            "cache_read_input_tokens":cached,"output_tokens":8}}}));
    };
    let asked = |agent: &Agent| {
        let asks = |m: &&Value| m["request"]["subtype"] == "get_context_usage";
        agent.sent.iter().filter(asks).cloned().collect::<Vec<_>>()
    };
    agent.submit("one");
    agent.begin();
    usage(&mut agent, Value::Null, 60);
    assert_eq!(context(&agent), None);
    let request = asked(&agent).remove(0);
    agent.receive(
        json!({"type":"control_response","response":{"subtype":"success",
        "request_id":request["request_id"],"response":{"totalTokens":5,"maxTokens":200}}}),
    );
    assert_eq!(context(&agent), Some((100, 200)));
    usage(&mut agent, "task".into(), 1000);
    assert_eq!(context(&agent), Some((100, 200)));
    agent.finish();
    agent.submit("two");
    agent.begin();
    usage(&mut agent, Value::Null, 80);
    assert_eq!(context(&agent), Some((120, 200)));
    assert_eq!(asked(&agent).len(), 1);
    agent.receive(json!({"type":"stream_event","parent_tool_use_id":null,"event":{
        "type":"message_delta","delta":{},"usage":{"input_tokens":290,"output_tokens":9,"iterations":[
            {"type":"message","input_tokens":140,"output_tokens":4},
            {"type":"advisor_message","input_tokens":140,"output_tokens":4},
            {"type":"message","input_tokens":150,"output_tokens":5}]}}}));
    assert_eq!(context(&agent), Some((155, 200)));
    agent.receive(json!({"type":"system","subtype":"compact_boundary",
        "compact_metadata":{"trigger":"auto","pre_tokens":155,"post_tokens":20}}));
    assert_eq!(context(&agent), Some((20, 200)));
    agent.receive(
        json!({"type":"stream_event","parent_tool_use_id":null,"event":{
        "type":"message_delta","delta":{},"usage":{"input_tokens":0,"output_tokens":0}}}),
    );
    assert_eq!(context(&agent), Some((20, 200)));
    agent.finish();
}

#[test]
fn background_work_lasts_until_claude_answers_its_last_task() {
    let mut agent = Agent::new();
    let count = |agent: &Agent| agent.workspace.get(agent.session).unwrap().background();
    let tasks = |agent: &mut Agent, ids: &[&str]| {
        let tasks: Vec<_> = ids.iter().map(|id| json!({"task_id":id})).collect();
        agent.receive(json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks}));
    };
    let notify = |agent: &mut Agent, id: &str| {
        agent.receive(json!({"type":"system","subtype":"task_notification",
            "task_id":id,"status":"completed"}));
    };
    let answer = |agent: &mut Agent| {
        agent.receive(json!({"type":"system","subtype":"init"}));
        agent.assistant(json!({"type":"text","text":"checked"}));
        agent.receive(json!({"type":"result","subtype":"success","is_error":false,
            "result":"checked","origin":{"kind":"task-notification"}}));
    };

    agent.submit("review");
    agent.begin();
    tasks(&mut agent, &["a", "b"]);
    agent.finish();
    assert_eq!(agent.outcome(), &Outcome::Completed);
    assert_eq!(count(&agent), 2);

    notify(&mut agent, "a");
    tasks(&mut agent, &["b"]);
    answer(&mut agent);
    assert_eq!(count(&agent), 1);
    notify(&mut agent, "b");
    tasks(&mut agent, &[]);
    assert_eq!(count(&agent), 1);
    answer(&mut agent);
    assert_eq!(count(&agent), 0);

    agent.submit("serve");
    agent.begin();
    tasks(&mut agent, &["server"]);
    agent.finish();
    assert_eq!(count(&agent), 1);
    agent.submit("test");
    assert_eq!(count(&agent), 0);
    agent.begin();
    tasks(&mut agent, &["server", "test"]);
    agent.finish();
    assert_eq!(count(&agent), 1);
    agent.exit(Exit::default());
    assert_eq!(count(&agent), 0);
}

#[test]
fn only_a_few_idle_conversations_keep_their_process() {
    let mut agent = Agent::new();
    let mut closed = vec![];
    for n in 0..6 {
        agent.session = agent.workspace.create(format!("/{n}").into());
        agent.workspace.set_draft(agent.session, "hi".into());
        let submission = agent.workspace.submit(agent.session).unwrap();
        agent.act(Action::Submit(submission));
        let uuid = agent.prompt();
        let message = |mut message: Value| {
            message["session_id"] = format!("session-{n}").into();
            Event::Message(message)
        };
        let begin =
            message(json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started"}));
        let output = agent.protocol.process(agent.process, begin).unwrap();
        agent.apply(output);
        if n == 0 {
            let tasks =
                message(json!({"type":"system","subtype":"background_tasks_changed","tasks":[{}]}));
            let output = agent.protocol.process(agent.process, tasks).unwrap();
            agent.apply(output);
        }
        let end = message(
            json!({"type":"result","is_error":false,"result":"ok","user_message_uuid":uuid}),
        );
        for item in agent.protocol.process(agent.process, end).unwrap() {
            match item {
                Output::Process(Request::Close(id)) => closed.push(id),
                Output::Event(event) => {
                    assert!(agent.workspace.apply(event))
                }
                other => panic!("{other:?}"),
            }
        }
    }
    assert_eq!(closed, [2]);
}

#[test]
fn steer_during_a_tool_call_is_absorbed_by_the_running_prompt() {
    let mut agent = Agent::new();
    assert!(agent.protocol.capabilities.steer);
    let run = agent.submit("read");
    let original = agent.prompt();
    agent.begin();
    agent.tool("read", "Read", &json!({"file_path":"/app/notes"}));
    let id = agent.steer("summarize");
    assert_ne!(id, original);
    assert_eq!(agent.started.len(), 1);
    agent.receive(json!({"type":"command_lifecycle","command_uuid":id,"state":"queued"}));
    agent.receive(json!({"type":"user","uuid":original,"isReplay":true}));
    assert!(agent.workspace.get(agent.session).unwrap().draft.is_empty());
    assert_eq!(agent.turn().items[1].text, "summarize");
    assert_eq!(agent.turn().items[1].info.status, ItemStatus::Running);
    agent.output("read", "notes", false, Value::Null);
    agent.receive(json!({"type":"user","uuid":id,"isReplay":true}));
    agent.receive(json!({"type":"command_lifecycle","command_uuid":id,"state":"started"}));
    assert_eq!(agent.turn().items[1].info.status, ItemStatus::Completed);
    agent.assistant(json!({"type":"text","text":"summary"}));
    agent.receive(json!({"type":"result","user_message_uuid":original,"is_error":false}));
    assert_eq!(agent.outcome(), &Outcome::Completed);
    assert_eq!(agent.turn().id, run);
    assert_eq!(agent.turn().items.len(), 3);
    assert_eq!(agent.turn().items[1].text, "summarize");
    assert_eq!(agent.turn().items[2].text, "summary");
}

#[test]
fn queued_steer_can_start_after_the_first_result() {
    let mut agent = Agent::new();
    agent.submit("one");
    agent.begin();
    let original = agent.prompt();
    agent.assistant(json!({"type":"text","text":"first"}));
    let id = agent.steer("two");
    agent.receive(json!({"type":"result","user_message_uuid":original,"is_error":false}));
    assert_eq!(agent.turn().status, Status::Running);
    agent.receive(json!({"type":"command_lifecycle","command_uuid":id,"state":"started"}));
    agent.receive(json!({"type":"user","uuid":id,"isReplay":true}));
    agent.receive(json!({"type":"result","user_message_uuid":original,"is_error":false}));
    assert_eq!(agent.turn().status, Status::Running);
    agent.finish();
    assert_eq!(agent.outcome(), &Outcome::Completed);
    assert_eq!(agent.turn().items[1].text, "two");
    assert_eq!(agent.turn().items[2].text, "done");
}

#[test]
fn cancelled_steer_preserves_the_draft_and_releases_the_previous_result() {
    let mut agent = Agent::new();
    agent.submit("one");
    agent.begin();
    let original = agent.prompt();
    let id = agent.steer("two");
    agent.receive(json!({"type":"result","user_message_uuid":original,"is_error":false}));
    agent.receive(json!({"type":"command_lifecycle","command_uuid":id,"state":"cancelled"}));
    assert_eq!(agent.outcome(), &Outcome::Completed);
    assert_eq!(agent.workspace.get(agent.session).unwrap().draft, "two");
}

#[test]
fn claude_reopens_a_cached_conversation_with_new_instructions() {
    let mut a = Agent::new();
    a.submit("before");
    a.begin();
    a.finish();
    let mut next = a
        .workspace
        .follow_up(a.session, "after".into(), None)
        .unwrap();
    next.integration = Some(Box::new(json!({"refresh":true,"instructions":"New rules"})));
    a.act(Action::Submit(next));
    assert_eq!(a.killed.len(), 1);
    assert_eq!(pair(&a.started[1], "--resume"), Some(CONVERSATION));
    assert_eq!(
        pair(&a.started[1], "--append-system-prompt"),
        Some("New rules")
    );
}

#[test]
fn claude_mcp_credentials_stay_out_of_the_command_line() {
    let mut a = Agent::new();
    a.workspace.set_draft(a.session, "work".into()).unwrap();
    let mut submission = a.workspace.submit(a.session).unwrap();
    submission.integration = Some(Box::new(json!({
        "server":{"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":"secret-token","NAIVE_MCP_SOCKET":"/tmp/test"}},
        "instructions":"Session rules"
    })));
    a.act(Action::Submit(submission));
    let launch = &a.started[0];
    assert_eq!(
        pair(launch, "--append-system-prompt"),
        Some("Session rules")
    );
    let config: Value = serde_json::from_str(pair(launch, "--mcp-config").unwrap()).unwrap();
    assert_eq!(config["mcpServers"]["naive"]["args"], json!(["mcp"]));
    assert_eq!(
        config["mcpServers"]["naive"]["env"]["NAIVE_MCP_TOKEN"],
        "${NAIVE_MCP_TOKEN}"
    );
    assert_eq!(launch.env["NAIVE_MCP_TOKEN"], "secret-token");
    assert!(!launch.argv.join(" ").contains("secret-token"));
    assert!(pair(launch, "--strict-mcp-config").is_none());
}

#[test]
fn claude_receives_shared_servers_without_their_private_values_in_the_command_line() {
    let mut a = Agent::new();
    a.workspace.set_draft(a.session, "work".into()).unwrap();
    let mut submission = a.workspace.submit(a.session).unwrap();
    submission.integration = Some(Box::new(json!({"servers":{
        "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer header-secret"}},
        "db":{"command":"db-mcp","args":["--read-only"],"env":{"USER":"app","DATABASE_URL":"env-secret"}},
        "bare":{"command":"server"},
    }})));
    a.act(Action::Submit(submission));
    let launch = &a.started[0];
    let config: Value = serde_json::from_str(pair(launch, "--mcp-config").unwrap()).unwrap();
    assert_eq!(
        config,
        json!({"mcpServers":{
            "bare":{"command":"server"},
            "db":{"command":"db-mcp","args":["--read-only"],
                "env":{"DATABASE_URL":"${NAIVE_MCP_VALUE_1}","USER":"${NAIVE_MCP_VALUE_2}"}},
            "docs":{"type":"http","url":"https://example.com/mcp",
                "headers":{"Authorization":"${NAIVE_MCP_VALUE_3}"}},
        }})
    );
    assert_eq!(launch.env["NAIVE_MCP_VALUE_1"], "env-secret");
    assert_eq!(launch.env["NAIVE_MCP_VALUE_2"], "app");
    assert_eq!(launch.env["NAIVE_MCP_VALUE_3"], "Bearer header-secret");
    assert!(!launch.argv.join(" ").contains("secret"));
    assert!(pair(launch, "--append-system-prompt").is_none());
}

/// The servers and private values that a process of Claude started with.
fn servers(spec: &Spec) -> (Value, Vec<&str>) {
    let mut config: Value = serde_json::from_str(pair(spec, "--mcp-config").unwrap()).unwrap();
    let values = spec.env.values().map(String::as_str).collect();
    (config["mcpServers"].take(), values)
}

#[test]
fn every_restart_of_claude_uses_the_latest_servers() {
    let docs = |version: &str| {
        json!({"servers":{"docs":{"url":format!("https://example.com/{version}"),
            "headers":{"Authorization":format!("Bearer {version}")}}}})
    };
    let expected = |version: &str| {
        json!({"docs":{"type":"http","url":format!("https://example.com/{version}"),
            "headers":{"Authorization":"${NAIVE_MCP_VALUE_1}"}}})
    };
    let mut agent = Agent::new();
    let session = agent.session;
    let mut first = docs("v1");
    first["servers"]["removed"] = json!({"command":"old","env":{"KEY":"old-key"}});
    agent.submit_with("one", first);
    agent.begin();
    agent.finish();

    agent.submit_with("two", docs("v2"));
    assert_eq!((agent.started.len(), agent.killed.len()), (1, 0));
    agent.begin();
    agent.finish();

    agent
        .workspace
        .set_option(session, "model".into(), "haiku".into());
    agent.submit_with("three", docs("v3"));
    agent.exit(Exit::default());
    assert_eq!(
        servers(&agent.started[1]),
        (expected("v3"), vec!["Bearer v3"])
    );
    agent.begin();
    agent.finish();

    agent.workspace.relocate(session, "/trees/own".into());
    agent.submit_with("four", docs("v4"));
    agent.exit(Exit::default());
    assert_eq!(
        servers(&agent.started[2]),
        (expected("v4"), vec!["Bearer v4"])
    );
    agent.begin();
    agent.finish();

    agent.exit(Exit::default());
    agent.submit_with("five", docs("v5"));
    assert_eq!(
        servers(&agent.started[3]),
        (expected("v5"), vec!["Bearer v5"])
    );
    agent.begin();
    agent.finish();

    agent.exit(Exit::default());
    agent.submit("six");
    assert!(pair(&agent.started[4], "--mcp-config").is_none());
    assert!(agent.started[4].env.is_empty());
}

#[test]
fn claude_diagnostics_hide_the_private_values_of_the_servers() {
    let mut agent = Agent::new();
    let integration = |key: &str| {
        json!({
            "server":{"command":"/bin/naive","args":["mcp"],"env":{"NAIVE_MCP_TOKEN":"naive-token"}},
            "servers":{
                "docs":{"url":"https://example.com/mcp","headers":{"Authorization":format!("Bearer {key}")}},
                "db":{"command":"db-mcp","env":{"DATABASE_URL":"postgres://app:pw@db","PORT":"80"}},
            },
        })
    };
    agent.submit_with("one", integration("first-key"));
    agent.exit(Exit {
        code: Some(1),
        stderr:
            "docs refused Bearer first-key (first-key) · naive-token · postgres://app:pw@db · 80\n"
                .into(),
        error: None,
    });
    assert_eq!(
        agent.outcome(),
        &Outcome::Failed("docs refused [private] ([private]) · [private] · [private] · 80".into())
    );

    agent.submit_with("two", integration("first-key"));
    agent.begin();
    agent.finish();
    agent.submit_with("three", integration("second-key"));
    agent.begin();
    let uuid = agent.prompt();
    agent.receive(
        json!({"type":"result","subtype":"success","is_error":true,
            "result":"401 for first-key and second-key","terminal_reason":"api_error","user_message_uuid":uuid}),
    );
    assert_eq!(
        agent.outcome(),
        &Outcome::Failed("401 for [private] and [private]".into())
    );
}

/// What a failed start shows when its error repeats `message`.
fn shown(values: &[&str], message: &str) -> String {
    let mut agent = Agent::new();
    let env: serde_json::Map<_, _> = values
        .iter()
        .enumerate()
        .map(|(i, value)| (format!("VALUE_{i}"), json!(value)))
        .collect();
    agent.submit_with("one", json!({"servers":{"db":{"command":"db","env":env}}}));
    agent.exit(Exit {
        code: Some(1),
        stderr: message.into(),
        error: None,
    });
    let Outcome::Failed(reason) = agent.outcome() else {
        panic!("expected a failure")
    };
    reason.clone()
}

#[test]
fn private_values_are_hidden_in_the_forms_that_errors_use() {
    for (value, quoted) in [
        (r"C:\docs\key", r#"{"env":"C:\\docs\\key"}"#),
        ("a\"bcdefgh", r#"{"env":"a\"bcdefgh"}"#),
        ("line\nbreak-key", r#"{"env":"line\nbreak-key"}"#),
    ] {
        assert_eq!(
            shown(&[value], &format!("bad {value} end")),
            "bad [private] end"
        );
        assert_eq!(shown(&[value], quoted), r#"{"env":"[private]"}"#);
    }
    for text in ["a+b/c=def", "a%2Bb%2Fc%3Ddef", "a%2bb%2fc%3ddef"] {
        assert_eq!(shown(&["a+b/c=def"], text), "[private]");
    }
    let nested = ["synthetic-key", "https://synthetic-key@example.com"];
    assert_eq!(
        shown(
            &nested,
            "https://synthetic-key@example.com and synthetic-key"
        ),
        "[private] and [private]"
    );
}

#[test]
fn hiding_leaves_ordinary_text_alone() {
    let text = "latest testing of production_v2 and reproductions at 8080 in contraseñas";
    assert_eq!(
        shown(&["test", "8080", "production", "contraseña"], text),
        text
    );
    assert_eq!(
        shown(&["production"], "production, (production) production"),
        "[private], ([private]) [private]"
    );
    assert_eq!(shown(&["1234567"], "1234567"), "1234567");
    assert_eq!(shown(&["12345678"], "=12345678;"), "=[private];");
}

#[test]
fn read_keeps_image_positions_and_text() {
    let mut agent = Agent::new();
    agent.submit("inspect");
    agent.begin();
    agent.tool("read", "Read", &json!({"file_path":"/app/sample.png"}));
    let image = |data: &str| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}});
    let first = image(TALL_PNG);
    let second = image(WIDE_PNG);
    agent.receive(
        json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"read","content":[
            image("!"),first,{"type":"text","text":"caption"},second,first]}]}}),
    );
    let item = &agent.turn().items[0];
    let data = &item.info.data;
    assert_eq!(data["thumbnail_index"], 2);
    assert_eq!(data["thumbnail"]["height"], 2);
    assert_eq!(data["images"][0]["index"], 4);
    assert_eq!(data["images"][0]["thumbnail"]["width"], 2);
    assert_eq!(data["images"][1]["index"], 5);
    assert_eq!(data["images"][1]["thumbnail"], data["thumbnail"]);
    assert_eq!(item.text, "[Image]\n[Image]\ncaption\n[Image]\n[Image]");
}

#[test]
fn claude_reconnects_a_revised_server_before_sending_the_prompt() {
    let mut agent = Agent::new();
    let docs =
        |revision| json!({"servers":{"docs":{"url":"http://127.0.0.1:9","revision":revision}}});
    agent.submit_with("one", docs("a"));
    agent.begin();
    agent.finish();
    agent.submit_with("two", docs("b"));
    let req = agent.sent.last().unwrap();
    assert_eq!(
        req["request"],
        json!({"subtype":"mcp_reconnect","serverName":"docs"})
    );
    agent.receive(json!({"type":"control_response","response":{"subtype":"success","request_id":req["request_id"]}}));
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "two");
    agent.begin();
    agent.finish();
    agent.submit_with("three", docs("b"));
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "three");
    assert_eq!(agent.started.len(), 1);
    agent.begin();
    agent.finish();

    agent.submit_with("four", docs("c"));
    let request = agent.sent.last().unwrap()["request_id"].clone();
    agent.receive(json!({"type":"control_response","response":{
        "subtype":"error","request_id":request,"error":"Unknown control"
    }}));
    assert_eq!(agent.killed.len(), 1);
    agent.exit(Exit::default());
    assert_eq!(pair(&agent.started[1], "--resume"), Some(CONVERSATION));
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "four");
}

fn reconnecting() -> (Agent, Value) {
    let mut agent = Agent::new();
    let docs =
        |revision| json!({"servers":{"docs":{"url":"http://127.0.0.1:9","revision":revision}}});
    agent.submit_with("one", docs("a"));
    agent.begin();
    agent.finish();
    agent.submit_with("two", docs("b"));
    let request = agent.sent.last().unwrap()["request_id"].clone();
    (agent, request)
}

#[test]
fn claude_keeps_working_when_a_server_refuses_reconnection() {
    let (mut agent, request) = reconnecting();
    agent.receive(json!({"type":"control_response","response":{
        "subtype":"error","request_id":request,"error":"Failed to reconnect docs: 503"
    }}));
    assert!(agent.killed.is_empty());
    assert_eq!(agent.sent.last().unwrap()["message"]["content"], "two");
}

#[test]
fn claude_can_interrupt_a_pending_reconnect() {
    let (mut agent, request) = reconnecting();
    agent.act(Action::Interrupt(agent.turn().id));
    assert_eq!(agent.outcome(), &Outcome::Interrupted);
    let count = agent.sent.len();
    agent.receive(json!({"type":"control_response","response":{
        "subtype":"success","request_id":request
    }}));
    assert_eq!(count, agent.sent.len());
    assert!(agent.killed.is_empty());
}

#[test]
fn claude_reconfirms_permissions_after_interrupting_an_unsent_prompt() {
    let mut agent = Agent::new();
    agent.submit("one");
    agent.begin();
    agent.finish();
    let session = agent.session;
    agent
        .workspace
        .set_option(session, "permissions".into(), "workspace".into());
    let turn = agent.submit("two");
    let id = agent.sent.last().unwrap()["request_id"].clone();
    agent.act(Action::Interrupt(turn));
    assert_eq!(agent.outcome(), &Outcome::Interrupted);
    agent.receive(
        json!({"type":"control_response","response":{"subtype":"success","request_id":id}}),
    );
    agent
        .workspace
        .set_option(session, "permissions".into(), "read-only".into());
    agent.submit("three");
    assert_eq!(agent.sent.last().unwrap()["request"]["mode"], "manual");
}
