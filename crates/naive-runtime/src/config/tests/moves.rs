use super::delegation::{Reply, Team};
use super::*;
use naive_client::{Action, AgentEvent, Change, Outcome, RunId, Submission};
use serde_json::json;

const TREE: &str = "worktree /trees/one\nHEAD 1\nbranch refs/heads/naive/one\n\n";

fn report(team: &mut Team, run: RunId, path: &str) -> Vec<Effect> {
    let path = path.into();
    let event = AgentEvent::Directory { run, path };
    team.rt.update(&mut team.app, Msg::Agent(event));
    team.settle()
}

/// Let the host resolve the directory that a session moves to.
fn arrive(team: &mut Team, effects: Vec<Effect>) -> Vec<Effect> {
    let [Effect::Open(id, path)] = &effects[..] else {
        panic!("{effects:?}")
    };
    let msg = Msg::Resolved(*id, Ok(path.clone()));
    assert!(team.rt.update(&mut team.app, msg).persist);
    team.settle()
}

fn directory(team: &Team) -> &Path {
    &team.app.sessions()[team.lead.index()].directory
}

fn follow_up(team: &mut Team, text: &str) -> Submission {
    let effect = team.app.follow_up(team.lead, text.into(), None);
    let Effect::Agent(Action::Submit(submit)) = effect else {
        panic!("{effect:?}")
    };
    submit
}

/// Ask for a worktree and create it while the turn goes on.
fn request(team: &mut Team) -> Reply {
    let reply = team.call(team.lead, "move_to_worktree", json!({})).unwrap();
    team.settle();
    let (argv, _) = team.process(0, "abc123\n");
    assert_eq!(argv[..2], ["git", "rev-parse"]);
    team.process(0, "\n/work\n/work/.git\n1234\n");
    let (argv, _) = team.process(0, "");
    assert_eq!(argv[..3], ["git", "worktree", "add"]);
    assert_eq!(argv.last().unwrap(), "abc123");
    team.process(0, TREE);
    let (argv, _) = team.process(0, " M src/a.rs\n?? b.txt\n");
    assert_eq!(argv[..2], ["git", "status"]);
    reply
}

fn team() -> Team {
    Team::new("require('naive.checkouts').branch = function() return 'naive/one' end")
}

#[test]
fn a_session_follows_its_agent_and_keeps_its_project() {
    let mut team = team();
    let first = team.turn;
    assert_eq!(report(&mut team, first, "/work"), []);
    let effects = report(&mut team, first, "/trees/own");
    assert_eq!(directory(&team), Path::new("/work"));
    assert_eq!(arrive(&mut team, effects), []);
    assert_eq!(directory(&team), Path::new("/trees/own"));
    let session = &team.app.sessions()[team.lead.index()];
    assert_eq!(session.project(), Path::new("/work"));
    assert!(notification(&team.rt).unwrap().starts_with("Moved to own"));

    team.finish(first, "Moved");
    team.settle();
    let next = follow_up(&mut team, "go on");
    assert_eq!(next.directory, Path::new("/trees/own"));
    assert_eq!(report(&mut team, first, "/work"), []);
}

#[test]
fn clearing_the_group_keeps_sessions_where_they_are() {
    let mut team = Team::new("naive.scope('moves', { clear = true }):close()");
    let run = team.turn;
    assert_eq!(report(&mut team, run, "/trees/own"), []);
    assert_eq!(directory(&team), Path::new("/work"));
}

#[test]
fn a_directory_that_is_gone_leaves_the_session_in_place() {
    let mut team = team();
    let run = team.turn;
    let effects = report(&mut team, run, "/gone");
    let [Effect::Open(id, _)] = effects[..] else {
        panic!("{effects:?}")
    };
    let msg = Msg::Resolved(id, Err("not found".into()));
    team.rt.update(&mut team.app, msg);
    assert_eq!(directory(&team), Path::new("/work"));
    assert!(team.app.notice().unwrap().contains("not found"));
}

#[test]
fn an_agent_moves_to_its_worktree_and_continues_there() {
    let mut team = team();
    let reply = request(&mut team);
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert_eq!(team.settle(), [], "nothing moves during the turn");
    let reply = reply.try_recv().unwrap().unwrap();
    assert_eq!(reply["cwd"], "/trees/one");
    assert_eq!(reply["uncommitted"], "2 uncommitted files stayed in /work.");
    assert!(team.call(team.lead, "move_to_worktree", json!({})).is_err());
    assert_eq!(directory(&team), Path::new("/work"));

    let run = team.turn;
    team.finish(run, "Moving");
    let effects = team.settle();
    let mut effects = arrive(&mut team, effects);
    let Some(Effect::Agent(Action::Submit(next))) = effects.pop() else {
        panic!("expected a prompt")
    };
    assert_eq!(effects, []);
    assert_eq!(next.run.session, team.lead);
    assert_eq!(next.directory, Path::new("/trees/one"));
    for part in ["/trees/one", "2 uncommitted files stayed in /work"] {
        assert!(next.text.contains(part), "{}", next.text);
    }
    team.start(next.run);
    assert!(team.call(team.lead, "move_to_worktree", json!({})).is_err());
    team.finish(next.run, "Done");
    assert_eq!(team.settle(), []);
}

#[test]
fn a_worktree_that_is_gone_does_not_block_the_session() {
    let mut team = team();
    let _reply = request(&mut team);
    let run = team.turn;
    team.finish(run, "Moving");
    let [Effect::Open(id, _)] = team.settle()[..] else {
        panic!("expected a directory")
    };
    let msg = Msg::Resolved(id, Err("not found".into()));
    team.rt.update(&mut team.app, msg);
    let next = team.submitted();
    assert_eq!(next.directory, Path::new("/work"));
    assert!(next.text.contains("not found"), "{}", next.text);
}

#[test]
fn a_task_reports_only_after_it_continues_in_its_worktree() {
    let mut team = team();
    let (_, task) = team.spawn("delegate_task", json!({"task":"Fix it"}));
    team.start(task.run);
    team.finish(team.turn, "Waiting");
    assert_eq!(team.settle(), []);
    let lead = std::mem::replace(&mut team.lead, task.run.session);
    let _reply = request(&mut team);
    team.finish(task.run, "Moving");
    let effects = team.settle();
    let effects = arrive(&mut team, effects);
    let [Effect::Agent(Action::Submit(next))] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(next.run.session, team.lead);
    team.start(next.run);
    team.finish(next.run, "Fixed");
    let wake = team.submitted();
    assert_eq!(wake.run.session, lead);
    assert!(wake.text.contains("> Fixed") && wake.text.contains("in /trees/one"));
}

#[test]
fn a_failed_or_interrupted_move_stays_in_the_project() {
    let mut team = team();
    let reply = team.call(team.lead, "move_to_worktree", json!({})).unwrap();
    team.settle();
    team.process(128, "");
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert_eq!(team.settle(), []);
    let error = reply.try_recv().unwrap().unwrap_err();
    assert!(error.contains("Git repository with a commit"), "{error}");

    let _reply = request(&mut team);
    let run = team.turn;
    team.change(run, Change::Finished(Outcome::Interrupted));
    assert_eq!(team.settle(), []);
    assert_eq!(directory(&team), Path::new("/work"));
    assert_eq!(
        notification(&team.rt).as_deref(),
        Some("Did not move · kept worktree one")
    );
}

#[test]
fn plugins_can_move_a_session_between_turns() {
    let mut team = Team::new(
        "naive.sessions.events.finished:on(function(event)
           naive.sessions.move(event.session.id, { cwd = '/trees/one' })
         end)
         naive.sessions.events.moved:on(function(event)
           naive.notify(event.from .. ' ' .. event.from_root .. ' ' .. tostring(event.followed))
         end)",
    );
    let run = team.turn;
    team.finish(run, "Ready");
    let effects = team.settle();
    assert_eq!(arrive(&mut team, effects), []);
    assert_eq!(notification(&team.rt).as_deref(), Some("/work /work false"));
    let next = follow_up(&mut team, "go on");
    assert_eq!(next.directory, Path::new("/trees/one"));
}

#[test]
fn an_agent_moves_to_another_project_and_updates_root() {
    let target = tempfile::tempdir().unwrap();
    let target_path = target.path().to_str().unwrap().to_owned();
    let mut team = team();

    let err = team
        .call(
            team.lead,
            "move_to_project",
            json!({"path": "/no/such/project"}),
        )
        .unwrap_err();
    assert!(err.contains("Directory not found"), "{err}");

    let reply = team
        .call(team.lead, "move_to_project", json!({"path": target_path}))
        .unwrap();
    let reply = reply.try_recv().unwrap().unwrap();
    assert_eq!(reply["cwd"], target_path);
    assert_eq!(reply["status"], "scheduled");
    assert!(
        team.call(team.lead, "move_to_project", json!({"path": target_path}))
            .is_err()
    );
    assert_eq!(directory(&team), Path::new("/work"));

    let run = team.turn;
    team.finish(run, "Moving to project");
    let effects = team.settle();
    let mut effects = arrive(&mut team, effects);
    let Some(Effect::Agent(Action::Submit(next))) = effects.pop() else {
        panic!("expected a continuation prompt")
    };
    assert_eq!(effects, []);
    assert_eq!(next.run.session, team.lead);
    assert_eq!(next.directory, target.path());
    assert!(next.text.contains(&target_path), "{}", next.text);
    let session = &team.app.sessions()[team.lead.index()];
    assert_eq!(session.directory, target.path());
    assert_eq!(session.project(), target.path());

    team.start(next.run);
    let err = team
        .call(team.lead, "move_to_project", json!({"path": target_path}))
        .unwrap_err();
    assert!(err.contains("already works in"), "{err}");
    team.finish(next.run, "Done");
    assert_eq!(team.settle(), []);
}

#[test]
fn interrupting_a_project_move_cancels_without_worktree_notice() {
    let target = tempfile::tempdir().unwrap();
    let target_path = target.path().to_str().unwrap().to_owned();
    let mut team = team();
    let reply = team
        .call(team.lead, "move_to_project", json!({"path": target_path}))
        .unwrap();
    assert!(reply.try_recv().unwrap().is_ok());

    let run = team.turn;
    team.change(run, Change::Finished(Outcome::Interrupted));
    assert_eq!(team.settle(), []);
    assert_eq!(directory(&team), Path::new("/work"));
    assert_eq!(
        team.app.sessions()[team.lead.index()].project(),
        Path::new("/work")
    );
    assert_eq!(notification(&team.rt), None);
}

#[test]
fn before_submit_resume_false_starts_a_fresh_thread() {
    let mut team = Team::new(
        "naive.sessions.before_submit:add(function(event)
           event.resume = false
           event.context = 'Carry over'
         end)",
    );
    let run = team.turn;
    team.finish(run, "First reply");
    assert_eq!(team.settle(), []);
    assert!(
        team.app.sessions()[team.lead.index()]
            .meta
            .conversation
            .is_some()
    );

    team.app.dispatch(naive_client::Command::Focus(team.lead));
    let Effect::Agent(Action::Submit(submit)) =
        super::sessions::composer(&mut team.rt, &mut team.app, "Continue")
    else {
        panic!("expected a submission")
    };
    assert_eq!(submit.conversation, None);
    assert!(submit.text.contains("Carry over"), "{}", submit.text);
}

#[test]
fn claude_project_move_hands_off_to_a_fresh_thread() {
    let target = tempfile::tempdir().unwrap();
    let target_path = target.path().to_str().unwrap().to_owned();
    let mut team = team();
    let run = team.turn;
    team.finish(run, "Initial discussion");
    assert_eq!(team.settle(), []);

    team.app.dispatch(naive_client::Command::Focus(team.lead));
    team.app
        .workspace_mut()
        .set_backend(team.lead, "claude".into(), false);
    let Effect::Agent(Action::Submit(claude_turn)) =
        super::sessions::composer(&mut team.rt, &mut team.app, "Use Claude")
    else {
        panic!("expected Claude turn")
    };
    team.start(claude_turn.run);

    let reply = team
        .call(team.lead, "move_to_project", json!({"path": target_path}))
        .unwrap();
    assert!(reply.try_recv().unwrap().is_ok());
    team.finish(claude_turn.run, "Moving to the repository");

    let effects = team.settle();
    let mut effects = arrive(&mut team, effects);
    let Some(Effect::Agent(Action::Submit(next))) = effects.pop() else {
        panic!("expected continuation submission")
    };
    assert_eq!(effects, []);
    assert_eq!(next.directory, target.path());
    assert_eq!(next.conversation, None);
    assert!(next.text.contains("This session moved to"), "{}", next.text);
    assert!(
        next.text.contains("Moving to the repository"),
        "{}",
        next.text
    );
}

#[test]
fn moving_projects_on_codex_invalidates_a_previous_claude_thread() {
    let target = tempfile::tempdir().unwrap();
    let target_path = target.path().to_str().unwrap().to_owned();
    let mut team = team();
    let run = team.turn;
    team.finish(run, "Codex first");
    assert_eq!(team.settle(), []);

    team.app.dispatch(naive_client::Command::Focus(team.lead));
    team.app
        .workspace_mut()
        .set_backend(team.lead, "claude".into(), false);
    let Effect::Agent(Action::Submit(claude_turn)) =
        super::sessions::composer(&mut team.rt, &mut team.app, "Ask Claude")
    else {
        panic!("expected Claude turn")
    };
    team.start(claude_turn.run);
    team.finish(claude_turn.run, "Claude reply in old project");
    assert_eq!(team.settle(), []);

    team.app
        .workspace_mut()
        .set_backend(team.lead, "codex".into(), false);
    let Effect::Agent(Action::Submit(codex_turn)) =
        super::sessions::composer(&mut team.rt, &mut team.app, "Switch to Codex")
    else {
        panic!("expected Codex turn")
    };
    team.start(codex_turn.run);

    let reply = team
        .call(team.lead, "move_to_project", json!({"path": target_path}))
        .unwrap();
    assert!(reply.try_recv().unwrap().is_ok());
    team.finish(codex_turn.run, "Moving while on Codex");

    let effects = team.settle();
    let mut effects = arrive(&mut team, effects);
    let Some(Effect::Agent(Action::Submit(continued))) = effects.pop() else {
        panic!("expected Codex continuation")
    };
    assert_eq!(effects, []);
    assert_eq!(continued.directory, target.path());
    team.start(continued.run);
    team.finish(continued.run, "Continued in new project");
    assert_eq!(team.settle(), []);

    team.app
        .workspace_mut()
        .set_backend(team.lead, "claude".into(), false);
    let Effect::Agent(Action::Submit(back_to_claude)) =
        super::sessions::composer(&mut team.rt, &mut team.app, "Back to Claude")
    else {
        panic!("expected Claude handoff turn")
    };
    assert_eq!(back_to_claude.directory, target.path());
    assert_eq!(back_to_claude.conversation, None);
    assert!(
        back_to_claude.text.contains("This session moved to"),
        "{}",
        back_to_claude.text
    );
    assert!(
        back_to_claude.text.contains("Claude reply in old project"),
        "{}",
        back_to_claude.text
    );
}

#[test]
fn moving_projects_while_first_claude_turn_is_sending_hands_off_the_next_turn() {
    let mut rt = parse(
        "naive.g.github = false; naive.g.statusline_git = false; naive.g.sounds = false; naive.g.titles = false
         naive.scope('notifications', { clear = true }):close()",
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.default_backend = "claude".into();
    app.open("/data/.naive-scratch-12345678".into());
    let options = super::sessions::catalog(&["large"], &["workspace", "full"]);
    rt.update(&mut app, Msg::BackendOptions("claude".into(), options));
    rt.update(
        &mut app,
        Msg::BackendCapabilities(
            "claude".into(),
            naive_client::Capabilities {
                interrupt: true,
                steer: false,
                history: true,
                respond: false,
            },
        ),
    );
    let session = app.current().unwrap().id;

    let Effect::Agent(Action::Submit(first)) =
        super::sessions::composer(&mut rt, &mut app, "First prompt in scratch")
    else {
        panic!("expected first Claude turn")
    };
    assert_eq!(first.directory, Path::new("/data/.naive-scratch-12345678"));

    let (token, _) = app
        .relocate(
            session,
            "/work/app".into(),
            naive_client::MoveProject::Directory,
            false,
        )
        .unwrap();
    rt.update(&mut app, Msg::Resolved(token, Ok("/work/app".into())));
    super::sessions::settle(&mut rt, &mut app);

    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            first.run,
            Change::Started(naive_client::ConversationRef {
                provider: "claude".into(),
                native_id: "c1".into(),
            }),
        )),
    );
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            first.run,
            Change::Item(super::sessions::message("a1", "Scratch answer")),
        )),
    );
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            first.run,
            Change::Finished(Outcome::Completed),
        )),
    );
    super::sessions::settle(&mut rt, &mut app);

    let Effect::Agent(Action::Submit(second)) =
        super::sessions::composer(&mut rt, &mut app, "Continue in app")
    else {
        panic!("expected second Claude turn")
    };
    assert_eq!(second.directory, Path::new("/work/app"));
    assert_eq!(second.conversation, None);
    assert!(
        second.text.contains("This session moved to /work/app"),
        "{}",
        second.text
    );
    assert!(second.text.contains("Scratch answer"), "{}", second.text);
}
