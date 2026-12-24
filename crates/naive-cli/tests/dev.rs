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
    let requests = run(&["keys", "<leader>s<CR><leader>r"]);
    assert!(requests.contains("Approve") && requests.contains("Decline"));
    run(&["keys", "<CR>"]);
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
