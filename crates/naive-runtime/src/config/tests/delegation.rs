use super::sessions::{catalog, composer, message, settle, settle_relations};
use super::*;
use naive_client::{
    Action, AgentEvent, Capabilities, Change, ConversationRef, Outcome, RunId, SessionId,
    Submission,
};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, channel};

/// Session 1 works in /work and can call tools. The user is somewhere else.
pub(super) struct Team {
    pub rt: Runtime,
    pub app: App,
    pub lead: SessionId,
    pub turn: RunId,
    /// What the plugins related so far, in the order in which they asked.
    pub related: Vec<(RunId, RunId, String)>,
    /// Why the store refuses relations for now.
    pub refusal: Option<&'static str>,
}

pub(super) type Reply = Receiver<Result<Value, String>>;

impl Team {
    pub fn new(source: &str) -> Self {
        let config = parse(&format!(
            "naive.g.github = false; naive.g.statusline_git = false; naive.g.sounds = false; naive.g.titles = false
             naive.scope('notifications', {{ clear = true }}):close()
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
            related: vec![],
            refusal: None,
        };
        team.start(work.run);
        team
    }

    pub fn change(&mut self, run: RunId, change: Change) -> Effect {
        let event = AgentEvent::turn(run, change);
        self.rt.update(&mut self.app, Msg::Agent(event)).single()
    }

    pub fn start(&mut self, run: RunId) {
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

    pub fn finish(&mut self, run: RunId, text: &str) {
        self.change(run, Change::Item(message("answer", text)));
        self.change(run, Change::Finished(Outcome::Completed));
    }

    pub fn call(&mut self, from: SessionId, tool: &str, args: Value) -> Result<Reply, String> {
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
    pub fn spawn(&mut self, tool: &str, args: Value) -> (Value, Submission) {
        let reply = self.call(self.lead, tool, args).unwrap();
        let effect = self.rt.update(&mut self.app, Msg::Wake).single();
        let Effect::Agent(Action::Submit(submit)) = effect else {
            panic!("{effect:?}")
        };
        (reply.try_recv().unwrap().unwrap(), submit)
    }

    pub fn settle(&mut self) -> Vec<Effect> {
        let (effects, saved) = settle_relations(&mut self.rt, &mut self.app, self.refusal);
        for relation in saved {
            let run = |uuid| {
                let turns = self.app.sessions().iter().flat_map(|s| &s.turns);
                turns.into_iter().find(|t| t.uuid == uuid).unwrap().id
            };
            let relation = (run(relation.from), run(relation.to), relation.kind);
            self.related.push(relation);
        }
        effects
    }

    /// Where a session says that it came from, until that relation is saved.
    pub fn source(&self, id: SessionId) -> Option<&str> {
        let links = &self.app.sessions()[id.index()].meta.links;
        links.get("naive:source").map(String::as_str)
    }

    pub fn uuid(&self, run: RunId) -> naive_client::Uuid {
        let turns = &self.app.sessions()[run.session.index()].turns;
        turns.iter().find(|turn| turn.id == run).unwrap().uuid
    }

    /// Send a prompt from the composer of a session.
    pub fn prompt(&mut self, id: SessionId, text: &str) -> RunId {
        self.app.dispatch(Command::Focus(id));
        let effect = composer(&mut self.rt, &mut self.app, text);
        let Effect::Agent(Action::Submit(next)) = effect else {
            panic!("{effect:?}")
        };
        self.start(next.run);
        next.run
    }

    pub fn related(&mut self) -> Vec<(RunId, RunId, &str)> {
        let related = self.related.iter();
        related.map(|(a, b, kind)| (*a, *b, &kind[..])).collect()
    }

    pub fn submitted(&mut self) -> Submission {
        let mut effects = self.settle();
        let Some(Effect::Agent(Action::Submit(submit))) = effects.pop() else {
            panic!("expected a prompt")
        };
        assert_eq!(effects, []);
        submit
    }

    /// Answer the next process that Lua starts, returning its arguments.
    pub fn process(&mut self, code: i32, stdout: &str) -> (Vec<String>, Effect) {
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
        (spec.argv, self.rt.update(&mut self.app, msg).single())
    }
}

/// Let the deferred work and the next check of a waiting tool run.
fn answer(team: &mut Team, reply: &Reply) -> Result<Value, String> {
    for _ in 0..100 {
        let mut effects = team.settle();
        while let Some(effect) = effects.pop() {
            let Effect::Open(id, path) = effect else {
                panic!("{effect:?}")
            };
            let path = if path == Path::new("/gone") {
                Err("missing".into())
            } else {
                Ok(path)
            };
            let next = team
                .rt
                .update(&mut team.app, Msg::Resolved(id, path))
                .single();
            if next != Effect::None {
                effects.push(next);
            }
        }
        if let Ok(value) = reply.try_recv() {
            return value;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the tool did not answer")
}

#[test]
fn an_agent_finds_and_imports_conversations_without_changing_focus() {
    let mut team = Team::new(
        r#"
        local function chat(id, cwd, fields)
          local item = { backend = "claude", id = id, title = "Chat " .. id, cwd = cwd, updated = 100 }
          for key, value in pairs(fields or {}) do item[key] = value end
          return item
        end
        require("naive.import").sources = {
          { name = "T3 Code", list = function(done)
            done({
              chat("a", "/trees/a", { project = "/work", updated = os.time() }),
              chat("b", "/work/sub"), chat("c", "/workshop"), chat("d", "/gone", { updated = 50 }),
              chat("e", "/work", { updated = 200, stage = "settled" }),
            })
          end },
          { name = "Codex", list = function(done) done(nil, "timed out") end },
        }
        "#,
    );
    let lead = team.lead;
    let focused = team.app.current().unwrap().id;
    let call = |team: &mut Team, tool: &str, args: Value| {
        let reply = team.call(lead, tool, args)?;
        answer(team, &reply)
    };
    let ids = |found: &Value| {
        let rows = found["sessions"].as_array().unwrap().iter();
        rows.map(|row| row["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };

    let found = call(&mut team, "find_external_sessions", json!({})).unwrap();
    assert_eq!(ids(&found), ["claude:a", "claude:b", "claude:e"]);
    assert_eq!(found["sessions"][2]["stage"], "settled");
    assert_eq!(found["unavailable"], json!(["Codex"]));
    let args = json!({"all_projects":true,"query":"CHAT","limit":1,"offset":1});
    let found = call(&mut team, "find_external_sessions", args).unwrap();
    assert_eq!(ids(&found), ["claude:b"]);
    assert_eq!(
        (&found["total"], &found["next_offset"]),
        (&json!(5), &json!(2))
    );
    let found = call(
        &mut team,
        "find_external_sessions",
        json!({"project":"workshop"}),
    );
    assert_eq!(ids(&found.unwrap()), ["claude:c"]);
    for args in [json!({}), json!({"ids":[]}), json!({"ids":[1]})] {
        assert!(call(&mut team, "import_sessions", args).is_err());
    }

    let args = json!({"ids":["claude:a","claude:d","claude:z"]});
    let result = call(&mut team, "import_sessions", args).unwrap();
    assert_eq!(result["imported"][0]["id"], "claude:a");
    assert_eq!(result["imported"][0]["recently_active"], true);
    assert_eq!(result["imported"].as_array().unwrap().len(), 1);
    assert_eq!(result["failed"].as_array().unwrap().len(), 2);
    let session = team.app.sessions().last().unwrap();
    assert_eq!(
        result["imported"][0]["session_id"],
        session.uuid.to_string()
    );
    assert_eq!(session.project(), Path::new("/work"));
    assert_eq!(session.parent, None);
    assert_eq!(team.app.current().unwrap().id, focused);

    let args = json!({"ids":["claude:e"]});
    let result = call(&mut team, "import_sessions", args).unwrap();
    assert_eq!(result["imported"].as_array().unwrap().len(), 1);
    let session = team.app.sessions().last().unwrap();
    assert_eq!(session.meta.stage.as_deref(), Some("settled"));

    let found = call(&mut team, "find_external_sessions", json!({})).unwrap();
    assert_eq!(ids(&found), ["claude:b"]);
}

#[test]
fn a_cancelled_import_attaches_nothing_else() {
    let mut team = Team::new(
        r#"
        require("naive.import").sources = { { name = "Codex", list = function(done)
          done({
            { backend = "codex", id = "a", cwd = "/a", updated = 2 },
            { backend = "codex", id = "b", cwd = "/b", updated = 1 },
          })
        end } }
        "#,
    );
    let args = json!({"ids":["codex:a","codex:b"]});
    let reply = team.call(team.lead, "import_sessions", args).unwrap();
    let mut opened = vec![];
    for _ in 0..20 {
        let mut effects = team.settle();
        while let Some(effect) = effects.pop() {
            let (id, path) = match effect {
                Effect::Open(id, path) => (id, path),
                Effect::None => continue,
                effect => panic!("{effect:?}"),
            };
            opened.push(path.clone());
            team.change(team.turn, Change::Finished(Outcome::Interrupted));
            let resolved = Msg::Resolved(id, Ok(path));
            effects.push(team.rt.update(&mut team.app, resolved).single());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(opened, [Path::new("/b")]);
    assert!(reply.try_recv().unwrap().is_err());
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
    let effect = team.rt.update(&mut team.app, Msg::Wake).single();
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
        .single();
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
    team.start(wake.run);
    assert_eq!(team.settle(), []);
    let lead = team.turn;
    assert_eq!(
        team.related(),
        [
            (lead, task.run, "delegated"),
            (task.run, wake.run, "reported"),
        ]
    );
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
        matches!(&effects[..], [Effect::Agent(Action::Steer { text, origin: Some(_), .. })]
            if text.ends_with("Also the docs") && !text.contains("<naive-origin")),
        "{effects:?}"
    );
    let (status, effects) = send(&claude["session_id"]);
    assert_eq!(
        (status, effects),
        (json!("queued until its turn ends"), vec![])
    );
    team.finish(second.run, "Done");
    let next = team.submitted();
    assert_eq!(next.run.session, second.run.session);
    assert!(next.origin.is_some());
    assert!(next.text.ends_with("Also the docs") && !next.text.contains("<naive-origin"));
    team.start(next.run);
    team.finish(next.run, "Docs too");
    team.finish(team.turn, "Waiting");
    let wake = team.submitted();
    assert!(
        wake.text.contains("> Docs too") && !wake.text.contains("> Done"),
        "{}",
        wake.text
    );
    team.start(wake.run);
    assert_eq!(team.settle(), []);
    let lead = team.turn;
    assert_eq!(
        team.related(),
        [
            (lead, first.run, "delegated"),
            (lead, second.run, "delegated"),
            (lead, next.run, "messaged"),
            (next.run, wake.run, "reported"),
        ],
        "the steered message is unconfirmed"
    );
}

#[test]
fn a_message_added_to_a_turn_is_related_once_the_agent_confirms_it() {
    let mut team = Team::new("");
    let (task, first) = team.spawn("delegate_task", json!({"task":"One"}));
    team.start(first.run);
    let args = json!({"session_id":task["session_id"],"message":"Also the docs"});
    let _reply = team.call(team.lead, "send_message", args).unwrap();
    let [Effect::Agent(Action::Steer { .. })] = team.settle()[..] else {
        panic!("expected a message")
    };
    team.change(first.run, Change::Steered(Ok(())));
    team.finish(first.run, "Both done");
    assert_eq!(team.settle(), []);
    let lead = team.turn;
    assert_eq!(
        team.related(),
        [
            (lead, first.run, "delegated"),
            (lead, first.run, "messaged"),
        ]
    );
}

#[test]
fn messages_and_results_keep_their_turn_when_the_next_one_starts_at_once() {
    let mut team = Team::new("");
    let lead = team.turn;
    let (task, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let child = first.run.session;
    team.start(first.run);
    assert_eq!(team.settle(), []);
    let send = |team: &mut Team, text| {
        let args = json!({"session_id":task["session_id"],"message":text});
        team.call(team.lead, "send_message", args).unwrap()
    };
    let _reply = send(&mut team, "Also the docs");
    let [Effect::Agent(Action::Steer { .. })] = team.settle()[..] else {
        panic!("expected a message")
    };
    team.change(first.run, Change::Steered(Ok(())));
    team.finish(first.run, "Both done");
    let second = team.prompt(child, "And the tests");
    assert_eq!(team.settle(), []);
    assert_eq!(
        team.related()[1..],
        [(lead, first.run, "messaged")],
        "a message added to a turn"
    );

    team.finish(second, "Tested");
    assert_eq!(team.settle(), []);
    let _reply = send(&mut team, "Ship it");
    let asked = team.submitted();
    team.start(asked.run);
    team.finish(asked.run, "Shipped");
    let third = team.prompt(child, "Thanks");
    assert_eq!(team.settle(), []);
    assert_eq!(
        team.related()[2..],
        [(lead, asked.run, "messaged")],
        "a message that started a turn"
    );

    team.finish(third, "Bye");
    team.finish(lead, "Waiting");
    let wake = team.submitted();
    team.start(wake.run);
    team.finish(wake.run, "Read");
    team.prompt(lead.session, "Next");
    assert_eq!(team.settle(), []);
    assert_eq!(
        team.related()[3..],
        [(third, wake.run, "reported")],
        "a result"
    );
}

#[test]
fn a_new_session_keeps_its_source_until_a_turn_starts() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let child = first.run.session;
    let lead = team.uuid(team.turn);
    team.change(
        first.run,
        Change::Finished(Outcome::Failed("offline".into())),
    );
    team.settle();
    assert_eq!(team.source(child), Some(&*format!("delegated:{lead}")));
    assert_eq!(team.related(), []);
    let retry = team.prompt(child, "Retry");
    team.finish(retry, "Done");
    team.settle();
    let more = team.prompt(child, "More");
    team.finish(more, "Done");
    team.settle();
    assert_eq!(team.source(child), None);
    let turn = team.turn;
    let mut related = team.related();
    related.retain(|(.., kind)| *kind == "delegated");
    assert_eq!(related, [(turn, retry, "delegated")]);
}

#[test]
fn a_new_session_keeps_its_source_and_first_turn_until_the_relation_is_saved() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let child = first.run.session;
    let (lead, target) = (team.uuid(team.turn), team.uuid(first.run));
    let waiting = format!("delegated:{lead}:{target}");
    team.refusal = Some("database is locked");
    team.start(first.run);
    team.settle();
    assert_eq!(team.source(child), Some(&*waiting));
    team.finish(first.run, "Done");
    team.settle();
    assert_eq!(team.source(child), Some(&*waiting));
    team.refusal = None;
    team.prompt(child, "More");
    team.settle();
    assert_eq!(team.source(child), None);
    let turn = team.turn;
    assert_eq!(team.related(), [(turn, first.run, "delegated")]);
}

#[test]
fn a_new_session_retries_its_relation_when_its_only_turn_ends() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    team.refusal = Some("database is locked");
    team.start(first.run);
    team.settle();
    team.refusal = None;
    team.finish(first.run, "Done");
    team.settle();
    assert_eq!(team.source(first.run.session), None);
    let turn = team.turn;
    assert_eq!(team.related(), [(turn, first.run, "delegated")]);
}

#[test]
fn a_turn_that_ends_during_a_save_retries_it_once_if_it_fails() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let child = first.run.session;
    team.start(first.run);
    let [Effect::Relations(token, _)] = settle(&mut team.rt, &mut team.app)[..] else {
        panic!("expected a relation")
    };
    team.finish(first.run, "Done");
    assert_eq!(settle(&mut team.rt, &mut team.app), []);
    let locked = || Err("database is locked".to_owned());
    let effect = team
        .rt
        .update(&mut team.app, Msg::Related(token, locked()))
        .single();
    let Effect::Relations(token, naive_client::RelationRequest::Save(again)) = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(again.to, team.uuid(first.run));
    let effect = team
        .rt
        .update(&mut team.app, Msg::Related(token, locked()))
        .single();
    assert_eq!(effect, Effect::None, "waits for another turn");
    assert_eq!(settle(&mut team.rt, &mut team.app), []);
    assert!(team.source(child).is_some());
    team.prompt(child, "More");
    team.settle();
    assert_eq!(team.source(child), None);
    let turn = team.turn;
    assert_eq!(team.related(), [(turn, first.run, "delegated")]);
}

#[test]
fn a_new_session_forgets_a_source_that_no_longer_exists() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    team.refusal = Some("Unknown turn");
    team.start(first.run);
    team.settle();
    assert_eq!(team.source(first.run.session), None);
    team.refusal = None;
    team.finish(first.run, "Done");
    team.settle();
    assert_eq!(team.related(), []);
}

#[test]
fn a_promoted_session_still_relates_its_source() {
    let mut team = Team::new("");
    let (_, first) = team.spawn("delegate_task", json!({"task":"One"}));
    let child = first.run.session;
    team.app.dispatch(Command::Focus(child));
    team.rt
        .start_action(&mut team.app, "naive.side", "promote", "")
        .unwrap();
    assert_eq!(team.app.sessions()[child.index()].parent, None);
    team.start(first.run);
    team.settle();
    let turn = team.turn;
    assert_eq!(team.related(), [(turn, first.run, "delegated")]);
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
    let lead = team.turn;
    assert_eq!(
        team.related(),
        [(lead, task.run, "delegated"), (task.run, lead, "reported"),]
    );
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
    let lead = team.turn;
    assert_eq!(team.related(), [(lead, other.run, "spawned")]);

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

#[test]
fn tools_can_answer_background_notifications_only_while_the_completed_run_is_live() {
    let mut team = Team::new(
        r#"
        naive.tools.register("delayed", {
          description = "Reply on the next tick",
          run = function() return naive.tools.wait(0, function() return "ok" end) end,
        })
    "#,
    );
    let run = team.turn;
    let background = |team: &mut Team, count| {
        team.rt.update(
            &mut team.app,
            Msg::Agent(AgentEvent::Background { run, count }),
        );
    };
    team.finish(run, "Waiting");
    assert!(team.call(team.lead, "list_sessions", json!({})).is_err());
    background(&mut team, 1);
    let reply = team
        .call(
            team.lead,
            "link_pull_request",
            json!({"url":"https://github.com/example/project/pull/42"}),
        )
        .unwrap();
    assert!(reply.try_recv().unwrap().is_ok());
    assert!(
        team.app.sessions()[team.lead.index()]
            .meta
            .links
            .contains_key("https://github.com/example/project/pull/42")
    );
    let ready = team.call(team.lead, "delayed", json!({})).unwrap();
    team.settle();
    assert_eq!(ready.try_recv().unwrap().unwrap(), "ok");
    let expired = team.call(team.lead, "delayed", json!({})).unwrap();
    background(&mut team, 0);
    team.settle();
    assert!(expired.try_recv().unwrap().is_err());
    assert!(team.call(team.lead, "list_sessions", json!({})).is_err());
    let Effect::Agent(Action::Submit(next)) = team.app.follow_up(team.lead, "Again".into(), None)
    else {
        panic!()
    };
    team.start(next.run);
    team.change(next.run, Change::Finished(Outcome::Interrupted));
    background(&mut team, 1);
    team.rt.update(
        &mut team.app,
        Msg::Agent(AgentEvent::Background {
            run: next.run,
            count: 1,
        }),
    );
    assert!(team.call(team.lead, "list_sessions", json!({})).is_err());
}

#[test]
fn delegated_message_waiting_on_sync_is_delivered_when_sync_ends() {
    let mut team = Team::new("");
    let (child, work) = team.spawn("delegate_task", json!({"task":"One"}));
    team.start(work.run);
    team.finish(work.run, "Done");
    team.settle();
    let id = work.run.session;
    team.app.begin_sync(id).unwrap();
    let reply = team
        .call(
            team.lead,
            "send_message",
            json!({"session_id":child["session_id"],"message":"After sync"}),
        )
        .unwrap();
    assert!(team.settle().is_empty());
    assert_eq!(
        reply.try_recv().unwrap().unwrap()["status"],
        "queued until its turn ends"
    );
    team.rt.update(&mut team.app, Msg::HistorySynced(id, Ok(0)));
    let next = team.submitted();
    assert_eq!(next.run.session, id);
    assert!(next.text.ends_with("After sync"));
}

#[test]
fn two_ready_tools_submit_both_children_in_one_update() {
    let mut team = Team::new("");
    let replies = ["One", "Two"].map(|task| {
        team.call(team.lead, "delegate_task", json!({"task": task}))
            .unwrap()
    });
    let update = team.rt.update(&mut team.app, Msg::Wake);
    let [
        Effect::Agent(Action::Submit(first)),
        Effect::Agent(Action::Submit(second)),
    ] = update.effects.as_slice()
    else {
        panic!("{:?}", update.effects);
    };
    assert!(first.text.contains("One"));
    assert!(second.text.contains("Two"));
    assert_ne!(first.run.session, second.run.session);
    for reply in replies {
        reply.try_recv().unwrap().unwrap();
    }
}
