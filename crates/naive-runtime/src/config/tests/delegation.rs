use super::sessions::{catalog, composer, message, settle};
use super::*;
use naive_client::{
    Action, AgentEvent, Capabilities, Change, ConversationRef, Outcome, RunId, SessionId,
    Submission,
};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, channel};

/// Session 1 works in /work and can call tools. The user is somewhere else.
struct Team {
    rt: Runtime,
    app: App,
    lead: SessionId,
    turn: RunId,
}

type Reply = Receiver<Result<Value, String>>;

impl Team {
    fn new(source: &str) -> Self {
        let config = parse(&format!(
            "naive.g.github = false; naive.g.statusline_git = false; naive.g.sounds = false
             naive.group('notifications'):clear()
             {source}"
        ));
        let mut rt = config.unwrap().runtime;
        let mut app = App::default();
        app.default_backend = "codex".into();
        app.open("/work".into());
        for name in ["codex", "claude"] {
            let options = catalog(&["large"], &["workspace", "full"]);
            rt.update(&mut app, Msg::BackendOptions(name.into(), options));
            let steer = name == "codex";
            let can = Capabilities {
                interrupt: true,
                steer,
                history: true,
                title_job: false,
                respond: false,
            };
            rt.update(&mut app, Msg::BackendCapabilities(name.into(), can));
        }
        let lead = app.current().unwrap().id;
        let Effect::Agent(Action::Submit(work)) = composer(&mut rt, &mut app, "work") else {
            panic!()
        };
        app.open("/work".into());
        let mut team = Self {
            rt,
            app,
            lead,
            turn: work.run,
        };
        team.start(work.run);
        team
    }

    fn change(&mut self, run: RunId, change: Change) -> Effect {
        let event = AgentEvent::Turn { run, change };
        self.rt.update(&mut self.app, Msg::Agent(event)).effect
    }

    fn start(&mut self, run: RunId) {
        let provider = self.app.backend(run.session).to_owned();
        let native_id = format!("thread-{}", run.session.index());
        self.change(
            run,
            Change::Started(ConversationRef {
                provider,
                native_id,
            }),
        );
    }

    fn finish(&mut self, run: RunId, text: &str) {
        self.change(run, Change::Item(message("answer", text)));
        self.change(run, Change::Finished(Outcome::Completed));
    }

    fn call(&mut self, from: SessionId, tool: &str, args: Value) -> Result<Reply, String> {
        let (tx, rx) = channel();
        let result = self.rt.call_tool(&mut self.app, from, tool, args);
        match result.map_err(|error| error.to_string())? {
            crate::ToolReply::Value(value) => tx.send(Ok(value)).unwrap(),
            crate::ToolReply::Later(request) => {
                let reply = move |value| tx.send(value).unwrap();
                self.rt.finish_tool(&mut self.app, request, reply);
            }
            crate::ToolReply::Program(_) => panic!("unexpected program"),
        }
        Ok(rx)
    }

    /// Delegate or create, and return the ID with the first prompt.
    fn spawn(&mut self, tool: &str, args: Value) -> (Value, Submission) {
        let reply = self.call(self.lead, tool, args).unwrap();
        let effect = self.rt.update(&mut self.app, Msg::Wake).effect;
        let Effect::Agent(Action::Submit(submit)) = effect else {
            panic!("{effect:?}")
        };
        (reply.try_recv().unwrap().unwrap(), submit)
    }

    fn settle(&mut self) -> Vec<Effect> {
        settle(&mut self.rt, &mut self.app)
    }

    fn submitted(&mut self) -> Submission {
        let mut effects = self.settle();
        let Some(Effect::Agent(Action::Submit(submit))) = effects.pop() else {
            panic!("expected a prompt")
        };
        assert_eq!(effects, []);
        submit
    }

    /// Answer the next process that Lua starts, returning its arguments.
    fn process(&mut self, code: i32, stdout: &str) -> (Vec<String>, Effect) {
        let mut requests = self.rt.process_requests();
        assert_eq!(requests.len(), 1, "{requests:?}");
        let Some(ProcessRequest::Start(id, spec)) = requests.pop() else {
            panic!()
        };
        let result = ProcessResult {
            code: Some(code),
            stdout: stdout.into(),
            ..Default::default()
        };
        let msg = Msg::Process(id, ProcessEvent::Exited(result));
        (spec.argv, self.rt.update(&mut self.app, msg).effect)
    }
}

#[test]
fn an_isolated_task_waits_for_its_own_worktree() {
    let mut team = Team::new(
        "require('naive.checkouts').branch = function() return 'naive/one' end
         -- The user's choice for new sessions does not apply here.
         require('naive.checkouts').create = function() error('unexpected') end",
    );
    let args = json!({"task":"Fix it","isolation":"worktree"});
    let reply = team.call(team.lead, "delegate_task", args).unwrap();
    let effect = team.rt.update(&mut team.app, Msg::Wake).effect;
    assert!(!matches!(effect, Effect::Agent(_)), "{effect:?}");
    let reply = reply.try_recv().unwrap().unwrap();
    assert_eq!(
        (&reply["isolation"], reply.get("cwd")),
        (&json!("worktree"), None)
    );
    team.settle();
    let (argv, _) = team.process(0, "abc123\n");
    assert_eq!(argv[..2], ["git", "rev-parse"]);
    team.process(0, "\n/work\n/work/.git\n1234\n");
    let (argv, _) = team.process(0, "");
    assert_eq!(argv[..3], ["git", "worktree", "add"]);
    assert_eq!(
        argv.last().unwrap(),
        "abc123",
        "starts at the lead's commit"
    );
    let list = "worktree /trees/one\nHEAD 1\nbranch refs/heads/naive/one\n\n";
    let (_, effect) = team.process(0, list);
    let Effect::Open(id, path) = effect else {
        panic!("{effect:?}")
    };
    let effect = team
        .rt
        .update(&mut team.app, Msg::Resolved(id, Ok(path)))
        .effect;
    let Effect::Agent(Action::Submit(task)) = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(task.text, "Fix it");
    let child = &team.app.sessions()[task.run.session.index()];
    assert_eq!(child.directory.as_path(), Path::new("/trees/one"));
    assert_eq!(child.parent, Some(team.lead));

    team.start(task.run);
    team.finish(task.run, "Fixed");
    team.finish(team.turn, "Waiting");
    let wake = team.submitted();
    assert!(wake.text.contains("in /trees/one"), "{}", wake.text);
}

#[test]
fn a_task_without_its_worktree_fails_instead_of_sharing_the_directory() {
    let mut team = Team::new("");
    let args = json!({"task":"Fix it","isolation":"worktree"});
    let _reply = team.call(team.lead, "delegate_task", args).unwrap();
    team.rt.update(&mut team.app, Msg::Wake);
    team.settle();
    team.process(128, "");
    assert_eq!(team.settle(), []);
    team.finish(team.turn, "Waiting");
    let wake = team.submitted();
    assert_eq!(wake.run.session, team.lead);
    assert!(
        wake.text.contains("Could not create the worktree"),
        "{}",
        wake.text
    );
    team.start(wake.run);
    team.finish(wake.run, "Understood");
    assert_eq!(team.settle(), []);
}

#[test]
fn a_message_joins_a_running_task_or_waits_for_its_turn_to_end() {
    let mut team = Team::new("");
    let (codex, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let (claude, second) = team.spawn("delegate_task", json!({"task":"Two","agent":"claude"}));
    for run in [first.run, second.run] {
        team.start(run);
    }
    let mut send = |id: &Value| {
        let args = json!({"session_id":id,"message":"Also the docs"});
        let reply = team.call(team.lead, "send_message", args).unwrap();
        let effects = team.settle();
        (
            reply.try_recv().unwrap().unwrap()["status"].clone(),
            effects,
        )
    };
    let (status, effects) = send(&codex["session_id"]);
    assert_eq!(status, "added to the running turn");
    assert!(
        matches!(&effects[..], [Effect::Agent(Action::Steer { text, .. })] if text.ends_with("</naive-origin>\n\nAlso the docs")),
        "{effects:?}"
    );
    let (status, effects) = send(&claude["session_id"]);
    assert_eq!(
        (status, effects),
        (json!("queued until its turn ends"), vec![])
    );
    // The queued message comes before the result that the parent hears.
    team.finish(second.run, "Done");
    let next = team.submitted();
    assert_eq!(next.run.session, second.run.session);
    assert!(next.text.ends_with("</naive-origin>\n\nAlso the docs"));
    team.start(next.run);
    team.finish(next.run, "Docs too");
    team.finish(team.turn, "Waiting");
    let wake = team.submitted();
    assert!(
        wake.text.contains("> Docs too") && !wake.text.contains("> Done"),
        "{}",
        wake.text
    );
}

#[test]
fn waiting_for_a_task_returns_its_result_once() {
    let mut team = Team::new("");
    let (_, task) = team.spawn("delegate_task", json!({"task":"One"}));
    team.start(task.run);
    let now = team
        .call(team.lead, "wait_task", json!({"seconds":0}))
        .unwrap();
    let now = now.try_recv().unwrap().unwrap();
    assert_eq!(now["finished"], json!([]));
    assert_eq!(now["running"].as_array().unwrap().len(), 1);

    let reply = team.call(team.lead, "wait_task", json!({})).unwrap();
    team.finish(task.run, "Done");
    assert!(reply.try_recv().is_err());
    std::thread::sleep(std::time::Duration::from_millis(550));
    assert_eq!(team.settle(), []);
    let reply = reply.try_recv().unwrap().unwrap();
    assert_eq!(reply["finished"][0]["result"], "Done");
    assert_eq!(reply["running"], json!([]));
    team.finish(team.turn, "All done");
    assert_eq!(team.settle(), [], "the lead has already read the result");
}

#[test]
fn an_independent_session_never_reports_but_can_answer() {
    let mut team = Team::new("");
    let (reply, other) = team.spawn("create_session", json!({"prompt":"New work"}));
    let session = &team.app.sessions()[other.run.session.index()];
    assert_eq!(session.parent, None);
    let (mine, theirs) = (
        team.app.sessions()[team.lead.index()].uuid.to_string(),
        reply["session_id"].clone(),
    );
    team.start(other.run);
    team.finish(other.run, "Ready");
    team.finish(team.turn, "Created");
    assert_eq!(team.settle(), []);

    // Both sides need a running turn to call tools.
    let Effect::Agent(Action::Submit(work)) = team.app.follow_up(team.lead, "ask it".into(), None)
    else {
        panic!()
    };
    team.start(work.run);
    let ask = json!({"session_id":theirs,"message":"Status?"});
    let _reply = team.call(team.lead, "send_message", ask).unwrap();
    let asked = team.submitted();
    assert_eq!(asked.run.session, other.run.session);
    assert!(asked.text.contains("not from the user") && asked.text.contains(&mine));
    team.start(asked.run);
    let back = json!({"session_id":mine,"message":"Fine. You?"});
    let _reply = team.call(asked.run.session, "send_message", back).unwrap();
    let effects = team.settle();
    assert!(
        matches!(&effects[..], [Effect::Agent(Action::Steer { run, .. })] if *run == work.run),
        "{effects:?}"
    );
}

#[test]
fn a_task_reports_after_its_own_tasks_and_stops_with_them() {
    let mut team = Team::new("");
    let (_, middle) = team.spawn("delegate_task", json!({"task":"Coordinate"}));
    team.start(middle.run);
    let lead = std::mem::replace(&mut team.lead, middle.run.session);
    let (_, leaf) = team.spawn("delegate_task", json!({"task":"Work"}));
    team.start(leaf.run);
    team.finish(team.turn, "Waiting");
    team.finish(middle.run, "Started one");
    assert_eq!(team.settle(), [], "the middle task still waits");
    team.finish(leaf.run, "Leaf result");
    let wake = team.submitted();
    assert_eq!(wake.run.session, middle.run.session);
    team.start(wake.run);
    team.finish(wake.run, "Combined");
    let report = team.submitted();
    assert_eq!(report.run.session, lead);
    assert!(report.text.contains("> Combined"), "{}", report.text);
    team.start(report.run);

    team.lead = lead;
    let (reply, middle) = team.spawn("delegate_task", json!({"task":"Again"}));
    team.start(middle.run);
    team.lead = middle.run.session;
    let (_, leaf) = team.spawn("delegate_task", json!({"task":"Work"}));
    team.start(leaf.run);
    let id = json!({"session_id":reply["session_id"]});
    let _reply = team.call(lead, "stop_task", id).unwrap();
    let mut stopped = team.settle();
    for run in [middle.run, leaf.run] {
        let interrupt = Effect::Agent(Action::Interrupt(run));
        assert!(stopped.contains(&interrupt), "{stopped:?}");
        stopped.retain(|effect| *effect != interrupt);
        team.change(run, Change::Finished(Outcome::Interrupted));
    }
    assert_eq!(stopped, []);
    team.finish(report.run, "Stopped");
    assert_eq!(team.settle(), []);
}
