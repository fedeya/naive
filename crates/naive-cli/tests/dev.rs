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
    assert!(run(&["keys", "<Esc><leader>s"]).contains("Sessions"));
    assert_eq!(run(&["fixture", &saved]), narrow);
    assert_eq!(run(&["reload"]), narrow);
}

#[test]
fn simulations_never_start_providers_or_plugin_processes() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    fs::write(
        dir.path().join("config.lua"),
        r#"
        naive.keymap.set("n", "X", function()
          naive.system({"touch", "leaked"}, {cwd="."}, function(r) naive.notify(r.error) end)
        end)
    "#,
    )
    .unwrap();
    let scenario = include_str!("../../../examples/preview.json");
    let screen = run(&["fixture", scenario]);
    assert!(screen.contains("1 awaiting input") && screen.contains("sidebar"));
    let output = run(&["--config", "config.lua", "keys", "X"]);
    assert!(output.contains("Processes are disabled"), "{output}");
    assert!(!dir.path().join("leaked").exists());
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
    let scenario = include_str!("../../../examples/preview.json");
    let original = run(&["fixture", scenario]);
    let saved = run(&["save"]);
    let result = run(&[
        "lua",
        "--",
        "print(naive.projects.current()); naive.windows.split('right'); return 42",
    ]);
    assert!(result.starts_with("/work/gamma\n42\n"), "{result}");
    assert_eq!(result.matches("Transcript · live").count(), 2);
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

#[test]
fn scripts_drive_independent_clients_without_saving() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["runtime/tests/headless.lua", "examples/headless.lua"] {
        dev(dir.path(), &["run", root.join(file).to_str().unwrap()]);
    }
    assert!(!dir.path().join("data/previews").exists());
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
fn visual_draft_mappings_receive_the_selected_graphemes_and_shape() {
    modal_scenario("visual");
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
fn subagent_picker_and_split_route_input_to_the_selected_thread() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    let inspect = || serde_json::from_str::<Value>(&run(&["inspect"])).unwrap();
    let scenario = json!({
        "size":"120x24",
        "sessions":[{"path":"/work/alpha","prompt":"Review token rotation"}],
        "steps":[{"agent":{"text":"Trace expiry"}},{"agent":{"text":"Check tests"}}]
    });
    run(&["fixture", &scenario.to_string()]);
    let picker = run(&["keys", "<Esc><leader>as"]);
    assert!(picker.contains("Trace expiry") && picker.contains("Check tests"));
    let child = run(&["keys", "expiry<CR>"]);
    assert!(child.contains("Subagent · Running"), "{child}");
    assert_eq!(inspect()["session"], 2);
    run(&["keys", "i"]);
    run(&["type", "Keep my draft"]);
    run(&["keys", "<prefix>ab"]);
    assert_eq!(inspect()["session"], 1);
    let split = run(&["keys", "<C-k>ggj<leader>wv"]);
    assert!(
        split.contains("Keep my draft") && split.contains("Review token rotation"),
        "{split}"
    );
    assert_eq!(inspect()["sessions"], 2);
    run(&["keys", "<C-h>"]);
    assert_eq!(inspect()["session"], 1);
    run(&["keys", "<C-l>"]);
    assert_eq!(inspect()["session"], 2);
    run(&["keys", "<leader>wc"]);
    assert_eq!(inspect()["session"], 1);
    run(&["keys", "ggj<CR>"]);
    assert_eq!(inspect()["session"], 2);
    let narrow = run(&["resize", "46x14"]);
    assert!(
        narrow.contains("Subagent") && narrow.contains("Keep my draft"),
        "{narrow}"
    );
    run(&["reply", "Child finished"]);
    let follow = run(&["keys", "i<CR>"]);
    assert!(
        follow.contains("Child finished") && follow.contains("Keep my draft"),
        "{follow}"
    );
    let parent = run(&["keys", "<prefix>ab"]);
    assert!(!parent.contains("Child finished") && !parent.contains("Keep my draft"));
}

#[test]
fn subagent_picker_splits_the_filtered_selection_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    let inspect = || serde_json::from_str::<Value>(&run(&["inspect"])).unwrap();
    let scenario = json!({
        "size":"130x30",
        "sessions":[{"path":"/work/alpha","prompt":"Review token rotation"}],
        "steps":[{"agent":{"text":"Trace expiry"}},{"agent":{"text":"Check tests"}}]
    });
    for (keys, axis) in [
        ("check tests<C-v>", 0),
        ("<Esc>j<C-s>", 1),
        ("<C-n><C-s>", 1),
        ("tests<Esc><C-v>", 0),
    ] {
        run(&["fixture", &scenario.to_string()]);
        run(&["keys", "<Esc><leader>as"]);
        let split = run(&["keys", keys]);
        assert!(split.contains("› Check tests"), "{split}");
        let state = inspect();
        assert!(state["dialog"].is_null());
        assert_eq!(state["session"], 2);
        let panes = state["windows"].as_array().unwrap();
        let conversation = |session| {
            panes
                .iter()
                .find(|pane| {
                    pane["resource"]["kind"] == "conversation"
                        && pane["resource"]["session"] == session
                })
                .unwrap()
        };
        let parent = conversation(1);
        let child = conversation(2);
        let parent_bounds = &parent["bounds"];
        assert!(
            child["bounds"][axis].as_u64().unwrap()
                >= parent_bounds[axis].as_u64().unwrap()
                    + parent_bounds[axis + 2].as_u64().unwrap()
        );
        assert_eq!(child["id"], state["focused"]);
        assert!(
            panes
                .iter()
                .any(|pane| pane["key"] == "composer" && pane["resource"]["session"] == 2)
        );
    }
    run(&["fixture", &scenario.to_string()]);
    run(&["keys", "<prefix>aszzz<C-v>"]);
    assert!(!inspect()["dialog"].is_null());
    assert_eq!(inspect()["sessions"], 1);
}
