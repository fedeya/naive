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
            script.contains("naive") && script.contains("doctor") && script.contains("connect"),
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
    let report = naive(dir, &["doctor", "--clean"], 0);
    for backend in ["codex", "claude", "opencode"] {
        assert!(report.contains(&format!("Backend {backend}")));
    }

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
        &["connect"],
        &["--standalone", "connect", "host"],
        &["--clean", "connect", "host", "--config", "remote.lua"],
        &["unknown"],
        &["--config"],
    ] {
        assert!(naive(dir, args, 2).contains("error:"));
    }
    assert!(naive(dir, &[], 1).contains("interactive terminal"));
    assert!(naive(dir, &["--standalone"], 1).contains("interactive terminal"));
    assert!(naive(dir, &["connect", "host"], 1).contains("interactive terminal"));
    #[cfg(unix)]
    assert!(naive(dir, &["stop"], 0).contains("not running"));
    assert!(!dir.join("data").exists());
}

/// Actual terminals sharing the workspace of an actual background process.
#[cfg(unix)]
mod attached {
    use super::*;
    use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
    use std::{
        io::{Read, Write},
        os::unix::fs::PermissionsExt,
        sync::mpsc::{Receiver, channel},
        time::{Duration, Instant},
    };

    struct Terminal {
        child: Box<dyn Child + Send + Sync>,
        input: Box<dyn Write + Send>,
        output: Receiver<Vec<u8>>,
        _master: Box<dyn MasterPty + Send>,
    }

    impl Terminal {
        fn open(dir: &Path, cols: u16) -> Self {
            Self::with_args(dir, cols, &["--clean"])
        }

        fn with_args(dir: &Path, cols: u16, args: &[&str]) -> Self {
            let size = PtySize {
                rows: 24,
                cols,
                ..Default::default()
            };
            let pty = native_pty_system().openpty(size).unwrap();
            let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_naive"));
            command.args(args);
            command.cwd(dir);
            command.env("NAIVE_DATA_DIR", dir.join("data"));
            command.env("NAIVE_PROJECTS", dir.join("projects"));
            command.env_remove("NAIVE_SOCKET");
            // Never read the directories this user visits.
            let path = std::env::var("PATH").unwrap();
            command.env("PATH", format!("{}:{path}", dir.join("bin").display()));
            let child = pty.slave.spawn_command(command).unwrap();
            let mut reader = pty.master.try_clone_reader().unwrap();
            let (tx, output) = channel();
            std::thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(len @ 1..) = reader.read(&mut buffer) {
                    let _ = tx.send(buffer[..len].to_vec());
                }
            });
            Self {
                child,
                input: pty.master.take_writer().unwrap(),
                output,
                _master: pty.master,
            }
        }

        fn send(&mut self, bytes: &str) {
            self.input.write_all(bytes.as_bytes()).unwrap();
            self.input.flush().unwrap();
        }

        fn paste(&mut self, text: &str) {
            self.send(&format!("\x1b[200~{text}\x1b[201~"));
        }

        fn wait(&self, text: &str) {
            self.find(text, |seen| seen.contains(text).then_some(()));
        }

        fn find<T>(&self, text: &str, look: impl Fn(&str) -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut seen = Vec::new();
            loop {
                if let Some(found) = look(&String::from_utf8_lossy(&seen)) {
                    return found;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                let Ok(bytes) = self.output.recv_timeout(left) else {
                    panic!("{text:?} not in {}", String::from_utf8_lossy(&seen));
                };
                seen.extend(bytes);
            }
        }
    }

    #[test]
    fn connect_passes_literal_arguments_to_the_remote_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("bin")).unwrap();
        // Simulate how SSH interprets the command on the host.
        let ssh = dir.join("bin/ssh");
        fs::write(
            &ssh,
            r#"#!/bin/sh
set -e
test "$#" = 4
test "$1" = -t
test "$2" = --
test "$3" = user@work
exec /bin/sh -c "$4"
"#,
        )
        .unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
        let binary = dir.join("bin/naive");
        fs::write(&binary, "#!/bin/sh\necho \"remote:$#:$1\"\nexit 42\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        fs::hard_link(&binary, dir.join("host's naive")).unwrap();
        for (flags, expected) in [
            (&[][..], "remote:0:"),
            (&["--clean"], "remote:1:--clean"),
            (
                &[
                    "--remote-bin",
                    "./host's naive",
                    "--config",
                    "a'b $(echo changed).lua",
                ],
                "remote:1:--config=a'b $(echo changed).lua",
            ),
        ] {
            let args = [&["connect", "user@work"][..], flags].concat();
            let mut terminal = Terminal::with_args(dir, 80, &args);
            terminal.wait(expected);
            assert_eq!(terminal.child.wait().unwrap().exit_code(), 42);
        }
        assert!(!dir.join("data").exists());
    }

    /// Leave no background process behind, even after a failed assertion.
    struct Workspace<'a>(&'a Path);

    impl Workspace<'_> {
        fn stop(&self, force: bool) -> String {
            let config = self.0.join("config.lua");
            let output = Command::new(env!("CARGO_BIN_EXE_naive"))
                .args(if config.exists() {
                    vec!["--config".as_ref(), config.as_os_str()]
                } else {
                    vec!["--clean".as_ref()]
                })
                .arg("stop")
                .args(force.then_some("--force"))
                .env("NAIVE_DATA_DIR", self.0.join("data"))
                .output()
                .unwrap();
            String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
        }
    }

    impl Drop for Workspace<'_> {
        fn drop(&mut self) {
            self.stop(true);
        }
    }

    #[test]
    fn restart_reopens_the_workspace_in_the_same_terminal() {
        for args in [&["--clean"][..], &["--clean", "--standalone"]] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let _workspace = Workspace(dir);
            fs::create_dir_all(dir.join("projects/before")).unwrap();
            fs::create_dir(dir.join("bin")).unwrap();
            let zoxide = dir.join("bin/zoxide");
            fs::write(&zoxide, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(&zoxide, fs::Permissions::from_mode(0o755)).unwrap();
            let mut terminal = Terminal::with_args(dir, 100, args);
            terminal.wait("before");
            fs::create_dir(dir.join("projects/after")).unwrap();
            for _ in 0..2 {
                terminal.send("\x1b");
                std::thread::sleep(Duration::from_millis(200));
            }
            terminal.send(":restart\r");
            terminal.wait("after");
            terminal.send("\x03");
            terminal.wait("NORMAL");
            terminal.send("\x03");
            assert!(terminal.child.wait().unwrap().success());
        }
    }

    /// Two computers, except that both run here and a plugin connects them.
    #[test]
    fn a_paired_computer_opens_this_workspace_and_comes_back() {
        let tmp = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let [work, laptop] = ["work", "laptop"].map(|name| {
            let dir = tmp.path().join(name);
            fs::create_dir_all(dir.join("projects/sample")).unwrap();
            fs::write(
                dir.join("config.lua"),
                format!(
                    r#"
                    require("naive.projects").sources = {{}}
                    local remote = require("naive.remote")
                    remote.register("loopback", {{
                      share = function() return "127.0.0.1" end,
                      connect = function(address, port)
                        return {{ command = {{ "nc", address, tostring(port) }} }}
                      end,
                    }})
                    remote.setup {{ transport = "loopback", port = {port}, name = "{name}" }}
                "#
                ),
            )
            .unwrap();
            dir
        });
        let _stop = [Workspace(&work), Workspace(&laptop)];
        let config = |dir: &Path| dir.join("config.lua").to_str().unwrap().to_owned();
        let open = |dir: &Path| {
            let mut terminal = Terminal::with_args(dir, 100, &["--config", &config(dir)]);
            terminal.wait("INSERT");
            for _ in 0..2 {
                terminal.send("\x1b");
                std::thread::sleep(Duration::from_millis(200));
            }
            terminal
        };
        let mut here = open(&laptop);
        here.send(" t");
        here.wait("F12");
        here.send("\x1b[24~");
        here.wait("Terminals · 1");

        let mut there = open(&work);
        there.send(":share\r");
        let code = there.find("a code", |seen| {
            seen.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .find(|word| word.len() == 19 && word.matches('-').count() == 3)
                .map(str::to_owned)
        });
        here.send(":connect 127.0.0.1\r");
        here.wait("Code that");
        here.send(&format!("{}\r", code.to_lowercase()));
        there.wait("is connected");
        here.wait("NORMAL");

        // The shell runs there, and both see it.
        here.send(" t");
        here.wait("F12");
        here.send("echo in-$(basename $(dirname $NAIVE_DATA_DIR))\r");
        here.wait("in-work");
        there.wait("in-work");
        here.send("exit\r");
        here.wait("NORMAL");

        // Leaving goes back to where this computer was.
        here.send(":quit\r");
        here.wait("Terminals · 1");

        // Nobody is at the other computer, and Naive restarts there anyway.
        there.child.kill().unwrap();
        there.child.wait().unwrap();
        here.send(":connect work\r");
        here.wait("Connecting to work");
        here.wait("NORMAL");
        here.send(":restart\r");
        here.wait("Reconnecting to work");
        here.wait("INSERT");
        for _ in 0..2 {
            here.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        here.send(":quit\r");
        here.wait("Terminals · 1");
    }

    #[test]
    fn another_computer_cannot_run_programs_here() {
        use std::{io::BufRead, os::unix::net::UnixListener, process::Stdio};
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let dir = tmp.path();
        let naive = |dir: &Path, args: &[&str]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_naive"));
            command.args(args).env("NAIVE_DATA_DIR", dir.join("data"));
            command.stdin(Stdio::piped()).stdout(Stdio::piped());
            command
        };
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port()
            .to_string();
        let socket = dir.join("host.sock");
        let workspace = UnixListener::bind(&socket).unwrap();
        let path = socket.to_str().unwrap();
        let mut host = naive(
            &dir.join("host"),
            &["remote", "serve", "--port", &port, "--socket", path],
        )
        .spawn()
        .unwrap();
        let mut said = std::io::BufReader::new(host.stdout.take().unwrap()).lines();
        assert!(said.next().unwrap().unwrap().contains("ready"));
        let mut ask = host.stdin.take().unwrap();
        ask.write_all(b"{\"type\":\"code\"}\n").unwrap();
        let reply: serde_json::Value =
            serde_json::from_str(&said.next().unwrap().unwrap()).unwrap();

        let mut target = serde_json::json!({"command": ["nc", "127.0.0.1", port], "name": "host"});
        target["code"] = reply["code"].clone();
        let mut pair = naive(dir, &["remote", "pair"]).spawn().unwrap();
        let mut input = pair.stdin.take().unwrap();
        input.write_all(target.to_string().as_bytes()).unwrap();
        drop(input);
        let paired: serde_json::Value =
            serde_json::from_slice(&pair.wait_with_output().unwrap().stdout).unwrap();
        target["key"] = paired["key"].clone();

        let file = dir.join("created");
        let program = serde_json::json!({"command": ["touch", file], "env": [], "cwd": "/"});
        let fake = std::thread::spawn(move || {
            let (mut stream, _) = workspace.accept().unwrap();
            for message in [
                serde_json::json!({"Lend": [1, program]}),
                serde_json::json!({"Bye": "done"}),
            ] {
                let body = message.to_string();
                stream.write_all(&[0]).unwrap();
                let len = u32::try_from(body.len()).unwrap();
                stream.write_all(&len.to_be_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
            }
            let _ = stream.read_to_end(&mut Vec::new());
        });
        // The shell sets the variable that the plugin would.
        let script = dir.join("attach.sh");
        fs::write(
            &script,
            format!(
                "export NAIVE_REMOTE='{target}'\nexec '{}' remote attach\n",
                env!("CARGO_BIN_EXE_naive")
            ),
        )
        .unwrap();
        let pty = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.arg(&script);
        command.env("NAIVE_DATA_DIR", dir.join("data"));
        let mut child = pty.slave.spawn_command(command).unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        std::thread::spawn(move || std::io::copy(&mut reader, &mut std::io::sink()));
        assert!(child.wait().unwrap().success());
        fake.join().unwrap();
        assert!(!file.exists());
        host.kill().unwrap();
        host.wait().unwrap();
    }

    #[test]
    fn forced_update_closes_a_shell_and_restarts_with_the_same_config() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir_all(dir.join("projects/before")).unwrap();
        fs::write(
            dir.join("config.lua"),
            r#"
            naive.executable = "/test/target/debug/naive"
            naive.system = function()
              naive.sleep(0)
              return {code = 0, stdout = '## main\n'}
            end
            require("naive.projects").sources = {}
        "#,
        )
        .unwrap();
        let mut terminal =
            Terminal::with_args(dir, 100, &["--config", "config.lua", "--standalone"]);
        terminal.wait("INSERT");
        for _ in 0..2 {
            terminal.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        terminal.send(" t");
        terminal.wait("F12");
        terminal.send("\x1b[24~");
        terminal.wait("NORMAL");
        terminal.send(":update\r");
        terminal.wait("force");
        terminal.send(":update!\r");
        terminal.wait("INSERT");
        terminal.send("\x03");
        terminal.wait("NORMAL");
        terminal.send("\x03");
        assert!(terminal.child.wait().unwrap().success());
    }

    #[test]
    fn terminals_share_one_workspace_that_outlives_each_of_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir_all(dir.join("projects/alpha")).unwrap();
        fs::create_dir(dir.join("bin")).unwrap();
        let zoxide = dir.join("bin/zoxide");
        fs::write(&zoxide, "#!/bin/sh\necho /visited/beta\n").unwrap();
        fs::set_permissions(&zoxide, fs::Permissions::from_mode(0o755)).unwrap();
        let workspace = Workspace(dir);

        let mut first = Terminal::open(dir, 100);
        first.wait("alpha");
        let mut second = Terminal::open(dir, 80);
        second.wait("beta");
        first.paste("shared");
        second.wait("shared");

        // Start a shell from one terminal, then lose that terminal.
        // The first Escape leaves the filter and the second one the picker.
        for _ in 0..2 {
            first.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        first.send(" t");
        first.wait("F12");
        first.send("VALUE=kept\r");
        second.wait("VALUE=kept");
        first.child.kill().unwrap();
        first.child.wait().unwrap();
        second.send("echo is-$VALUE\r");
        second.wait("is-kept");

        // Leave with nobody watching. The shell survives and holds back `stop`.
        second.send("\x1b[24~");
        second.wait("NORMAL");
        second.send(":restart\r");
        second.wait("Cannot");
        second.send("q");
        second.wait("1 terminal still running");
        assert!(second.child.wait().unwrap().success());
        assert!(workspace.stop(false).contains("--force"));
        let mut third = Terminal::open(dir, 90);
        third.wait("NORMAL");
        third.send("\x1b[24~");
        third.wait("is-kept");
        assert_eq!(workspace.stop(true).trim(), "Naive stopped");
        third.wait("Naive stopped");
        assert!(third.child.wait().unwrap().success());

        // An idle workspace ends with its last terminal.
        let mut last = Terminal::open(dir, 90);
        last.wait("INSERT");
        last.send("\x03");
        last.wait("NORMAL");
        last.send("\x03");
        assert!(last.child.wait().unwrap().success());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !workspace.stop(false).contains("not running") {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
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
