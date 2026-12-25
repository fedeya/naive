use super::*;
use naive_client::{Action, ProcessSpec, Setup, Stream};

const REPOSITORY: &str = "\n/work/app\n/work/app/.git\n1234\n";

/// Choose /work/app for a new session, which opens at once.
fn choose(source: &str) -> (Runtime, App) {
    let mut runtime = parse(&format!(
        r#"
        local checkouts = require("naive.checkouts")
        checkouts.branch = function() return "naive/one" end
        naive.keymap.set("n", "P", checkouts.here)
        require("naive.projects").sources = {{ function(done) done({{ "/work/app" }}) end }}
        {source}"#
    ))
    .unwrap()
    .runtime;
    let mut app = App::default();
    run(&mut runtime, &mut app, Command::NewSession);
    let effect = press(&mut runtime, &mut app, "<CR>");
    // Only the directory is resolved before that.
    assert!(runtime.process_requests().is_empty());
    let effect = resolve(&mut runtime, &mut app, effect);
    assert!(matches!(effect, Effect::Connect(_)));
    assert!(app.float().is_none());
    (runtime, app)
}

fn resolve(runtime: &mut Runtime, app: &mut App, effect: Effect) -> Effect {
    let Effect::Open(id, path) = effect else {
        panic!("{effect:?}")
    };
    runtime.update(app, Msg::Resolved(id, Ok(path))).effect
}

fn step(app: &App) -> &str {
    match &app.current().unwrap().setup {
        Some(Setup::Deferred) => "deferred",
        Some(Setup::Running { step, .. }) => step.as_deref().unwrap_or_default(),
        Some(Setup::Failed(reason)) => reason,
        None => "ready",
    }
}

fn write(app: &mut App, text: &str) {
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: text.into(),
    });
}

fn submit(runtime: &mut Runtime, app: &mut App) {
    write(app, "fix it");
    assert_eq!(run(runtime, app, Command::Submit), Effect::None);
    assert!(app.current().unwrap().queued());
}

fn started(runtime: &mut Runtime) -> (u64, ProcessSpec) {
    let mut requests = runtime.process_requests();
    assert_eq!(requests.len(), 1);
    let Some(ProcessRequest::Start(id, spec)) = requests.pop() else {
        panic!()
    };
    (id, spec)
}

fn finish(
    runtime: &mut Runtime,
    app: &mut App,
    id: u64,
    code: i32,
    out: &str,
    err: &str,
) -> Effect {
    let result = ProcessResult {
        code: Some(code),
        stdout: out.into(),
        stderr: err.into(),
        ..Default::default()
    };
    runtime
        .update(app, Msg::Process(id, ProcessEvent::Exited(result)))
        .effect
}

fn listed(path: &str) -> String {
    format!(
        "worktree /work/app\nHEAD 1\nbranch refs/heads/main\n\n\
         worktree {path}\nHEAD 1\nbranch refs/heads/naive/one\n\n"
    )
}

fn here() -> Command {
    // Callbacks are numbered in order, and this is the first one in the config.
    let source = r#"naive.keymap.set("n", "P", require("naive.checkouts").here)"#;
    window_key(&parse(source).unwrap().keymap, "P")
}

#[test]
fn here_before_the_first_prompt_allows_a_shell_without_a_checkout() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    write(&mut app, "later");
    let shell = leader_callback(&parse("").unwrap().keymap, 't');
    assert_eq!(run(&mut runtime, &mut app, shell.clone()), Effect::None);
    assert!(notification(&runtime).unwrap().contains(":here"));

    let effect = run(&mut runtime, &mut app, here());
    assert_eq!(resolve(&mut runtime, &mut app, effect), Effect::None);
    assert_eq!(app.current().unwrap().draft, "later");
    let effect = run(&mut runtime, &mut app, shell);
    let Effect::Terminal(spec, naive_client::TerminalPlacement::Fullscreen) =
        resolve(&mut runtime, &mut app, effect)
    else {
        panic!("expected a shell in the project")
    };
    assert_eq!(spec.cwd, Path::new("/work/app"));
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn lua_can_prepare_on_creation_and_queue_the_first_prompt_while_running() {
    let (mut runtime, mut app) = choose(
        r#"
        checkouts.create = checkouts.git()
        checkouts.on_create = naive.sessions.prepare
        "#,
    );
    let (id, spec) = started(&mut runtime);
    assert_eq!(spec.argv[..2], ["git", "rev-parse"]);
    assert!(!app.current().unwrap().queued());
    submit(&mut runtime, &mut app);
    assert!(runtime.process_requests().is_empty());
    let effect = finish(&mut runtime, &mut app, id, 128, "", "not a repository");
    let Effect::Agent(Action::Submit(prompt)) = resolve(&mut runtime, &mut app, effect) else {
        panic!("expected the queued prompt")
    };
    assert_eq!(prompt.text, "fix it");
}

#[test]
fn the_composer_queues_the_draft_but_lua_decides_when_to_prepare() {
    let (mut runtime, mut app) = choose(
        r#"
        checkouts.create = checkouts.git()
        checkouts.on_submit = function(id)
          naive.notify("Queued for " .. id)
        end
        "#,
    );
    runtime.compose(&mut app, 100, 16);
    assert_ne!(app.panel(), app.panels.native_prompt());
    submit(&mut runtime, &mut app);
    assert_eq!(notification(&runtime).as_deref(), Some("Queued for 1"));
    assert_eq!(step(&app), "deferred");
    assert!(runtime.process_requests().is_empty());

    let effect = run(&mut runtime, &mut app, here());
    let Effect::Agent(Action::Submit(prompt)) = resolve(&mut runtime, &mut app, effect) else {
        panic!("expected the queued prompt")
    };
    assert_eq!(prompt.directory, Path::new("/work/app"));
    assert_eq!(prompt.text, "fix it");
}

#[test]
fn drafts_wait_for_a_nonempty_submission_even_after_restart() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    assert_eq!(step(&app), "deferred");
    assert!(runtime.process_requests().is_empty());
    write(&mut app, "   ");
    assert_eq!(run(&mut runtime, &mut app, Command::Submit), Effect::None);
    write(&mut app, "later");
    let (mut app, focus) = App::restore(app.saved_state());
    run(&mut runtime, &mut app, focus);
    let session = app.current().unwrap();
    assert_eq!(session.draft, "later");
    assert_eq!(step(&app), "deferred");
    assert!(!session.busy() && !session.queued());
    assert!(runtime.process_requests().is_empty());

    let id = session.id;
    run(&mut runtime, &mut app, Command::SubmitDraft(id));
    let (_, spec) = started(&mut runtime);
    assert_eq!(spec.argv[..2], ["git", "rev-parse"]);
}

#[test]
fn a_session_opens_at_once_and_sends_its_prompt_when_the_worktree_is_ready() {
    let (mut runtime, mut app) =
        choose(r#"checkouts.create = checkouts.worktrunk({ base = "dev", env = { CI = "1" } })"#);
    assert_eq!(app.mode(), Mode::Insert);
    submit(&mut runtime, &mut app);
    let (id, spec) = started(&mut runtime);
    assert_eq!(spec.argv[..2], ["git", "rev-parse"]);
    assert_eq!(spec.cwd.as_deref(), Some(Path::new("/work/app")));
    // From a directory inside another worktree of the repository.
    let inside = "web/\n/trees/old\n/work/app/.git\n1234\n";
    finish(&mut runtime, &mut app, id, 0, inside, "");
    assert_eq!(step(&app), "Creating worktree naive/one");
    let (id, spec) = started(&mut runtime);
    let expected = "wt switch --create naive/one --no-cd --base dev";
    assert_eq!(spec.argv.join(" "), expected);
    assert_eq!(spec.cwd.as_deref(), Some(Path::new("/work/app")));
    assert_eq!(spec.env, [("CI".into(), "1".into())]);

    let lines = [
        "◎ Running pre-start user:copy @ /trees/one",
        "  wt step copy-ignored",
    ];
    let output = ProcessEvent::Output(Stream::Stderr, lines.map(String::from).to_vec());
    runtime.update(&mut app, Msg::Process(id, output));
    assert_eq!(step(&app), "Running pre-start user:copy");
    // Repeated submissions neither restart setup nor reach the agent early.
    assert_eq!(run(&mut runtime, &mut app, Command::Submit), Effect::None);
    let queued = app.current().unwrap();
    assert!(queued.queued() && queued.draft.is_empty());
    assert!(queued.active_turn().is_none());
    assert_eq!(queued.turns.len(), 1);
    assert_eq!(queued.turns[0].prompt, "fix it");
    let run_id = queued.turns[0].id;

    finish(&mut runtime, &mut app, id, 0, "anything", "");
    let (id, _) = started(&mut runtime);
    let effect = finish(&mut runtime, &mut app, id, 0, &listed("/trees/one"), "");
    let effect = resolve(&mut runtime, &mut app, effect);
    let Effect::Agent(Action::Submit(submission)) = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(submission.directory, Path::new("/trees/one/web"));
    assert_eq!(submission.text, "fix it");
    assert_eq!(submission.run, run_id);
    assert_eq!(app.current().unwrap().turns.len(), 1);
    let session = app.current().unwrap();
    assert_eq!(session.directory, Path::new("/trees/one/web"));
    assert_eq!(session.project(), Path::new("/work/app/web"));
    assert_eq!(app.label(session), "web");
    // Switching to the project or its worktree finds the session.
    let id = session.id;
    app.open("/work/app/web".into());
    app.open("/trees/one/web".into());
    assert_eq!(app.sessions().len(), 1);
    assert_eq!(app.current().unwrap().id, id);
    // The project is listed once, without its worktree.
    run(&mut runtime, &mut app, Command::Pick);
    let rows = shown(&mut runtime, &mut app).rows;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].ends_with("/work/app/web"), "{rows:?}");
}

#[test]
fn restart_during_setup_recovers_unsent_text_without_sending() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    submit(&mut runtime, &mut app);
    started(&mut runtime);
    assert_eq!(app.saved_state().sessions[0].draft, "fix it");
    write(&mut app, "next draft");
    let (mut app, focus) = App::restore(app.saved_state());
    run(&mut runtime, &mut app, focus);
    let session = app.current().unwrap();
    assert_eq!(session.draft, "fix it\n\nnext draft");
    assert!(session.turns.is_empty());
    assert_eq!(step(&app), "deferred");
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn disconnect_during_setup_returns_the_unsent_prompt_when_placed() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    submit(&mut runtime, &mut app);
    let (id, _) = started(&mut runtime);
    let provider = app.backend(app.current().unwrap().id).to_owned();
    runtime.update(&mut app, Msg::Disconnected(provider, "gone".into()));
    assert!(app.current().unwrap().queued());
    let effect = finish(&mut runtime, &mut app, id, 128, "", "not a repository");
    assert_eq!(resolve(&mut runtime, &mut app, effect), Effect::None);
    assert_eq!(step(&app), "ready");
    assert_eq!(app.current().unwrap().draft, "fix it");
    assert!(app.current().unwrap().turns.is_empty());
}

#[test]
fn a_directory_without_a_commit_is_used_as_it_is() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    // Editing after Enter starts a separate draft.
    write(&mut app, "fix");
    run(&mut runtime, &mut app, Command::Submit);
    write(&mut app, "fix more");
    let (id, _) = started(&mut runtime);
    let error = "fatal: not a git repository";
    let effect = finish(&mut runtime, &mut app, id, 128, "", error);
    let effect = resolve(&mut runtime, &mut app, effect);
    let Effect::Agent(Action::Submit(submission)) = effect else {
        panic!("expected the original prompt")
    };
    assert_eq!(submission.text, "fix");
    let session = app.current().unwrap();
    assert_eq!(session.directory, Path::new("/work/app"));
    assert_eq!((&session.project, &session.setup), (&None, &None));
    assert_eq!(session.draft, "fix more");
}

#[test]
fn a_failed_worktree_keeps_the_session_to_retry_or_work_in_the_project() {
    let (mut runtime, mut app) =
        choose(r#"checkouts.create = checkouts.git({ directory = "/trees" })"#);
    submit(&mut runtime, &mut app);
    let (id, _) = started(&mut runtime);
    finish(&mut runtime, &mut app, id, 0, REPOSITORY, "");
    let (id, spec) = started(&mut runtime);
    let expected = "git worktree add --no-track -b naive/one -- /trees/app/naive-one HEAD";
    assert_eq!(spec.argv.join(" "), expected);
    let lines = ["Preparing", "fatal: disk full", "hint: try again"];
    let output = ProcessEvent::Output(Stream::Stderr, lines.map(String::from).to_vec());
    runtime.update(&mut app, Msg::Process(id, output));
    finish(&mut runtime, &mut app, id, 1, "", "");
    let (id, _) = started(&mut runtime);
    let list = listed("/trees/app/naive-one");
    let effect = finish(&mut runtime, &mut app, id, 0, &list, "");
    assert_eq!(effect, Effect::None);
    assert_eq!(step(&app), "disk full · kept /trees/app/naive-one");
    assert!(app.saved_state().sessions[0].pending);

    // Shells must not start in the project by accident.
    runtime.process_requests();
    let key = leader_callback(&parse("").unwrap().keymap, 't');
    assert_eq!(run(&mut runtime, &mut app, key), Effect::None);
    assert_eq!(
        notification(&runtime).as_deref(),
        Some("This session is not ready yet")
    );

    assert_eq!(app.current().unwrap().draft, "fix it");
    assert!(app.current().unwrap().turns.is_empty());
    run(&mut runtime, &mut app, Command::Submit);
    assert_eq!(step(&app), "Checking repository");
    let (late, _) = started(&mut runtime);
    let effect = run(&mut runtime, &mut app, here());
    let effect = resolve(&mut runtime, &mut app, effect);
    assert!(matches!(effect, Effect::Agent(Action::Submit(_))));
    assert!(!app.saved_state().sessions[0].pending);
    // The abandoned attempt changes nothing when it ends.
    let effect = finish(&mut runtime, &mut app, late, 128, "", "");
    assert_eq!(effect, Effect::None);
    assert_eq!(step(&app), "ready");
}

/// Choose the project and answer until the remotes are listed.
fn with_remotes(opts: &str, remotes: &str) -> (Runtime, App, String) {
    let (mut runtime, mut app) = choose(&format!(
        r#"checkouts.create = checkouts.git({{ directory = "/trees", {opts} }})"#
    ));
    submit(&mut runtime, &mut app);
    let (id, _) = started(&mut runtime);
    finish(&mut runtime, &mut app, id, 0, REPOSITORY, "");
    let (id, spec) = started(&mut runtime);
    assert_eq!(spec.argv, ["git", "remote"]);
    finish(&mut runtime, &mut app, id, 0, remotes, "");
    let next = runtime.process_requests();
    let [ProcessRequest::Start(id, spec)] = &next[..] else {
        panic!()
    };
    assert_eq!(id, &3);
    let command = spec.argv.join(" ");
    (runtime, app, command)
}

#[test]
fn a_worktree_can_start_at_the_latest_version_of_the_remote() {
    let (mut runtime, mut app, command) = with_remotes(r#"remote = "origin""#, "fork\norigin\n");
    assert_eq!(command, "git ls-remote --symref -- origin HEAD");
    let refs = "ref: refs/heads/trunk\tHEAD\n1234\tHEAD\n";
    finish(&mut runtime, &mut app, 3, 0, refs, "");
    let (id, spec) = started(&mut runtime);
    let refspec = "+refs/heads/trunk:refs/remotes/origin/trunk";
    let fetch = format!("git fetch --no-tags --no-write-fetch-head -- origin {refspec}");
    assert_eq!(spec.argv.join(" "), fetch);
    assert_eq!(spec.env, [("GIT_TERMINAL_PROMPT".into(), "0".into())]);
    finish(&mut runtime, &mut app, id, 0, "", "");
    let (_, spec) = started(&mut runtime);
    assert_eq!(spec.argv.last().unwrap(), "origin/trunk");
}

#[test]
fn only_a_missing_remote_falls_back_to_local_revisions() {
    let (_, _, command) = with_remotes(r#"remote = "origin""#, "origin-old\n");
    assert!(command.starts_with("git worktree add") && command.ends_with(" HEAD"));

    let opts = r#"remote = "origin", base = "dev""#;
    let (mut runtime, mut app, command) = with_remotes(opts, "origin\n");
    assert!(command.ends_with("+refs/heads/dev:refs/remotes/origin/dev"));
    finish(
        &mut runtime,
        &mut app,
        3,
        128,
        "",
        "fatal: unable to access\n",
    );
    assert!(runtime.process_requests().is_empty());
    assert_eq!(step(&app), "unable to access");
}

#[test]
fn a_side_question_waits_for_a_ready_checkout_without_losing_the_draft() {
    let (mut runtime, mut app) = choose("checkouts.create = checkouts.git()");
    runtime.compose(&mut app, 100, 16);
    write(&mut app, "/side what changed?");
    assert_eq!(run(&mut runtime, &mut app, Command::Submit), Effect::None);
    assert_eq!(app.sessions().len(), 1);
    assert_eq!(app.current().unwrap().draft, "/side what changed?");
    assert_eq!(step(&app), "deferred");
    assert!(!app.current().unwrap().queued());
    assert!(app.notice().unwrap().contains(":here"));
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn shell_first_waits_for_the_checkout_and_connects_only_when_opening_chat() {
    use naive_client::TerminalPlacement;
    let config = parse(
        r#"
        naive.g.default_tab = "shell"
        require("naive.projects").sources = { function(done) done({ "/work/app" }) end }
        require("naive.checkouts").create = function(path, done)
          done({ cwd = path .. "-checkout" })
        end
    "#,
    )
    .unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default;
    run(&mut runtime, &mut app, Command::NewSession);
    let open = press(&mut runtime, &mut app, "<CR>");
    let checkout = resolve(&mut runtime, &mut app, open);
    let Effect::Terminal(spec, TerminalPlacement::Startup) =
        resolve(&mut runtime, &mut app, checkout)
    else {
        panic!("expected the first shell");
    };
    assert_eq!(spec.cwd, PathBuf::from("/work/app-checkout"));
    app.show_terminal(spec, TerminalPlacement::Startup).unwrap();
    let session = app.current().unwrap().id;
    assert_eq!(
        run(&mut runtime, &mut app, Command::Focus(session)),
        Effect::None
    );
    let agent = window_key(&config.keymap, " ac");
    assert_eq!(
        run(&mut runtime, &mut app, agent),
        Effect::Connect(app.default_backend.clone())
    );
    assert!(!app.terminal_layout());
    assert_eq!(app.terminal_windows().count(), 1);
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn checkout_hooks_can_inspect_tabs_while_the_initial_program_waits() {
    let config = parse(
        r#"
        naive.g.default_tab = "shell"
        require("naive.projects").sources = { function(done) done({ "/work/app" }) end }
        local checkouts = require("naive.checkouts")
        checkouts.create = function(path, done) done({ cwd = path .. "-checkout" }) end
        checkouts.on_create = function(id, terminal)
          assert(terminal)
          assert(naive.tabs.current() == 1)
          assert(naive.tabs.count() == 1)
          naive.tabs.next()
          naive.g.default_tab = "agent"
          naive.sessions.prepare(id)
        end
    "#,
    )
    .unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    run(&mut runtime, &mut app, Command::NewSession);
    let open = press(&mut runtime, &mut app, "<CR>");
    let checkout = resolve(&mut runtime, &mut app, open);
    let Effect::Terminal(spec, placement) = resolve(&mut runtime, &mut app, checkout) else {
        panic!("expected the first shell");
    };
    app.show_terminal(spec, placement).unwrap();
    runtime
        .lua
        .load("assert(naive.tabs.shell_only(1))")
        .exec()
        .unwrap();
}
