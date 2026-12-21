//! Run the actual binary without a TTY, user settings or an existing workspace.
use std::{fs, path::Path, process::Command};

fn naive(dir: &Path, args: &[&str], expected: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_naive"))
        .args(args)
        .current_dir(dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("NAIVE_DATA_DIR", dir.join("data"))
        .env("NAIVE_PROJECTS", dir)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{args:?}\n{stdout}\n{stderr}"
    );
    assert!(!dir.join("data/naive.db").exists());
    assert!(!dir.join("data/naive.lock").exists());
    if expected == 0 {
        assert!(stderr.is_empty(), "{stderr}");
        stdout
    } else {
        stderr
    }
}

#[test]
fn help_version_and_completions_ignore_broken_config() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("naive")).unwrap();
    fs::write(dir.join("naive/init.lua"), "error('broken')").unwrap();
    assert!(naive(dir, &["--help"], 0).contains("Usage: naive"));
    assert_eq!(
        naive(dir, &["--version"], 0).trim(),
        concat!("naive ", env!("CARGO_PKG_VERSION"))
    );
    for shell in ["bash", "elvish", "fish", "powershell", "zsh"] {
        let script = naive(dir, &["completions", shell], 0);
        assert!(
            script.contains("naive") && script.contains("doctor"),
            "{shell}"
        );
    }
    assert!(!dir.join("data").exists());
}

#[test]
fn doctor_uses_the_selected_configuration_and_its_lua_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    assert!(naive(dir, &["doctor"], 0).contains("bundled defaults"));
    fs::create_dir(dir.join("naive")).unwrap();
    fs::write(dir.join("naive/init.lua"), "error('broken')").unwrap();
    assert!(naive(dir, &["doctor"], 1).contains("broken"));
    assert!(naive(dir, &["doctor", "--clean"], 0).contains("Backend codex"));

    fs::create_dir_all(dir.join("custom/lua")).unwrap();
    fs::write(
        dir.join("custom/settings.lua"),
        r#"
        naive.backends.register("sample", "sample")
        naive.g.backend = "sample"
    "#,
    )
    .unwrap();
    fs::write(
        dir.join("custom/lua/sample.lua"),
        r#"
        return { connect = function() error("doctor must not connect") end }
    "#,
    )
    .unwrap();
    let report = naive(dir, &["--config", "custom/settings.lua", "doctor"], 0);
    assert!(report.contains("custom/settings.lua"));
    assert!(report.contains("Backend sample · Lua only"));
    assert!(!dir.join("data").exists());
    assert!(naive(dir, &["doctor", "--config", "missing.lua"], 1).contains("missing.lua"));
}

#[test]
fn invalid_arguments_fail_before_entering_the_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for args in [
        &["--clean", "--config", "test.lua"][..],
        &["doctor", "--config", "test.lua", "--clean"],
        &["--clean", "doctor", "--config", "test.lua"],
        &["--config", "test.lua", "doctor", "--clean"],
        &["completions", "unknown"],
        &["unknown"],
        &["--config"],
    ] {
        assert!(naive(dir, args, 2).contains("error:"));
    }
    assert!(naive(dir, &[], 1).contains("interactive terminal"));
}
