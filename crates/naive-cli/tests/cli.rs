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

#[cfg(unix)]
#[tokio::test]
async fn window_commands_use_the_inherited_terminal_without_starting_a_workspace() {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixListener,
        time::{Duration, timeout},
    };
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let socket = dir.path().join("host");
    let listener = UnixListener::bind(&socket).unwrap();
    let binary = env!("CARGO_BIN_EXE_naive");
    for (args, expected, response) in [
        (
            &["focus", "left"][..],
            serde_json::json!({"action":"focus","direction":"left"}),
            "No adjacent panel",
        ),
        (
            &["resize", "down", "5"],
            serde_json::json!({"action":"resize","direction":"down","cells":5}),
            "ok",
        ),
        (&["zoom"], serde_json::json!({"action":"zoom"}), "ok"),
    ] {
        let mut process = tokio::process::Command::new(binary);
        process
            .args(["--config", "missing.lua", "window"])
            .args(args)
            .env("NAIVE_SOCKET", &socket)
            .env("NAIVE_TERMINAL_ID", "123")
            .env("NAIVE_DATA_DIR", dir.path());
        let host = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream)
                .read_line(&mut line)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&line).unwrap(),
                serde_json::json!({"terminal":123,"window":expected})
            );
            stream
                .write_all(format!("{response}\n").as_bytes())
                .await
                .unwrap();
        };
        let (output, ()) = tokio::join!(process.output(), async {
            timeout(Duration::from_secs(3), host).await.unwrap()
        });
        let output = output.unwrap();
        assert_eq!(output.status.success(), response == "ok");
        assert!(output.stdout.is_empty());
        if !output.status.success() {
            assert!(String::from_utf8_lossy(&output.stderr).contains(response));
        }
    }
    assert!(!dir.path().join("naive.db").exists());
    assert!(
        !Command::new(binary)
            .args(["window", "focus", "up"])
            .env_remove("NAIVE_SOCKET")
            .output()
            .unwrap()
            .status
            .success()
    );
    for args in [
        &["window", "resize", "left", "0"][..],
        &["window", "focus", "diagonal"],
    ] {
        naive(dir.path(), args, 2);
    }
}
