//! Run each step in a separate process, as the agent does.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn dev(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_naive"))
        .arg("dev")
        .args(args)
        .current_dir(dir)
        .env("NAIVE_DATA_DIR", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!dir.join("data/naive.db").exists());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn input_resize_click_and_replay_share_the_rendered_frame() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    fs::create_dir(dir.path().join("naive")).unwrap();
    fs::write(
        dir.path().join("naive/init.lua"),
        "error('personal config')",
    )
    .unwrap();
    let initial = run(&["start", "--size", "80x16"]);
    assert!(
        ["alpha", "beta", "gamma"]
            .iter()
            .all(|name| initial.contains(name))
    );
    let wide = run(&["type", "be"]);
    assert!(wide.contains("/work/beta"));
    let narrow = run(&["resize", "46x14"]);
    assert!(narrow.contains("beta") && !narrow.contains("/work/beta"));
    assert!(!narrow.contains("alpha") && !narrow.contains("gamma"));
    let row = narrow.lines().position(|s| s.contains("beta")).unwrap();
    let saved = run(&["save"]);
    assert!(run(&["click", "6", &row.to_string()]).contains("/work/beta"));
    let inspect: Value = serde_json::from_str(&run(&["inspect"])).unwrap();
    assert_eq!(inspect["size"], json!([46, 14]));
    assert_eq!(inspect["mode"], "Insert");
    assert!(
        inspect["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["id"] == inspect["focused"])
    );
    assert!(run(&["keys", "<Esc><leader><leader>"]).contains("Switch"));
    assert!(run(&["keys", "<Esc><prefix>s"]).contains("Sessions"));
    assert_eq!(run(&["fixture", &saved]), narrow);
    assert_eq!(run(&["reload"]), narrow);
}

#[test]
fn simulations_never_start_providers_processes_or_connections() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let port = server.local_addr().unwrap().port().to_string();
    fs::write(
        dir.path().join("config.lua"),
        r#"
        naive.keymap.set("n", "X", function()
          naive.system({"touch", "leaked"}, {cwd="."}, function(r) naive.notify(r.error) end)
        end)
        naive.keymap.set("n", "Y", function()
          local address = "127.0.0.1:" .. PORT
          naive.net.request("http://" .. address, {}, function(r) naive.notify("Request. " .. r.error) end)
        end)
        naive.keymap.set("n", "Z", function()
          naive.net.connect({ port = PORT }, { on_close = function(e) naive.notify("Socket. " .. e) end })
        end)
        naive.keymap.set("n", "U", function()
          naive.net.udp({ port = 0 }, { on_close = function(e) naive.notify("Datagrams. " .. e) end })
        end)
    "#
        .replace("PORT", &port),
    )
    .unwrap();
    let scenario = include_str!("../../../../examples/preview.json");
    let screen = run(&["fixture", scenario]);
    assert!(screen.contains("1 awaiting input") && screen.contains("sidebar"));
    let output = run(&["--config", "config.lua", "keys", "X"]);
    assert!(output.contains("Processes are disabled"), "{output}");
    assert!(!dir.path().join("leaked").exists());
    for (key, kind) in [("Y", "Request."), ("Z", "Socket."), ("U", "Datagrams.")] {
        let output = run(&["--config", "config.lua", "keys", key]);
        let notice = format!("{kind} The network is disabled in previews");
        assert!(output.contains(&notice), "{output}");
    }
    assert!(server.accept().is_err());
    run(&["fixture", scenario]);
    let requests = run(&["keys", "<prefix>sbeta<CR><leader>r"]);
    assert!(requests.contains("Approve") && requests.contains("Decline"));
    run(&["keys", "1<CR>"]);
    let result = run(&["reply", "Testing 界A & <ok>"]);
    assert!(result.contains("界A & <ok>"));
    let svg = run(&["screen", "--svg"]);
    assert!(svg.contains("<svg") && svg.contains("&amp;") && svg.contains("&lt;"));
}

#[test]
fn invalid_input_cannot_replace_a_working_scenario() {
    let dir = tempfile::tempdir().unwrap();
    let original = dev(dir.path(), &["start"]);
    for args in [
        ["resize", "65535x65535"],
        ["reply", "no turn"],
        ["keys", "<unknown>"],
        ["fixture", r#"{"backend":"demo"}"#],
        ["fixture", r#"{"sessions":{}}"#],
        ["fixture", r#"{"steps":[{"lua":{"code":"return 1"}}]}"#],
        ["lua", "error('failed probe')"],
        ["fixture", r#"{"steps":[{"run":{"file":"bad.lua"}}]}"#],
        ["fixture", r#"{"steps":[{"type":{"text":false}}]}"#],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_naive"))
            .arg("dev")
            .args(args)
            .current_dir(dir.path())
            .env("NAIVE_DATA_DIR", dir.path().join("data"))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(dev(dir.path(), &["screen"]), original);
    }
}

#[test]
fn lua_runs_once_in_the_ui_and_replay_cannot_execute_code() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    let scenario = include_str!("../../../../examples/preview.json");
    let original = run(&["fixture", scenario]);
    let saved = run(&["save"]);
    let result = run(&[
        "lua",
        "--",
        "print(naive.projects.current()); naive.windows.split('right'); return 42",
    ]);
    assert!(result.starts_with("/work/gamma\n42\n"), "{result}");
    assert_eq!(result.matches("The sidebar fits.").count(), 2);
    assert_eq!(run(&["save"]), saved);
    assert_eq!(run(&["screen"]), original);

    fs::write(
        dir.path().join("probe.lua"),
        "error('unexpected execution')",
    )
    .unwrap();
    for keys in [
        ":lua error('unexpected')<CR>",
        ":luafile probe.lua<CR>",
        ":luascratch<CR>",
    ] {
        run(&["fixture", scenario]);
        let screen = run(&["keys", keys]);
        assert!(
            screen.contains("Use preview lua to run trusted code"),
            "{screen}"
        );
    }
}

macro_rules! headless {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let dir = tempfile::tempdir().unwrap();
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join($file);
            dev(dir.path(), &["run", path.to_str().unwrap()]);
            assert!(!dir.path().join("data/previews").exists());
        }
    };
}

headless!(
    scripts_drive_independent_clients_without_saving,
    "runtime/tests/headless.lua"
);
headless!(activity, "runtime/tests/headless/activity.lua");
headless!(selection, "runtime/tests/headless/selection.lua");
headless!(
    markdown_overrides,
    "runtime/tests/headless/markdown_overrides.lua"
);
headless!(markdown_media, "runtime/tests/headless/markdown_media.lua");
headless!(table_media, "runtime/tests/headless/table_media.lua");
headless!(
    table_media_refresh,
    "runtime/tests/headless/table_media_refresh.lua"
);
headless!(
    document_tables,
    "runtime/tests/headless/document_tables.lua"
);
headless!(
    document_search,
    "runtime/tests/headless/document_search.lua"
);
headless!(
    document_search_edges,
    "runtime/tests/headless/document_search_edges.lua"
);
headless!(conversation_history, "runtime/tests/headless/history.lua");
headless!(history_patch, "runtime/tests/headless/history_patch.lua");
headless!(history_render, "runtime/tests/headless/history_render.lua");
headless!(history_pages, "runtime/tests/headless/history_pages.lua");
headless!(history_review, "runtime/tests/headless/history_review.lua");
headless!(links, "runtime/tests/headless/links.lua");
headless!(mounts, "runtime/tests/headless/mounts.lua");
headless!(
    document_follow,
    "runtime/tests/headless/document_follow.lua"
);
headless!(split_footers, "runtime/tests/headless/split_footers.lua");
headless!(footer, "runtime/tests/headless/footer.lua");
headless!(preview, "runtime/tests/headless/preview.lua");
headless!(review, "runtime/tests/headless/review.lua");
headless!(plugins, "runtime/tests/headless/plugins.lua");
headless!(sidebar, "runtime/tests/headless/sidebar.lua");
headless!(session_lists, "runtime/tests/headless/session_lists.lua");
headless!(request_list, "runtime/tests/headless/request_list.lua");
headless!(pointer, "runtime/tests/headless/pointer.lua");
headless!(pane_actions, "runtime/tests/headless/pane_actions.lua");
headless!(panes, "runtime/tests/headless/panes.lua");
headless!(reader_input, "runtime/tests/headless/reader_input.lua");
headless!(
    document_display,
    "runtime/tests/headless/document_display.lua"
);
headless!(document_lists, "runtime/tests/headless/document_lists.lua");
headless!(rows, "runtime/tests/headless/rows.lua");
headless!(worktrunk, "runtime/tests/headless/worktrunk.lua");
headless!(jumplist, "runtime/tests/headless/jumplist.lua");
headless!(local_diff, "runtime/tests/headless/local_diff.lua");
headless!(example, "examples/headless.lua");

/// Run a script with the Epic plugin installed.
fn with_epics(script: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = dir.path().join("epic.lua");
    fs::write(&config, "naive.pack.add('naive.epic')").unwrap();
    let script = root.join("runtime/tests/headless").join(script);
    dev(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "run",
            script.to_str().unwrap(),
        ],
    )
}

#[test]
fn agent_panels_open_without_stealing_focus() {
    with_epics("agent_panels.lua");
}

#[test]
fn epic_motions_leave_conversation_history_idle() {
    let output = with_epics("epic_latency.lua");
    for pane in ["epic", "conversation"] {
        let mut lines = output
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>());
        let timing = lines.find(|fields| fields.first() == Some(&pane)).unwrap();
        assert_eq!(timing[3], "50", "{output}");
        let counts = lines
            .find(|fields| fields.first().is_some_and(|name| name.ends_with("_counts")))
            .unwrap();
        assert_eq!(counts[1], "0", "{output}");
        if pane == "epic" {
            assert_eq!(counts[2], "0", "{output}");
        }
        assert_eq!(counts[3], "0", "{output}");
    }
}

#[test]
fn epics_follow_their_tasks_and_share_notes() {
    with_epics("epic.lua");
}

#[test]
fn views_dim_as_a_whole_without_focus() {
    with_epics("dimming.lua");
}

#[test]
fn plugins_can_replace_the_provider_and_extend_replay_without_rebuilding() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("plugin.lua"),
        r#"
        local preview = require("naive.preview")
        preview.backend = "demo"
        preview.register("review", {"text"}, "Review", function(app, args)
          app:submit(args.text)
        end)
    "#,
    )
    .unwrap();
    fs::create_dir(dir.path().join("lua")).unwrap();
    let provider = |label| {
        let code = r#"
            return { connect = function()
              return { submit = function(run, text)
                run:started("demo")
                run:final("reply", "LABEL " .. text)
                run:finish("completed")
              end }
            end }
        "#;
        fs::write(
            dir.path().join("lua/demo.lua"),
            code.replace("LABEL", label),
        )
        .unwrap();
    };
    provider("first");
    let run = |args: &[&str]| {
        dev(
            dir.path(),
            &[&["--plugin", "plugin.lua"][..], args].concat(),
        )
    };
    run(&["fixture", r#"{"sessions":[{"path":"/work/demo"}]}"#]);
    assert!(run(&["actions"]).contains("review text"));
    assert!(run(&["review", "change"]).contains("first change"));
    provider("second");
    assert!(run(&["reload"]).contains("second change"));
}

#[test]
fn assistant_image_links_render_inside_and_outside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::create_dir(dir.path().join("screens")).unwrap();
    for path in ["screens/one shot.png", "screens/two.PNG", "outside.png"] {
        fs::copy(root.join("docs/transcript.png"), dir.path().join(path)).unwrap();
    }
    dev(
        dir.path(),
        &[
            "run",
            root.join("runtime/tests/images.lua").to_str().unwrap(),
        ],
    );
}

#[test]
fn inbox_reads_one_document_in_multiple_placements() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    dev(
        dir.path(),
        &[
            "--config",
            root.join("examples/inbox.lua").to_str().unwrap(),
            "run",
            root.join("runtime/tests/headless/inbox.lua")
                .to_str()
                .unwrap(),
        ],
    );
}

fn modal_scenario(name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/tests/headless");
    let config = root.join(format!("{name}_config.lua"));
    let scenario = root.join(format!("{name}.lua"));
    dev(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "run",
            scenario.to_str().unwrap(),
        ],
    );
}

#[test]
fn reader_mappings_share_prefixes_with_text_commands() {
    modal_scenario("reader_keys");
}

#[test]
fn third_party_objects_export_yanks_through_public_registers() {
    modal_scenario("registers");
}

#[test]
fn structured_yanks_cancel_when_the_reader_moves_or_hides_their_text() {
    modal_scenario("registers_edges");
}

#[test]
fn visual_draft_mappings_receive_the_selected_graphemes_and_shape() {
    modal_scenario("visual");
}

#[test]
fn plugin_documents_share_the_grammar_and_keep_separate_selections() {
    modal_scenario("hunks");
}

#[test]
fn modal_plugins_share_operators_and_registers_across_surfaces() {
    modal_scenario("operators");
}

#[test]
fn shared_visual_and_operator_mappings_resolve_ranges_on_the_focused_surface() {
    modal_scenario("ranges");
}

#[test]
fn any_list_can_be_selected_and_copied_without_plugin_code() {
    modal_scenario("lists");
}

#[tokio::test]
async fn replay_local_logs_in_isolation_and_measure_native_frames() {
    use naive_client::{App, ConversationRef, SavedState};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source");
    let logs = root.join("codex/sessions/2026/01/02");
    fs::create_dir_all(&logs).unwrap();
    fs::create_dir_all(source.join("epics")).unwrap();
    let epic = source.join("epics/demo.md");
    fs::write(&epic, "# Preview\n\n## Plan\n\n- Check the lighting\n").unwrap();
    let mut store = naive_store::Store::open(&source).await.unwrap();
    let mut app = App::default();
    app.open(root.into());
    app.open(root.join("other"));
    let mut state = app.saved_state();
    let selected = &mut state.sessions[0];
    let uuid = selected.uuid.to_string();
    selected.conversation = Some(ConversationRef {
        provider: "codex".into(),
        native_id: "thread-a".into(),
    });
    selected.links.insert("epic:notes".into(), "demo".into());
    state.sessions[1].conversation = Some(ConversationRef {
        provider: "claude".into(),
        native_id: "thread-b".into(),
    });
    let other = state.sessions[1].uuid.to_string();
    store.save(&SavedState::default(), &state).await.unwrap();
    let before = store.load().await.unwrap();
    let mut rows = String::new();
    for item in [
        json!({"type":"task_started"}),
        json!({"type":"item_completed","item":{"type":"UserMessage","id":"1","content":[{"text":"Old turn"}]}}),
        json!({"type":"task_complete"}),
        json!({"type":"task_started"}),
        json!({"type":"item_completed","item":{"type":"UserMessage","id":"2","content":[{"text":"Check the preview"}]}}),
        json!({"type":"item_completed","item":{"type":"CommandExecution","id":"3","status":"completed","command":["touch","leaked"]}}),
        json!({"type":"item_completed","item":{"type":"AgentMessage","id":"4","content":[{"text":"Local answer\n\n![Frame](chart.png)"}]}}),
        json!({"type":"task_complete"}),
    ] {
        rows.push_str(&json!({"type":"event_msg","payload":item}).to_string());
        rows.push('\n');
    }
    fs::write(logs.join("rollout-stamp-thread-a.jsonl"), &rows).unwrap();
    image::RgbImage::new(320, 180)
        .save(root.join("chart.png"))
        .unwrap();
    let claude = root.join("claude/projects/example");
    fs::create_dir_all(&claude).unwrap();
    fs::write(claude.join("thread-b.jsonl"), concat!(
        r#"{"type":"user","uuid":"q","message":{"role":"user","content":"Second session"}}"#, "\n",
        r#"{"type":"assistant","uuid":"a","message":{"id":"reply-a","role":"assistant","content":[{"type":"text","text":"Other answer"}]}}"#, "\n"
    )).unwrap();
    let synthetic = dev(root, &["start"]);
    let invoke = |id: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_naive"))
            .args(["dev", "--session", id])
            .args(args)
            .current_dir(root)
            .env("NAIVE_DATA_DIR", root.join("data"))
            .env("NAIVE_PREVIEW_SOURCE", &source)
            .env("CODEX_HOME", root.join("codex"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap()
    };
    let run = |id: &str, args: &[&str]| {
        let result = invoke(id, args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let text = run(&uuid, &["start", "--size", "160x48"]);
    assert!(
        text.contains("Local answer") && text.contains("Check the lighting"),
        "{text}"
    );
    let inspect: Value = serde_json::from_str(&run(&uuid, &["inspect"])).unwrap();
    assert_eq!(inspect["session"], 1);
    assert!(
        inspect["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["resource"]["kind"] == "conversation" && w["id"] == inspect["focused"])
    );
    let saved = run(&uuid, &["save"]);
    assert!(!saved.contains("Local answer"));
    let svg = run(&uuid, &["screen", "--native"]);
    assert!(svg.contains("data:image/png;base64,iVBOR") && !svg.contains('▀'));
    let report: Value = serde_json::from_str(&run(&uuid, &["perf", "--count", "6"])).unwrap();
    assert_eq!(report["samples"].as_array().unwrap().len(), 6);
    assert!(report["image_frames"].as_u64().unwrap() > 0);
    assert_eq!(run(&uuid, &["save"]), saved);
    assert!(run(&other, &["screen"]).contains("Other answer"));
    assert_eq!(run(&uuid, &["save"]), saved);
    assert!(
        !invoke(&uuid, &["fixture", r#"{"sessions":[]}"#])
            .status
            .success()
    );
    assert!(!invoke(&uuid, &["perf", "--count", "0"]).status.success());
    assert!(
        !invoke(&naive_client::Uuid::now_v7().to_string(), &["screen"])
            .status
            .success()
    );
    fs::write(
        root.join("attempt.lua"),
        "naive.headless.new():submit('Do not send')",
    )
    .unwrap();
    let submit = invoke(&uuid, &["run", "attempt.lua"]);
    assert!(
        !submit.status.success()
            && String::from_utf8_lossy(&submit.stderr).contains("cannot contact agents"),
        "{submit:?}"
    );
    assert_eq!(dev(root, &["screen"]), synthetic);
    assert_eq!(store.load().await.unwrap(), before);
    assert_eq!(
        fs::read_to_string(logs.join("rollout-stamp-thread-a.jsonl")).unwrap(),
        rows
    );
    assert_eq!(
        fs::read_to_string(epic).unwrap(),
        "# Preview\n\n## Plan\n\n- Check the lighting\n"
    );
    assert!(!root.join("leaked").exists());
}
