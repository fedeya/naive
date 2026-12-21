use super::*;
use naive_client::{App, Binding, Command, Effect, Mode, Msg, PendingKeys};

#[test]
fn inactive_dimming_accepts_zero_and_rejects_invalid_strengths() {
    for dim in [0.0, 0.25, 1.0] {
        let config = parse(&format!("naive.g.inactive_dim = {dim}")).unwrap();
        assert_eq!(config.appearance.inactive_dim, dim);
    }
    for value in ["-0.1", "1.1", "0/0", "false"] {
        assert!(parse(&format!("naive.g.inactive_dim = {value}")).is_err());
    }
}

#[test]
fn missing_init_keeps_defaults_and_lua_can_remap_them() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    let mut pending = PendingKeys::default();
    let defaults = Source::Default(file.clone()).load().unwrap();
    assert!(defaults.title_model.is_none());
    let defaults = defaults.keymap;
    assert_eq!(pending.push(&defaults, ' '), None);
    assert_eq!(pending.push(&defaults, 'p'), Some(Binding::Pick));
    fs::write(
        &file,
        r#"
        naive.keymap.del("n", "<leader>p")
        naive.keymap.set("n", "<leader>f", "projects.pick")
        naive.keymap.del("n", "<leader>n")
        naive.keymap.set("n", "<leader>c", "sessions.new")
        naive.g.mapleader = ","
        naive.g.title_model = "example-model"
    "#,
    )
    .unwrap();
    let config = load_file(&file).unwrap();
    assert_eq!(config.title_model.as_deref(), Some("example-model"));
    let map = config.keymap;
    assert_eq!(map.hint(Binding::Pick), Some(",f"));
    assert_eq!(map.hint(Binding::NewSession), Some(",c"));
    for ch in " p,p,n".chars() {
        assert_eq!(pending.push(&map, ch), None);
    }
    assert_eq!(pending.push(&map, ','), None);
    assert_eq!(pending.push(&map, 'c'), Some(Binding::NewSession));
    assert_eq!(pending.push(&map, ','), None);
    assert_eq!(pending.push(&map, 'f'), Some(Binding::Pick));
    assert_eq!(pending.push(&map, ','), None);
    assert_eq!(pending.push(&map, ','), Some(Binding::Alternate));
}

#[test]
fn lua_can_use_arbitrary_normal_sequences_without_a_leader() {
    let map = parse(
        r#"
        naive.keymap.set("n", "gpp", "projects.pick")
        naive.keymap.set("n", "q", "sessions.alternate")
    "#,
    )
    .unwrap()
    .keymap;
    let mut pending = PendingKeys::default();
    assert_eq!(pending.push(&map, 'g'), None);
    assert_eq!(pending.push(&map, 'p'), None);
    assert_eq!(pending.push(&map, 'p'), Some(Binding::Pick));
    assert_eq!(pending.push(&map, 'q'), Some(Binding::Alternate));
    assert_eq!(map.hint(Binding::Quit), None);
}

#[test]
fn panel_bindings_accept_control_chords_and_normal_sequences() {
    let map = parse(
        r#"
        naive.keymap.del("n", "<C-h>")
        naive.keymap.set("n", "<C-b>", "panels.left")
        naive.keymap.set("n", "<leader>r", "panels.right")
    "#,
    )
    .unwrap()
    .keymap;
    use naive_client::Direction;
    assert_eq!(map.control('h'), None);
    let left = Binding::Panel(Direction::Left);
    assert_eq!(map.control('b'), Some(left));
    assert_eq!(map.hint(left), Some("Ctrl-b"));
    let mut keys = PendingKeys::default();
    assert_eq!(keys.push(&map, ' '), None);
    assert_eq!(keys.push(&map, 'r'), Some(Binding::Panel(Direction::Right)));
}

#[test]
fn lua_panels_get_distinct_ids_even_when_their_content_matches() {
    let config = parse(
        r#"
        local spec = { title = "Notes", text = "One\nTwo" }
        local a = naive.ui.panel(spec)
        local b = naive.ui.panel(spec)
        assert(type(a) == "number" and a ~= b)
    "#,
    )
    .unwrap();
    let panels: Vec<_> = config
        .panels
        .iter()
        .filter(|(_, p)| p.title == "Notes")
        .collect();
    assert_eq!(panels.len(), 2);
    assert_ne!(panels[0].0, panels[1].0);
    assert_eq!(panels[0].1.lines.as_ref().unwrap(), &["One", "Two"]);
}

#[test]
fn bad_config_reports_the_init_file_before_raw_mode() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    for bad in [
        r#"naive.g.mapleader = """#,
        r#"naive.g.mapleader = "xx""#,
        r#"naive.keymap.set("n", "p", "unknown")"#,
        r#"naive.keymap.set("i", "p", "projects.pick")"#,
        r#"naive.g.title_model = "" "#,
        r#"naive.ui.panel { title = "Bad\ntitle", text = "" }"#,
        r#"naive.ui.panel { title = "Missing text" }"#,
        "not valid lua",
    ] {
        fs::write(&file, bad).unwrap();
        let e = load_file(&file).err().expect("configuration must fail");
        assert!(e.to_string().contains("init.lua"));
    }
}

fn run(runtime: &mut Runtime, app: &mut App, cmd: Command) -> Effect {
    runtime.update(app, Msg::Command(cmd)).effect
}

#[test]
fn callbacks_keep_state_and_return_original_items_even_with_duplicate_labels() {
    let mut config = parse(
        r##"
        local calls = 0
        naive.keymap.set("n", "<leader>p", function()
          calls = calls + 1
          local a, b = { id = 1 }, { id = 2 }
          naive.ui.select({a, b}, {
            prompt = "Review",
            format_item = function(item) return "Issue", "#" .. item.id end,
            filter = function(items, query)
              if query == "reverse" then return {b, a} end
              return items
            end,
          }, function(item)
            if item then assert(item == b) end
            naive.notify(calls .. "/" .. (item and item.id or "cancel"))
          end)
        end)
    "##,
    )
    .unwrap();
    let mut app = App::default();
    let mut keys = PendingKeys::default();
    assert_eq!(keys.push(&config.keymap, ' '), None);
    let Some(Binding::Callback(id)) = keys.push(&config.keymap, 'p') else {
        panic!()
    };
    let runtime = &mut config.runtime;
    run(runtime, &mut app, Command::Callback(id));
    assert_eq!(app.picker().unwrap().prompt, "Review");
    run(runtime, &mut app, Command::Filter("reverse".into()));
    assert_eq!(app.picker().unwrap().rows[0].detail, "#2");
    run(runtime, &mut app, Command::Choose(0));
    assert_eq!(app.notice(), Some("1/2"));
    assert!(app.picker().is_none());
    run(runtime, &mut app, Command::Callback(id));
    run(runtime, &mut app, Command::DismissPicker);
    assert_eq!(app.notice(), Some("2/cancel"));
    assert!(app.picker().is_none());
}

#[test]
fn replacement_selector_from_config_module_handles_both_stock_actions() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("lua")).unwrap();
    fs::write(
        dir.path().join("lua/my_picker.lua"),
        r#"
        return function(source, opts, choose)
          assert(type(source) == "function")
          naive.ui.picker({
            prompt = "My " .. opts.action,
            rows = function(query) return {{ label = "Go " .. query }} end,
            choose = function(index)
              if index then choose({ path = "/custom" }) end
            end,
          })
        end
    "#,
    )
    .unwrap();
    let init = dir.path().join("init.lua");
    fs::write(&init, r#"naive.ui.select = require("my_picker")"#).unwrap();
    let mut runtime = load_file(&init).unwrap().runtime;
    let mut app = App::default();
    for (id, cmd, prompt, mode) in [
        (1, Command::Pick, "My open", Mode::Normal),
        (2, Command::NewSession, "My create", Mode::Insert),
    ] {
        assert_eq!(run(&mut runtime, &mut app, cmd), Effect::None);
        assert_eq!(app.picker().unwrap().prompt, prompt);
        run(&mut runtime, &mut app, Command::Filter("now".into()));
        assert_eq!(app.picker().unwrap().rows[0].label, "Go now");
        assert_eq!(
            run(&mut runtime, &mut app, Command::Confirm),
            Effect::Open(id, "/custom".into())
        );
        let update = runtime.update(&mut app, Msg::Resolved(id, Ok("/custom".into())));
        assert!(update.persist);
        assert_eq!(app.mode(), mode);
        assert_eq!(app.sessions().len(), id as usize);
    }
}

#[test]
fn project_discovery_keeps_open_projects_first_and_preserves_distinct_paths() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/z/app".into());
    assert_eq!(
        run(&mut runtime, &mut app, Command::Pick),
        Effect::Discover(1)
    );
    let paths = ["/z/app", "/a/Beta", "/a/app", "/c/alpha", "/a/app"];
    runtime.update(&mut app, Msg::Discovered(1, paths.map(Into::into).to_vec()));
    let rows = &app.picker().unwrap().rows;
    assert_eq!(
        rows.iter().map(|r| r.detail.as_str()).collect::<Vec<_>>(),
        ["/z/app", "/c/alpha", "/a/app", "/a/Beta"]
    );
    assert!(rows[0].marked && !rows[2].marked);
    run(&mut runtime, &mut app, Command::Filter("APP".into()));
    assert_eq!(app.picker().unwrap().rows.len(), 2);
    assert_eq!(
        run(&mut runtime, &mut app, Command::Choose(1)),
        Effect::Open(2, "/a/app".into())
    );
}

#[test]
fn explicit_paths_can_open_before_discovery_and_retry_after_failure() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    assert_eq!(
        run(&mut runtime, &mut app, Command::NewSession),
        Effect::Discover(1)
    );
    run(&mut runtime, &mut app, Command::Filter("~/pro/app".into()));
    assert_eq!(
        run(&mut runtime, &mut app, Command::Confirm),
        Effect::Open(2, "~/pro/app".into())
    );
    assert!(!runtime.update(&mut app, Msg::Discovered(1, vec![])).redraw);
    runtime.update(&mut app, Msg::Resolved(2, Err("missing".into())));
    assert!(app.notice().unwrap().contains("missing"));
    assert_eq!(app.picker().unwrap().query, "~/pro/app");
    run(&mut runtime, &mut app, Command::Filter("./app".into()));
    assert_eq!(
        run(&mut runtime, &mut app, Command::Confirm),
        Effect::Open(3, "./app".into())
    );
    run(&mut runtime, &mut app, Command::DismissPicker);
    assert!(
        !runtime
            .update(&mut app, Msg::Resolved(3, Ok("/app".into())))
            .redraw
    );
    assert!(app.current().is_none());
}

#[test]
fn enter_before_discovery_uses_only_the_matching_live_picker() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    run(&mut runtime, &mut app, Command::NewSession);
    run(&mut runtime, &mut app, Command::Confirm);
    run(&mut runtime, &mut app, Command::DismissPicker);
    run(&mut runtime, &mut app, Command::Pick);
    run(&mut runtime, &mut app, Command::Filter("ñ".into()));
    run(&mut runtime, &mut app, Command::Confirm);
    assert!(
        !runtime
            .update(&mut app, Msg::Discovered(1, vec!["/old".into()]))
            .redraw
    );
    let update = runtime.update(&mut app, Msg::Discovered(2, vec!["/a".into(), "/Ñ".into()]));
    assert_eq!(update.effect, Effect::Open(3, "/Ñ".into()));
    runtime.update(&mut app, Msg::Resolved(3, Ok("/Ñ".into())));
    assert_eq!(app.mode(), Mode::Normal);
}

#[test]
fn lua_errors_do_not_apply_pending_opens_or_break_the_next_callback() {
    let mut config = parse(
        r#"
        local n = 0
        naive.keymap.set("n", "<C-b>", function()
          n = n + 1
          if n == 1 then
            naive.projects.open("/never")
            error("bad plugin")
          end
          naive.ui.panel({title = "OK", text = "works"})
          naive.notify("recovered")
        end)
    "#,
    )
    .unwrap();
    let Some(Binding::Callback(id)) = config.keymap.control('b') else {
        panic!()
    };
    let mut app = App::default();
    let runtime = &mut config.runtime;
    assert_eq!(run(runtime, &mut app, Command::Callback(id)), Effect::None);
    assert!(app.notice().unwrap().contains("bad plugin"));
    run(runtime, &mut app, Command::Callback(id));
    assert_eq!(app.notice(), Some("recovered"));
    assert!(app.panels.iter().any(|(_, p)| p.title == "OK"));
}

#[test]
fn async_source_can_build_a_custom_selector_after_input_arrives() {
    let mut config = parse(
        r#"
        naive.keymap.set("n", "f", function()
          naive.projects.list(function(projects)
            naive.ui.select(projects, {
              format_item = function(p) return p.name end,
            }, function(p) naive.notify(p and p.path or "cancel") end)
          end)
        end)
    "#,
    )
    .unwrap();
    let Some(Binding::Callback(id)) = PendingKeys::default().push(&config.keymap, 'f') else {
        panic!()
    };
    let mut app = App::default();
    let runtime = &mut config.runtime;
    assert_eq!(
        run(runtime, &mut app, Command::Callback(id)),
        Effect::Discover(1)
    );
    run(runtime, &mut app, Command::Filter("bet".into()));
    run(runtime, &mut app, Command::Confirm);
    runtime.update(
        &mut app,
        Msg::Discovered(1, vec!["/alpha".into(), "/beta".into()]),
    );
    assert_eq!(app.notice(), Some("/beta"));
    assert!(app.picker().is_none());
}

fn leader_callback(map: &Keymap, ch: char) -> Command {
    let mut keys = PendingKeys::default();
    assert!(keys.push(map, ' ').is_none());
    let Some(Binding::Callback(id)) = keys.push(map, ch) else {
        panic!("expected a Lua callback")
    };
    Command::Callback(id)
}

#[test]
fn terminal_shortcuts_preserve_the_agent_draft_and_reuse_live_processes() {
    let mut config = parse("").unwrap();
    let mut app = App::default();
    app.open("/project".into());
    app.dispatch(Command::Insert);
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: "unsent".into(),
    });
    app.dispatch(Command::Normal);
    let state = app.saved_state();
    for (id, key, argv) in [(1, 't', vec![]), (2, 'e', vec!["nvim", "."])] {
        let action = leader_callback(&config.keymap, key);
        assert_eq!(
            run(&mut config.runtime, &mut app, action),
            Effect::Open(id, "/project".into())
        );
        let result = config
            .runtime
            .update(&mut app, Msg::Resolved(id, Ok("/project".into())));
        assert!(!result.persist);
        let Effect::Terminal(spec, None) = result.effect else {
            panic!()
        };
        assert_eq!(spec.argv, argv);
        app.show_terminal(spec, None).unwrap();
        app.dispatch(Command::ToggleTerminal);
    }
    assert_eq!(app.terminals().len(), 2);
    let action = leader_callback(&config.keymap, 'o');
    assert_eq!(
        run(&mut config.runtime, &mut app, action),
        Effect::Discover(3)
    );
    config
        .runtime
        .update(&mut app, Msg::Discovered(3, vec!["/project".into()]));
    assert_eq!(app.picker().unwrap().rows.len(), 2);
    let shell = app.terminals()[1].spec.clone();
    assert_eq!(
        run(&mut config.runtime, &mut app, Command::Choose(1)),
        Effect::Terminal(shell.clone(), None)
    );
    app.show_terminal(shell.clone(), None).unwrap();
    assert_eq!(app.terminals().len(), 2);
    assert_eq!(app.terminal(), Some(&shell));
    app.terminal_exited(&shell);
    assert!(app.terminal().is_none());
    assert_eq!(app.saved_state(), state);
}

#[test]
fn open_folder_in_neovim_without_creating_an_agent_session() {
    let mut config = parse("").unwrap();
    let mut app = App::default();
    let action = leader_callback(&config.keymap, 'o');
    run(&mut config.runtime, &mut app, action);
    run(
        &mut config.runtime,
        &mut app,
        Command::Filter("~/.config".into()),
    );
    assert_eq!(
        run(&mut config.runtime, &mut app, Command::Confirm),
        Effect::Open(2, "~/.config".into())
    );
    let update = config
        .runtime
        .update(&mut app, Msg::Resolved(2, Ok("/home/user/.config".into())));
    let Effect::Terminal(spec, None) = update.effect else {
        panic!()
    };
    assert_eq!(spec.argv, ["nvim", "."]);
    app.show_terminal(spec, None).unwrap();
    assert!(app.saved_state().sessions.is_empty());
    assert!(app.picker().is_none());
}

#[test]
fn invalid_default_backend_is_a_configuration_error() {
    assert!(parse("naive.g.backend = 'missing'").is_err());
    assert!(parse("naive.backends.register('bad name', 'example')").is_err());
    assert_eq!(parse("").unwrap().backends.default, "codex");
}

#[tokio::test]
async fn custom_provider_runs_outside_ui_and_owns_its_history_after_default_changes() {
    use naive_backend::{Event, Host};
    use naive_client::{Change, Outcome, Status};
    use tokio::time::{Duration, timeout};

    let dir = tempfile::tempdir().unwrap();
    let init = dir.path().join("init.lua");
    fs::create_dir(dir.path().join("lua")).unwrap();
    fs::write(
        &init,
        r#"
        ui_only = true
        naive.backends.register("localtest", "example")
        naive.g.backend = "localtest"
    "#,
    )
    .unwrap();
    fs::write(
        dir.path().join("lua/example.lua"),
        r#"
        assert(ui_only == nil)
        return {
          capabilities = { history = true },
          connect = function()
            return {
              submit = function(run, prompt, cwd, native_id)
                assert(cwd == "/project" and native_id == nil)
                run:started("saved")
                run:final("reply", prompt:upper())
                run:finish("completed")
              end,
              history = function(id, done)
                assert(id == "saved")
                done({{
                  prompt = "original", status = "completed",
                  messages = { { id = "id", text = "restored" } },
                }})
              end,
            }
          end,
        }
    "#,
    )
    .unwrap();

    let config = load_file(&init).unwrap();
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    let (mut host, mut events) = Host::new(config.backends);
    app.open("/project".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "original".into(),
    });
    let Effect::Agent(action) = app.dispatch(Command::Submit) else {
        panic!()
    };
    host.send(app.backend(action.session()), action).unwrap();
    async fn recv(events: &mut tokio::sync::mpsc::Receiver<Event>) -> Event {
        timeout(Duration::from_secs(3), events.recv())
            .await
            .unwrap()
            .unwrap()
    }
    loop {
        match recv(&mut events).await {
            Event::Options(..) => {}
            Event::Capabilities(name, caps) => {
                assert!(caps.history && !caps.interrupt);
                app.update(Msg::BackendCapabilities(name, caps));
            }
            Event::Agent(event) => {
                let done = matches!(
                    &event,
                    naive_client::AgentEvent::Turn {
                        change: Change::Finished(_),
                        ..
                    }
                );
                app.update(Msg::Agent(event));
                if done {
                    break;
                }
            }
            Event::Disconnected(_, reason) => panic!("{reason}"),
        }
    }
    let turn = app.current().unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.items[0].text, "ORIGINAL");
    drop(events);
    host.shutdown().await;
    fs::write(&init, "naive.backends.register('localtest', 'example')").unwrap();
    let config = load_file(&init).unwrap();
    let (mut restored, first) = App::restore(app.saved_state());
    restored.default_backend = config.backends.default.clone();
    assert_eq!(restored.default_backend, "codex");
    assert_eq!(restored.backend(session), "localtest");
    let (mut host, mut events) = Host::new(config.backends);
    let Effect::Agent(action) = restored.dispatch(first) else {
        panic!()
    };
    host.send(restored.backend(action.session()), action)
        .unwrap();
    assert!(matches!(recv(&mut events).await, Event::Capabilities(..)));
    let Event::Agent(history) = recv(&mut events).await else {
        panic!()
    };
    restored.update(Msg::Agent(history));
    assert_eq!(
        restored.current().unwrap().turns[0].items[0].text,
        "restored"
    );
    drop(events);
    host.shutdown().await;
}

fn window_key(map: &Keymap, keys: &str) -> Command {
    let mut pending = PendingKeys::default();
    let binding = keys.chars().find_map(|ch| pending.push(map, ch));
    let Some(Binding::Callback(id)) = binding else {
        panic!("unbound {keys}")
    };
    Command::Callback(id)
}

mod options;
mod requests;
mod workspace;

#[test]
fn which_key_uses_live_mappings_at_each_prefix() {
    use naive_ui::Workspace;
    let config = parse(
        r#"
        naive.g.mapleader = ","
        naive.keymap.del("n", "<leader>n")
        naive.keymap.set("n", "<leader>p", function() end, { desc = "Pin session" })
        naive.keymap.set("n", "<leader>g界", function() end, { desc = "Open board" })
        naive.keymap.set("n", "<leader>gi", function() end, { desc = "Open issues" })
        naive.g.which_key_groups["<leader>g"] = "GitHub"
        naive.keymap.set("n", "gk", require("naive.pickers").requests)
        naive.keymap.set("n", "<leader>wv", function() end, { desc = "My split" })
        naive.keymap.del("n", "<leader>ws")
    "#,
    )
    .unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    let preview = |prefix| {
        let popup = config.runtime.key_preview(&app, prefix, 90, 16).unwrap();
        let rows: String = popup.lines.into_iter().flatten().map(|s| s.text).collect();
        (popup.title, rows)
    };
    let (title, root) = preview(",");
    assert_eq!(title, ",");
    assert!(root.contains("Pin session"));
    assert!(!root.contains("New session") && !root.contains("Switch project"));
    assert_eq!(root.matches("+ GitHub").count(), 1);
    assert!(root.contains("+ Windows") && !root.contains("My split"));
    let (title, windows) = preview(",w");
    assert_eq!(title, ", w · Windows");
    assert!(windows.contains("My split") && !windows.contains("Split down"));
    let (_, nested) = preview(",g");
    assert!(nested.contains("界  Open board") && nested.contains("Open issues"));
    assert!(preview("g").1.contains("Pending requests"));
    assert!(preview("]").1.contains("Next turn"));
    assert!(config.runtime.key_preview(&app, " ", 90, 16).is_none());
}

#[test]
fn key_preview_can_be_replaced_or_disabled_in_lua() {
    use naive_ui::Workspace;
    let config = parse(
        r#"
        naive.g.which_key_delay = 0
        require("naive.defaults").setup {
          which_key = function(ctx)
            assert(ctx.width == 40 and ctx.height == 6)
            return { title = "Custom", lines = { ctx.prefix .. ctx.matches[1].keys } }
          end,
        }
    "#,
    )
    .unwrap();
    assert!(config.appearance.key_preview_delay.is_zero());
    let mut app = App::default();
    app.keymap = config.keymap;
    let overlay = config.runtime.key_preview(&app, "[", 40, 6).unwrap();
    assert_eq!(overlay.title, "Custom");
    assert_eq!(overlay.lines[0][0].text, "[s");
    let off = parse("require('naive.defaults').setup { which_key = false }").unwrap();
    assert!(off.runtime.key_preview(&app, "[", 40, 6).is_none());
    assert!(parse("naive.g.which_key_delay = -1").is_err());
}

#[test]
fn lua_positions_the_picker_independently_of_the_workspace_root() {
    use naive_ui::{Bounds, Workspace};
    let config = parse(
        r#"
        naive.ui.picker_layout = function(ctx)
          assert(ctx.header == "Actions" and ctx.prompt == "Choose")
          return { x = ctx.width // 4, y = ctx.height // 3, width = 40, height = ctx.count + 4 }
        end
    "#,
    )
    .unwrap();
    let mut picker = naive_client::Picker::default();
    picker.header = "Actions".into();
    picker.prompt = "Choose".into();
    picker.rows.push(naive_client::Choice::default());
    assert_eq!(
        config.runtime.picker_bounds(&picker, 100, 30).unwrap(),
        Bounds {
            x: 25,
            y: 10,
            width: 40,
            height: 5
        }
    );
}
