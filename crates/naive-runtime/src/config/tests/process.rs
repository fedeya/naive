use super::*;
use naive_client::{ProcessInput, ProcessSpec, Stream};

fn start(runtime: &mut Runtime) -> Vec<(u64, ProcessSpec)> {
    let requests = runtime.process_requests().into_iter();
    requests
        .map(|request| match request {
            ProcessRequest::Start(id, spec) => (id, spec),
            other => panic!("unexpected request {other:?}"),
        })
        .collect()
}

fn setup(source: &str) -> (Runtime, App, Command) {
    let config = parse(source).unwrap();
    let key = window_key(&config.keymap, "P");
    (config.runtime, App::default(), key)
}

fn exit(id: u64, stdout: &str, error: Option<&str>) -> Msg {
    let result = ProcessResult {
        code: error.is_none().then_some(0),
        stdout: stdout.into(),
        error: error.map(Into::into),
        ..Default::default()
    };
    Msg::Process(id, ProcessEvent::Exited(result))
}

#[test]
fn a_file_can_replace_piped_input() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          assert(not pcall(naive.system, {"cat"}, {stdin = "x", stdin_path = "/clip"}))
          naive.system({"cat"}, {stdin_path = "/clip", binary = true})
        end)
        "#,
    );
    run(&mut runtime, &mut app, key);
    let started = start(&mut runtime);
    let [(_, spec)] = &started[..] else { panic!() };
    assert_eq!(spec.stdin, Some(ProcessInput::File("/clip".into())));
    assert!(spec.binary);
}

#[test]
fn a_dialog_can_follow_a_process_and_stop_it() {
    let (mut runtime, mut app, key) = setup(
        r#"
        local ui = require("naive.ui")
        naive.keymap.set("n", "P", function()
          local lines, process = {}, nil
          process = naive.system({ "make", "all" }, {
            cwd = "~/app", env = { CI = "1" }, stdin = "y", timeout = 1500,
            on_stdout = function(more)
              for _, line in ipairs(more) do lines[#lines + 1] = line end
              ui.redraw()
            end,
          }, function(result)
            lines[#lines + 1] = "code " .. result.code .. result.stdout
            ui.redraw()
          end)
          naive.ui.float({
            mode = "normal",
            keys = { n = { x = function() process:kill() end } },
            render = function()
              return { width = 20, height = 5, view = ui.text(table.concat(lines, "|")) }
            end,
          })
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let started = start(&mut runtime);
    let [(id, spec)] = &started[..] else { panic!() };
    assert_eq!(spec.argv, ["make", "all"]);
    assert_eq!(spec.cwd.as_deref(), Some(Path::new("~/app")));
    assert_eq!(spec.env, [("CI".into(), "1".into())]);
    assert_eq!(spec.stdin, Some(ProcessInput::Text("y".into())));
    assert_eq!(spec.timeout.unwrap().as_millis(), 1500);
    assert!(spec.stream_stdout && !spec.stream_stderr);

    let lines = vec!["one".into(), "two".into()];
    let output = ProcessEvent::Output(Stream::Stdout, lines);
    assert!(runtime.update(&mut app, Msg::Process(*id, output)).redraw);
    press(&mut runtime, &mut app, "x");
    assert_eq!(runtime.process_requests(), [ProcessRequest::Kill(*id)]);
    assert!(runtime.update(&mut app, exit(*id, "", None)).redraw);
    let view = runtime.float(&mut app, 80, 24).unwrap();
    let FloatNode::Text { lines, .. } = &view.views[0].1 else {
        panic!()
    };
    assert_eq!(lines[0].spans[0].text, "one|two|code 0");
    runtime.update(&mut app, exit(*id, "", Some("late")));
    assert!(app.notice().is_none());
}

#[test]
fn a_plugin_can_write_at_start_and_again_after_a_reply() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local child
          child = naive.system({ "server" }, {
            stdin = true,
            on_stdout = function(lines)
              child:write(lines[1] .. "\n")
              child:close_stdin()
            end,
          }, function(result) naive.notify(result.stdout) end)
          child:write("hello\n")
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let requests = runtime.process_requests();
    let [ProcessRequest::Start(id, spec), write] = &requests[..] else {
        panic!()
    };
    assert_eq!(spec.stdin, Some(ProcessInput::Pipe));
    assert_eq!(write, &ProcessRequest::Write(*id, "hello\n".into()));
    let reply = ProcessEvent::Output(Stream::Stdout, vec!["ready".into()]);
    runtime.update(&mut app, Msg::Process(*id, reply));
    assert_eq!(
        runtime.process_requests(),
        [
            ProcessRequest::Write(*id, "ready\n".into()),
            ProcessRequest::CloseStdin(*id)
        ]
    );
    runtime.update(&mut app, exit(*id, "finished", None));
    assert_eq!(notification(&runtime).as_deref(), Some("finished"));
}

#[test]
fn interactive_input_requires_a_handle_and_a_pipe() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          assert(not pcall(naive.system, { "cat" }, { stdin = true }))
          local child = naive.system({ "cat" }, { stdin = "once" }, function() end)
          assert(not pcall(child.write, child, "extra"))
          assert(not pcall(child.close_stdin, child))
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    assert!(app.notice().is_none());
    assert_eq!(start(&mut runtime).len(), 1);
}

#[test]
fn process_failures_are_reported_without_closing_the_dialog_in_use() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.system({ "missing" }, {}, function(r) naive.notify(r.error) end)
          naive.system({ "broken" }, {}, function() error("bad callback") end)
          naive.ui.select({ "one" }, {}, function() end)
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let started = start(&mut runtime);
    runtime.update(
        &mut app,
        exit(started[0].0, "", Some("missing · not found")),
    );
    assert_eq!(
        notification(&runtime).as_deref(),
        Some("missing · not found")
    );
    runtime.update(&mut app, exit(started[1].0, "", None));
    assert!(app.notice().unwrap().contains("bad callback"));
    assert!(app.float().is_some());
}

#[test]
fn a_failed_callback_starts_no_process() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.system({ "never" }, {}, function() end)
          error("failed first")
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    assert!(app.notice().unwrap().contains("failed first"));
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn projects_follow_open_sessions_then_each_source_without_repeating() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/work/open".into());
    run(&mut runtime, &mut app, Command::NewSession);
    let zoxide = "/often\n/work/open\n/work/zeta\n";
    let roots = ["/work/zeta", "/work/new", "/work/alpha"];
    discovered(&mut runtime, &mut app, 1, zoxide, &roots);
    let rows = shown(&mut runtime, &mut app).rows;
    let rows: Vec<_> = rows.iter().filter(|r| !r.contains("No project")).collect();
    let expected = [
        "/work/open",
        "/often",
        "/work/zeta",
        "/work/alpha",
        "/work/new",
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, path) in rows.iter().zip(expected) {
        assert!(row.ends_with(path), "{row}");
    }
}

#[test]
fn project_sources_can_be_replaced_from_lua() {
    let config = parse(
        r#"
        local projects = require("naive.projects")
        projects.sources = {
          projects.command({ "ghq", "list", "--full-path" }),
          function(done) done({ "/fixed" }) end,
        }"#,
    )
    .unwrap();
    let (mut runtime, mut app) = (config.runtime, App::default());
    assert_eq!(
        run(&mut runtime, &mut app, Command::NewSession),
        Effect::None
    );
    press(&mut runtime, &mut app, "<CR>");
    let old = start(&mut runtime);
    run(&mut runtime, &mut app, Command::NewSession);
    assert_eq!(
        runtime
            .update(&mut app, exit(old[0].0, "/ghq", None))
            .single(),
        Effect::None
    );
    assert!(app.float().is_some());
    let new = start(&mut runtime);
    assert_eq!(new[0].1.argv[0], "ghq");
    runtime.update(&mut app, exit(new[0].0, "/ghq\n", None));
    let rows = shown(&mut runtime, &mut app).rows;
    assert_eq!(rows.len(), 3);
    assert!(rows[0].ends_with("/ghq"));
    assert!(rows[1].contains("No project"));
    assert!(rows[2].ends_with("/fixed"));
}

#[test]
fn sequential_actions_resume_with_fresh_state_after_sleep_and_process_exit() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.sleep(0)
          local first = naive.system({ "first" })
          naive.keymap.set("n", "<C-e>", function() naive.notify(first.stdout) end)
          local second = naive.system({ "second", first.stdout })
          naive.notify(second.error)
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    assert!(
        runtime
            .next_timer()
            .is_some_and(|due| due <= std::time::Instant::now())
    );
    assert!(start(&mut runtime).is_empty());
    runtime.update(&mut app, Msg::Timer);
    assert!(
        !runtime
            .next_timer()
            .is_some_and(|due| due <= std::time::Instant::now())
    );
    let first = start(&mut runtime);
    assert_eq!(first.len(), 1);
    assert_eq!(app.keymap.control('e'), None);
    app.open("/different".into());
    runtime.update(&mut app, exit(first[0].0, "argument", None));
    let second = start(&mut runtime);
    assert_eq!(second[0].1.argv, ["second", "argument"]);
    assert_eq!(second[0].1.cwd.as_deref(), Some(Path::new("/different")));
    runtime.update(&mut app, exit(second[0].0, "", Some("timed out")));
    assert_eq!(notification(&runtime).as_deref(), Some("timed out"));
    let Some(Binding::Callback(id)) = app.keymap.control('e') else {
        panic!("missing shortcut after resume")
    };
    run(&mut runtime, &mut app, Command::Callback(id));
    assert_eq!(notification(&runtime).as_deref(), Some("argument"));
}

#[test]
fn concurrent_processes_return_in_input_order() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local a, b = naive.task.all({
            function() return naive.system({ "first" }).stdout end,
            function() return naive.system({ "second" }).stdout end,
          })
          naive.notify(a .. b)
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let jobs = start(&mut runtime);
    assert_eq!(jobs.len(), 2);
    runtime.update(&mut app, exit(jobs[1].0, "b", None));
    assert!(app.notice().is_none());
    runtime.update(&mut app, exit(jobs[0].0, "a", None));
    assert_eq!(notification(&runtime).as_deref(), Some("ab"));
}

#[test]
fn racing_processes_kills_the_loser_and_ignores_its_exit() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local first = naive.task.race({
            function() return naive.system({ "slow" }) end,
            function() return naive.system({ "fast" }) end,
          })
          naive.notify(first.stdout)
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let jobs = start(&mut runtime);
    runtime.update(&mut app, exit(jobs[1].0, "winner", None));
    assert_eq!(
        runtime.process_requests(),
        [ProcessRequest::Kill(jobs[0].0)]
    );
    assert_eq!(notification(&runtime).as_deref(), Some("winner"));
    runtime.update(&mut app, exit(jobs[0].0, "late", None));
    assert_eq!(notification(&runtime).as_deref(), Some("winner"));
}

#[test]
fn unhandled_task_errors_still_stop_running_siblings() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.task.all({
            function() naive.system({ "slow" }) end,
            function() naive.sleep(0) error("group failed") end,
          })
        end)"#,
    );
    run(&mut runtime, &mut app, key);
    let jobs = start(&mut runtime);
    runtime.update(&mut app, Msg::Timer);
    assert!(app.notice().unwrap().contains("group failed"));
    runtime.update(&mut app, Msg::Timer);
    assert_eq!(
        runtime.process_requests(),
        [ProcessRequest::Kill(jobs[0].0)]
    );
}

#[test]
fn discovery_and_history_can_be_awaited_from_an_action() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local projects = naive.projects.list()
          naive.sessions.load(1)
          local paths = naive.projects.scan()
          naive.notify(projects[2].path .. paths[1])
        end)"#,
    );
    app.open("/current".into());
    run(&mut runtime, &mut app, key);
    discovered(&mut runtime, &mut app, 1, "/frequent\n", &[]);
    discovered(&mut runtime, &mut app, 2, "", &["/root"]);
    assert_eq!(notification(&runtime).as_deref(), Some("/frequent/root"));
}

#[test]
fn process_completion_can_install_a_shortcut() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.system({ "git", "status" }, {}, function(result)
            if result.code == 0 then
              naive.keymap.set("n", "<C-e>", function() naive.notify("Loaded") end)
            end
          end)
        end)
        "#,
    );
    run(&mut runtime, &mut app, key);
    let id = start(&mut runtime)[0].0;
    assert_eq!(app.keymap.control('e'), None);
    runtime.update(&mut app, exit(id, "", None));
    let Some(Binding::Callback(id)) = app.keymap.control('e') else {
        panic!("missing shortcut")
    };
    run(&mut runtime, &mut app, Command::Callback(id));
    assert_eq!(notification(&runtime).as_deref(), Some("Loaded"));
}

#[test]
fn update_waits_for_each_process_before_requesting_restart() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.executable = "/src/target/debug/naive"
        local update = require("naive.update")
        naive.keymap.set("n", "P", function() update(false) end)
        "#,
    );
    assert_eq!(run(&mut runtime, &mut app, key), Effect::None);
    for (step, output) in [("status", "## main\n"), ("pull", ""), ("build", "")] {
        let jobs = start(&mut runtime);
        let [(id, spec)] = &jobs[..] else { panic!() };
        assert_eq!(spec.argv[1], step);
        assert_eq!(spec.cwd.as_deref(), Some(Path::new("/src")));
        let effect = runtime.update(&mut app, exit(*id, output, None)).single();
        if step == "build" {
            assert_eq!(
                effect,
                Effect::Restart {
                    force: false,
                    data: None
                }
            );
        } else {
            assert_eq!(effect, Effect::None);
        }
    }
}

#[tokio::test]
async fn binary_output_can_be_decoded_and_shared_between_workspace_panes() {
    use naive_ui::Workspace;
    let (mut runtime, mut app, key) = setup(
        r#"
        local ui = naive.ui
        naive.keymap.set("n", "P", function()
          naive.system({ "screenshot" }, { binary = true }, function(result)
            assert(result.stdout:find(string.char(255), 1, true))
            local lines = ui.image_rows(naive.image.decode(result.stdout), 4, 2)
            assert(#lines == 2)
            lines[1][1] = ui.span("  ")
            local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"images")
            b:replace{{id="a",lines={{id="1",text="  "},{id="2",text=""}}}}
            ui.root(function()
              return ui.row {
                ui.text(lines),
                ui.document{key="images",buffer=b,decorate=function(pos) return lines[tonumber(pos.line)] end}
              }
            end)
          end)
        end)
        "#,
    );
    app.open("/a".into());
    run(&mut runtime, &mut app, key);
    let started = start(&mut runtime);
    let [(id, spec)] = &started[..] else { panic!() };
    assert!(!spec.stream_stdout);
    let bytes = b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    runtime.update(
        &mut app,
        Msg::Process(
            *id,
            ProcessEvent::Exited(ProcessResult {
                code: Some(0),
                stdout: bytes.to_vec(),
                ..Default::default()
            }),
        ),
    );
    assert!(runtime.workers_pending());
    let msg = tokio::time::timeout(std::time::Duration::from_secs(5), runtime.worker_ready())
        .await
        .unwrap();
    runtime.update(&mut app, msg);
    assert!(!runtime.workers_pending());
    let panes = runtime.compose(&mut app, 40, 8);
    let lines = &panes[0].text().unwrap().lines;
    let list = &panes[1].document().unwrap().rows;
    assert_eq!(list[0].line.spans[0].text, "  ");
    for index in 0..2 {
        let (column, text) = &lines[index].graphics[0];
        assert_eq!(*column, if index == 0 { 2 } else { 0 });
        let row = &list[index].line.graphics[0].1;
        assert!(std::sync::Arc::ptr_eq(text, row));
        assert_eq!(row.index as usize, index);
        assert_eq!(row.cells.len(), 4);
        assert!(row.graphic.is_some());
    }
}

#[test]
fn draining_host_effects_preserves_future_lua_deadlines() {
    use std::time::Instant;

    let mut rt = parse_config(
        r#"
        fired = false
        naive.defer(60000, function() fired = true end)
        "#,
        None,
        Role::Client,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let deadline = rt.next_timer().unwrap();
    assert!(deadline > Instant::now());
    rt.emit(Effect::Discover(7));
    assert!(rt.next_timer().unwrap() <= Instant::now());
    assert_eq!(
        rt.update(&mut app, Msg::Timer).single(),
        Effect::Discover(7)
    );
    assert!(!rt.lua.globals().get::<bool>("fired").unwrap());
    assert_eq!(rt.next_timer(), Some(deadline));
    rt.expire_next_timer();
    rt.update(&mut app, Msg::Timer);
    assert!(rt.lua.globals().get::<bool>("fired").unwrap());
}

#[test]
fn background_work_is_quiet_until_a_notification_or_error() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.defer(0, function()
            naive.system({"git"}, {}, function()
              naive.system({"gh"}, {}, function()
                naive.notify("Updated")
              end)
            end)
          end)
        end)
    "#,
    );
    run(&mut rt, &mut app, key);
    assert!(!rt.update(&mut app, Msg::Timer).redraw);
    let id = start(&mut rt)[0].0;
    assert!(!rt.update(&mut app, exit(id, "", None)).redraw);
    let id = start(&mut rt)[0].0;
    assert!(rt.update(&mut app, exit(id, "", None)).redraw);
    assert_eq!(notification(&rt).as_deref(), Some("Updated"));
    rt.lua
        .load("naive.defer(0, function() error('failed') end)")
        .exec()
        .unwrap();
    assert!(rt.update(&mut app, Msg::Timer).redraw);
    assert!(app.notice().unwrap().contains("failed"));
}

#[test]
fn a_quiet_callback_preserves_a_pending_layout_change() {
    use naive_ui::Workspace;
    let (mut rt, mut app, key) = setup(
        r#"
        local ui = naive.ui
        local label = "before"
        builds = 0
        ui.root(function()
          builds = builds + 1
          return ui.text(label)
        end)
        naive.keymap.set("n", "P", function()
          naive.defer(0, function()
            label = "after"
            ui.redraw()
            ui.redraw()
            naive.defer(0, function() naive.after_action(function() end) end)
          end)
        end)
        "#,
    );
    app.open("/a".into());
    run(&mut rt, &mut app, key);
    rt.compose(&mut app, 40, 8);
    let builds = rt.lua.globals().get::<usize>("builds").unwrap();
    assert!(rt.update(&mut app, Msg::Timer).redraw);
    assert!(!rt.update(&mut app, Msg::Timer).redraw);
    let panel = rt.compose(&mut app, 40, 8)[0].id;
    let lines = app.panels.get(panel).unwrap().lines().unwrap();
    assert_eq!(lines, &["after"]);
    assert_eq!(rt.lua.globals().get::<usize>("builds").unwrap(), builds + 1);
    assert!(!rt.update(&mut app, Msg::Timer).redraw);
    rt.compose(&mut app, 40, 8);
    assert_eq!(rt.lua.globals().get::<usize>("builds").unwrap(), builds + 1);
}

#[test]
fn deferred_dialog_actions_request_frames_automatically() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.defer(0, function()
            naive.ui.float({ view = naive.ui.text("Dialog"), width = 12, height = 2 })
            naive.defer(0, naive.ui.close)
          end)
        end)
        "#,
    );
    run(&mut rt, &mut app, key);
    assert!(rt.update(&mut app, Msg::Timer).redraw);
    assert!(app.float().is_some());
    assert!(rt.update(&mut app, Msg::Timer).redraw);
    assert!(app.float().is_none());
}

#[tokio::test]
async fn file_search_wakes_without_timers_and_drops_cancelled_waiters() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("needle.txt"), "").unwrap();
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
            local search = naive.fs.index(root)
            local first = naive.task.spawn(function()
                search("cancelled", 1)
                stale = true
            end)
            first:cancel()
            found = search("needle", 1)[1]
        end)
    "#,
    );
    runtime.lua.globals().set("root", dir.path()).unwrap();
    let before = runtime.next_timer();
    run(&mut runtime, &mut app, key);
    assert_eq!(runtime.next_timer(), before);
    assert!(runtime.workers_pending());
    let msg = tokio::time::timeout(std::time::Duration::from_secs(5), runtime.worker_ready())
        .await
        .unwrap();
    runtime.update(&mut app, msg);
    assert!(!runtime.workers_pending());
    runtime
        .lua
        .load("assert(found == 'needle.txt' and not stale)")
        .exec()
        .unwrap();
}

#[test]
fn conflicting_navigation_rejects_the_action_before_editing() {
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n","P",function()
            naive.sessions.edit()
            naive.sessions.focus(1)
            naive.projects.scan(function() end)
        end)
    "#,
    );
    app.open("/work".into());
    app.dispatch(Command::Normal);
    let update = runtime.update(&mut app, Msg::Command(key));
    assert!(update.effects.is_empty());
    assert!(app.notice().unwrap().contains("Cannot focus a session"));
    assert_eq!(app.mode(), Mode::Normal);
}

#[tokio::test]
async fn pending_worker_keeps_a_temporary_file_index_alive() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..256 {
        std::fs::create_dir(dir.path().join(i.to_string())).unwrap();
    }
    std::fs::write(dir.path().join("needle.txt"), "").unwrap();
    let (mut runtime, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
            found = naive.fs.index(root)("needle", 1)[1]
        end)
    "#,
    );
    runtime.lua.globals().set("root", dir.path()).unwrap();
    run(&mut runtime, &mut app, key);
    assert!(runtime.workers_pending());
    runtime.lua.gc_collect().unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(5), runtime.worker_ready())
        .await
        .unwrap();
    runtime.update(&mut app, msg);
    assert!(!runtime.workers_pending());
    let found = runtime
        .lua
        .globals()
        .get::<Option<String>>("found")
        .unwrap();
    assert_eq!(found.as_deref(), Some("needle.txt"), "{:?}", app.notice());
}
