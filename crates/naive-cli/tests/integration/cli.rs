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
    for backend in ["codex", "claude", "opencode", "antigravity"] {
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
fn doctor_loads_each_backend_module_once() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir_all(dir.join("naive/lua")).unwrap();
    fs::write(
        dir.join("naive/init.lua"),
        r#"naive.backends.register("sample", "sample")"#,
    )
    .unwrap();
    fs::write(
        dir.join("naive/lua/sample.lua"),
        r#"
        local log = assert(io.open("loads", "a"))
        log:write("loaded\n")
        log:close()
        return { command = { "sh" }, connect = function() error("unexpected connect") end }
    "#,
    )
    .unwrap();
    let report = naive(dir, &["doctor"], 0);
    assert!(report.contains("Backend sample"));
    assert_eq!(fs::read_to_string(dir.join("loads")).unwrap(), "loaded\n");
}

#[test]
fn doctor_lists_bundled_modules_that_a_plugin_directory_replaces() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "naive/init.lua",
        &format!("naive.runtimepath.add({:?})", dir.join("plugin")),
    );
    assert!(naive(dir, &["doctor"], 1).contains("Plugin directory not found"));
    write("plugin/lua/naive/paths.lua", "return {}");
    write("plugin/lua/naive/tools.lua", "return {}");
    write(
        "plugin/lua/naive/backends/claude/init.lua",
        "return { connect = function() end }",
    );
    write("plugin/lua/naive/unrelated.lua", "return {}");
    let report = naive(dir, &["doctor"], 0);
    assert!(report.contains("Backend claude · Lua only"), "{report}");
    assert!(
        report.contains("Module naive.backends.claude · replaced by"),
        "{report}"
    );
    assert!(
        report.contains("Module naive.tools · already loaded"),
        "{report}"
    );
    assert!(!report.contains("unrelated"), "{report}");
    assert!(!naive(dir, &["doctor", "--clean"], 0).contains("Module naive."));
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
    use ghostty_vt::{
        TerminalOptions,
        fmt::{Formatter, FormatterOptions},
    };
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
        master: Box<dyn MasterPty + Send>,
    }

    impl Terminal {
        fn open(dir: &Path, cols: u16) -> Self {
            Self::with_args(dir, cols, &["--clean"])
        }

        fn with_args(dir: &Path, cols: u16, args: &[&str]) -> Self {
            Self::start(dir, cols, args, false)
        }

        fn start_with_env(
            dir: &Path,
            cols: u16,
            args: &[&str],
            graphics: bool,
            env: &[(&str, Option<&Path>)],
        ) -> Self {
            let size = PtySize {
                rows: 24,
                cols,
                pixel_width: if graphics { cols * 9 } else { 0 },
                pixel_height: if graphics { 24 * 18 } else { 0 },
            };
            let pty = native_pty_system().openpty(size).unwrap();
            let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_naive"));
            command.args(args);
            if graphics {
                command.env("NAIVE_GRAPHICS", "kitty");
            }
            command.cwd(dir);
            command.env("NAIVE_DATA_DIR", dir.join("data"));
            command.env("NAIVE_PROJECTS", dir.join("projects"));
            command.env_remove("NAIVE_SOCKET");
            for (key, value) in env {
                match value {
                    Some(path) => command.env(key, path),
                    None => command.env_remove(key),
                }
            }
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
                master: pty.master,
            }
        }

        fn start(dir: &Path, cols: u16, args: &[&str], graphics: bool) -> Self {
            Self::start_with_env(dir, cols, args, graphics, &[])
        }

        fn drain_output(&self, timeout: Duration) -> String {
            let deadline = Instant::now() + timeout;
            let mut seen = Vec::new();
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match self.output.recv_timeout(left) {
                    Ok(bytes) => seen.extend(bytes),
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&seen).into_owned()
        }

        fn send(&mut self, bytes: &str) {
            self.input.write_all(bytes.as_bytes()).unwrap();
            self.input.flush().unwrap();
        }

        fn open_project(&mut self) -> ghostty_vt::Terminal {
            let mut grid = screen_with(self.master.get_size().unwrap().cols);
            wait_visible(self, &mut grid, "alpha");
            self.send("\r");
            wait_visible(self, &mut grid, "Write a message");
            grid
        }

        fn paste(&mut self, text: &str) {
            self.send(&format!("\x1b[200~{text}\x1b[201~"));
        }

        fn wait_reopened(&self, text: &str) {
            self.wait_after("\x1b[?1049h", text);
        }

        fn wait(&self, text: &str) -> String {
            self.wait_after("", text)
        }

        fn wait_after(&self, marker: &str, text: &str) -> String {
            wait_for(
                &self.output,
                format_args!("{text:?} after {marker:?}"),
                |seen| {
                    let (_, screen) = seen.split_once(marker)?;
                    screen.contains(text).then(|| seen.to_owned())
                },
            )
        }
    }

    fn wait_for<T>(
        output: &Receiver<Vec<u8>>,
        expected: impl std::fmt::Display,
        parse: impl Fn(&str) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(bytes) = output.recv_timeout(left) else {
                panic!("{expected} missing in {}", String::from_utf8_lossy(&seen));
            };
            seen.extend(bytes);
            if let Some(value) = parse(&String::from_utf8_lossy(&seen)) {
                return value;
            }
        }
    }

    fn wait_pid(output: &Receiver<Vec<u8>>, prefix: &str) -> String {
        wait_for(output, prefix, |seen| {
            let (_, rest) = seen.split_once(prefix)?;
            let end = rest.find(|c: char| !c.is_ascii_digit())?;
            assert!(end > 0, "missing PID after {prefix:?} in {seen}");
            Some(rest[..end].to_owned())
        })
    }

    #[test]
    fn pid_waits_for_the_delimiter_across_terminal_reads() {
        let (tx, output) = channel();
        for chunk in ["descendant-", "46", "19", "\r\n"] {
            tx.send(chunk.as_bytes().to_vec()).unwrap();
        }
        drop(tx);
        assert_eq!(wait_pid(&output, "descendant-"), "4619");
        assert!(output.try_recv().is_err());
    }

    #[test]
    fn connect_passes_literal_arguments_to_the_remote_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("bin")).unwrap();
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
            (&["--remote-bin", "naive"][..], "remote:0:"),
            (&["--remote-bin", "naive", "--clean"], "remote:1:--clean"),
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
            let output = Command::new(env!("CARGO_BIN_EXE_naive"))
                .args(["--clean", "stop"])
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
    fn single_writer_rejects_conflicting_workspaces_and_isolates_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let xdg_data = dir.join("xdg");
        let xdg_config = dir.join("xdg_config");
        let data = xdg_data.join("naive");
        let config = xdg_config.join("naive/init.lua");
        let alt_config = dir.join("other.lua");
        fs::create_dir_all(dir.join("projects/alpha")).unwrap();
        fs::create_dir_all(dir.join("bin")).unwrap();
        let zoxide = dir.join("bin/zoxide");
        fs::write(&zoxide, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&zoxide, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "").unwrap();
        fs::write(&alt_config, "").unwrap();

        let doctor_clean = Command::new(env!("CARGO_BIN_EXE_naive"))
            .args(["doctor", "--clean"])
            .env("XDG_DATA_HOME", &xdg_data)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env_remove("NAIVE_DATA_DIR")
            .output()
            .unwrap();
        assert!(doctor_clean.status.success());
        let report = String::from_utf8_lossy(&doctor_clean.stdout);
        assert!(!report.contains(&data.display().to_string()), "{report}");
        assert!(report.contains("clean"), "{report}");

        struct StopOnDrop<'a> {
            xdg_data: &'a Path,
            xdg_config: &'a Path,
        }
        impl Drop for StopOnDrop<'_> {
            fn drop(&mut self) {
                let _ = Command::new(env!("CARGO_BIN_EXE_naive"))
                    .args(["stop", "--force"])
                    .env("XDG_DATA_HOME", self.xdg_data)
                    .env("XDG_CONFIG_HOME", self.xdg_config)
                    .env_remove("NAIVE_DATA_DIR")
                    .output();
            }
        }
        let _stop = StopOnDrop {
            xdg_data: &xdg_data,
            xdg_config: &xdg_config,
        };
        let env = [
            ("XDG_DATA_HOME", Some(xdg_data.as_path())),
            ("XDG_CONFIG_HOME", Some(xdg_config.as_path())),
            ("NAIVE_DATA_DIR", None),
        ];

        let mut primary = Terminal::start_with_env(dir, 100, &[], false, &env);
        primary.wait("alpha");

        for conflicting in [
            &["--standalone"][..],
            &["--config", alt_config.to_str().unwrap()][..],
        ] {
            let mut rival = Terminal::start_with_env(dir, 100, conflicting, false, &env);
            let status = rival.child.wait().unwrap();
            let out = rival.drain_output(Duration::from_secs(2));
            assert!(
                !status.success(),
                "{conflicting:?} unexpectedly succeeded: {out}"
            );
            assert!(
                out.contains("naive stop") && out.contains("NAIVE_DATA_DIR"),
                "{conflicting:?} error was: {out}"
            );
        }

        let mut clean =
            Terminal::start_with_env(dir, 100, &["--clean", "--standalone"], false, &env);
        clean.wait("alpha");
        clean.send("\x03");
        clean.wait("NORMAL");
        clean.send(":qa\r");
        assert!(clean.child.wait().unwrap().success());

        primary.send("\x03");
        primary.wait("NORMAL");
        primary.send(":quit\r");
        assert!(primary.child.wait().unwrap().success());
    }

    #[tokio::main(flavor = "current_thread")]
    async fn find_ephemeral_clean_dir(draft: &str) -> Option<std::path::PathBuf> {
        let run =
            std::path::PathBuf::from(format!("/tmp/naive-{}", rustix::process::getuid().as_raw()));
        let entries = fs::read_dir(&run).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| !name.starts_with("clean-"))
            {
                continue;
            }
            if !path.join("naive.db").exists() {
                continue;
            }
            if let Ok(rows) = naive_store::read_sessions(&path).await
                && rows.iter().any(|row| row.draft == draft)
            {
                return Some(path);
            }
        }
        None
    }

    #[test]
    fn clean_standalone_preserves_sessions_across_restart_and_cleans_up_on_exit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let xdg_data = dir.join("xdg");
        let xdg_config = dir.join("xdg_config");
        fs::create_dir_all(dir.join("projects/alpha")).unwrap();
        fs::create_dir_all(dir.join("bin")).unwrap();
        let zoxide = dir.join("bin/zoxide");
        fs::write(&zoxide, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&zoxide, fs::Permissions::from_mode(0o755)).unwrap();

        let env = [
            ("XDG_DATA_HOME", Some(xdg_data.as_path())),
            ("XDG_CONFIG_HOME", Some(xdg_config.as_path())),
            ("NAIVE_DATA_DIR", None),
        ];
        let marker = format!("keep-clean-restart-{}", std::process::id());
        let mut terminal =
            Terminal::start_with_env(dir, 100, &["--clean", "--standalone"], false, &env);
        let mut grid = screen_with(100);
        wait_visible(&terminal, &mut grid, "alpha");
        terminal.send("\r");
        wait_visible(&terminal, &mut grid, "Write a message");
        terminal.paste(&marker);
        wait_visible(&terminal, &mut grid, &marker);

        terminal.send("\x03");
        wait_visible(&terminal, &mut grid, "NORMAL");
        let restart = |terminal: &mut Terminal| {
            terminal.send(":restart\r");
            let enter = "\x1b[?1049h";
            let output = terminal.wait(enter);
            let mut grid = screen_with(100);
            grid.vt_write(output.split_once(enter).unwrap().1.as_bytes());
            wait_visible(terminal, &mut grid, &marker);
            wait_screen(terminal, &mut grid, "restored mode", |text| {
                text.contains("NORMAL") || text.contains("INSERT")
            });
            if visible_text(&grid).contains("NORMAL") {
                terminal.send("i");
                wait_visible(terminal, &mut grid, "INSERT");
            }
            terminal.send("\x03");
            wait_visible(terminal, &mut grid, "NORMAL");
            assert!(visible_text(&grid).contains(&marker));
        };
        restart(&mut terminal);
        let ephemeral = find_ephemeral_clean_dir(&marker)
            .expect("restarted --clean --standalone should keep its temporary database");

        restart(&mut terminal);
        assert!(ephemeral.exists());

        terminal.send(":quit\r");
        assert!(terminal.child.wait().unwrap().success());
        assert!(
            !ephemeral.exists(),
            "temporary workspace directory was not removed on exit: {}",
            ephemeral.display()
        );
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
            terminal.send(":quit\r");
            assert!(terminal.child.wait().unwrap().success());
        }
    }

    #[test]
    fn standalone_confirms_quit_through_the_command_line_with_a_live_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let mut terminal = Terminal::with_args(tmp.path(), 100, &["--clean", "--standalone"]);
        terminal.wait("INSERT");
        terminal.send("\x03");
        terminal.wait("NORMAL");
        terminal.send(" t");
        terminal.wait("TERMINAL");
        terminal.send("\x1b[24~");
        terminal.wait("NORMAL");
        terminal.send(":quit\r");
        terminal.wait("again");
        terminal.send(":qa\r");
        assert!(terminal.child.wait().unwrap().success());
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
        terminal.wait("TERMINAL");
        terminal.send("\x1b[24~");
        terminal.wait("NORMAL");
        terminal.send(":update\r");
        terminal.wait("force");
        terminal.send(":update!\r");
        terminal.wait_reopened("INSERT");
        terminal.send("\x03");
        terminal.wait("NORMAL");
        terminal.send(":qa\r");
        assert!(terminal.child.wait().unwrap().success());
    }

    /// A workspace whose agent is a shell. It reports its PID, asks for
    /// approval and reports the PID again when it gets an answer.
    struct Agent {
        tmp: tempfile::TempDir,
    }

    impl Agent {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            fs::create_dir_all(dir.join("projects/alpha")).unwrap();
            fs::create_dir(dir.join("lua")).unwrap();
            fs::create_dir(dir.join("bin")).unwrap();
            let zoxide = dir.join("bin/zoxide");
            fs::write(&zoxide, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(&zoxide, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(
                dir.join("config.lua"),
                r#"
                naive.backends.register("shell", "shell")
                naive.g.backend = "shell"
                naive.g.title_model = nil
                naive.g.sounds = false
                "#,
            )
            .unwrap();
            fs::write(
                dir.join("lua/shell.lua"),
                r#"
                return {
                  capabilities = { history = true, interrupt = true, respond = true, steer = true },
                  connect = function()
                    local live = {}
                    return {
                      submit = function(run, text)
                        if text == "earlier" then
                          run:started("thread")
                          run:final("x", "first-reply")
                          return run:finish("completed")
                        end
                        local process
                        local script = 'echo "begin-$$"; read answer; echo "end-$$"'
                        process = naive.spawn({ "/bin/sh", "-c", script }, {
                          on_line = function(line)
                            if line:find("begin") then
                              run:started("thread")
                              run:final("begin", text == "once more" and ("next-" .. line) or line)
                              run:request {
                                id = "go", kind = "approval", title = "Approval", description = "Continue?",
                                actions = { { id = "approve", label = "Approve" }, { id = "decline", label = "Decline" } },
                              }
                            else
                              run:resolved("go")
                              run:final("end", line)
                              run:finish("completed")
                            end
                          end,
                          on_exit = function() end,
                        })
                        live[run.session] = process
                      end,
                      steer = function(run, text, done)
                        run:final("steer", "accepted-" .. text)
                        done()
                      end,
                      respond = function(run) live[run.session]:send({ ok = true }) end,
                      interrupt = function(run)
                        live[run.session]:kill()
                        run:finish("interrupted")
                      end,
                      -- Like real agents, save a running turn right away.
                      history = function(_, done)
                        done({
                          { prompt = "earlier", items = { { id = "x", kind = "message", status = "completed", text = "first-reply" } }, status = "completed" },
                          { prompt = "hello agent", items = { { id = "partial", kind = "message", status = "interrupted", text = "recovered-tail" } }, status = "interrupted" },
                        })
                      end,
                    }
                  end,
                }
                "#,
            )
            .unwrap();
            Self { tmp }
        }

        fn dir(&self) -> &Path {
            self.tmp.path()
        }

        fn configure(&self, extra: &str) {
            let path = self.dir().join("config.lua");
            let config = fs::read_to_string(&path).unwrap();
            fs::write(path, config + extra).unwrap();
        }

        fn open(&self) -> Terminal {
            Terminal::with_args(self.dir(), 100, &["--config", "config.lua"])
        }

        fn stop(&self, force: bool) -> String {
            let output = Command::new(env!("CARGO_BIN_EXE_naive"))
                .args(["--config", "config.lua", "stop"])
                .args(force.then_some("--force"))
                .current_dir(self.dir())
                .env("NAIVE_DATA_DIR", self.dir().join("data"))
                .output()
                .unwrap();
            String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
        }

        /// Start a turn and return the PID of its process.
        fn begin(&self, terminal: &mut Terminal) -> String {
            let mut grid = terminal.open_project();
            terminal.paste("earlier");
            wait_visible(terminal, &mut grid, "earlier");
            terminal.send("\r");
            wait_visible(terminal, &mut grid, "first-reply");
            terminal.paste("hello agent");
            wait_visible(terminal, &mut grid, "hello agent");
            terminal.send("\r");
            wait_pid(&terminal.output, "begin-")
        }

        fn parent(pid: &str) -> String {
            let output = Command::new("ps")
                .args(["-o", "ppid=", "-p", pid])
                .output()
                .unwrap();
            let parent = String::from_utf8(output.stdout).unwrap().trim().to_owned();
            assert!(parent.parse::<u32>().unwrap() > 1);
            parent
        }

        fn follow_up(terminal: &mut Terminal, mut grid: ghostty_vt::Terminal) -> String {
            terminal.send("i");
            wait_visible(terminal, &mut grid, "INSERT");
            terminal.paste("once more");
            terminal.send("\r");
            let prefix = "next-begin-";
            wait_visible(terminal, &mut grid, prefix);
            let bytes = Formatter::new(&grid, FormatterOptions::new().with_trim(true))
                .unwrap()
                .format_alloc()
                .unwrap();
            let visible = String::from_utf8_lossy(&bytes);
            let pid: String = visible
                .split_once(prefix)
                .unwrap()
                .1
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            assert!(pid.parse::<u32>().is_ok(), "{visible}");
            pid
        }

        /// End the workspace without giving it time to clean up.
        fn crash(&self) {
            std::thread::sleep(Duration::from_millis(500));
            self.kill();
        }

        fn kill(&self) {
            let name = self.dir().file_name().unwrap().to_str().unwrap();
            let pattern = format!("{}.*config.lua server", name.trim_start_matches('.'));
            let status = Command::new("pkill")
                .args(["-KILL", "-f", &pattern])
                .status()
                .unwrap();
            assert!(status.success());
        }

        fn ends(pid: &str) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Self::alive(pid) {
                assert!(Instant::now() < deadline, "{pid} is still running");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn alive(pid: &str) -> bool {
            Command::new("kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        }
    }

    impl Drop for Agent {
        fn drop(&mut self) {
            self.stop(true);
        }
    }

    impl Agent {
        fn images(&self, provider: &str) -> Terminal {
            fs::write(self.dir().join("lua/shell.lua"), provider).unwrap();
            let mut terminal = Terminal::start(self.dir(), 110, &["--config", "config.lua"], true);
            terminal.open_project();
            terminal.paste("show images");
            terminal.send("\r");
            terminal
        }
    }

    impl Terminal {
        fn wait_png(&self, width: u32, height: u32) {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            header.extend(width.to_be_bytes());
            header.extend(height.to_be_bytes());
            self.wait(&STANDARD.encode(header));
        }

        fn reopened_approval(&self) -> ghostty_vt::Terminal {
            let marker = "\x1b[?1049h";
            let output = self.wait(marker);
            let mut grid = screen();
            grid.vt_write(output.split_once(marker).unwrap().1.as_bytes());
            wait_screen(
                self,
                &mut grid,
                "restored first-reply and pending approval",
                |visible| visible.contains("first-reply") && visible.contains("Continue?"),
            );
            grid
        }

        fn restart(&mut self) {
            self.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
            self.send(":restart\r");
        }
    }

    #[test]
    fn backend_children_inherit_the_agent_file_limit() {
        use rustix::process::{Resource, getrlimit};

        let inherited = getrlimit(Resource::Nofile);
        let target = inherited.maximum.unwrap_or(4096).min(4096);
        let Some(current) = inherited.current else {
            return;
        };
        for standalone in [false, true] {
            let agent = Agent::new();
            fs::write(
                agent.dir().join("lua/shell.lua"),
                r#"
                return { connect = function() return {
                  submit = function(run)
                    run:started("test")
                    naive.spawn({ "/bin/sh", "-c", "ulimit -n" }, {
                      on_line = function(line) run:final("limit", "files-" .. line .. "-ok") end,
                      on_exit = function() run:finish("completed") end,
                    })
                  end,
                } end }
            "#,
            )
            .unwrap();
            let mut terminal = if standalone {
                Terminal::with_args(
                    agent.dir(),
                    100,
                    &["--standalone", "--config", "config.lua"],
                )
            } else {
                agent.open()
            };
            let mut grid = terminal.open_project();
            terminal.paste("limit");
            terminal.send("\r");
            wait_visible(
                &terminal,
                &mut grid,
                &format!("files-{}-ok", current.max(target)),
            );
        }
    }

    #[test]
    fn shared_images_survive_adoption_and_keep_the_original_for_zoom() {
        let agent = Agent::new();
        let path = agent.dir().join("projects/alpha/large.png");
        image::RgbImage::new(1600, 200).save(&path).unwrap();
        let mut terminal = agent.images(
            r#"
            return { capabilities = { history = true }, connect = function() return {
              submit = function(run)
                run:started("thread")
                run:final("reply", "![demo](large.png)")
              end,
              history = function(_, done) done({}) end,
            } end }
        "#,
        );
        terminal.wait_png(1440, 180);
        fs::remove_file(path).unwrap();
        terminal.restart();
        terminal.wait_png(1440, 180);
        terminal.send(":images\r");
        terminal.wait_png(1600, 200);
    }

    #[test]
    fn shared_tool_bytes_and_restored_file_placeholders_reach_the_terminal() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let agent = Agent::new();
        let path = agent.dir().join("projects/alpha/history.png");
        image::RgbImage::new(128, 48).save(&path).unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(64, 32)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let mut terminal = agent.images(
            &r#"
            return { capabilities = { history = true }, connect = function() return {
              submit = function(run)
                run:started("thread")
                run:final("reply", "![restored](history.png)")
                run:item { id = "tool", kind = "tool", title = "Chart", status = "completed",
                  data = { thumbnail = naive.thumbnail { base64 = "PNG" } } }
                run:final("done", "ChartReady")
                run:finish("completed")
              end,
              history = function(_, done)
                done({ { prompt = "show images", status = "completed",
                  items = { { id = "reply", kind = "message", status = "completed",
                    text = "![restored](history.png)" } } } })
              end,
            } end }
        "#
            .replace("PNG", &STANDARD.encode(bytes.into_inner())),
        );
        terminal.wait("ChartReady");
        terminal.send("\x1b");
        std::thread::sleep(Duration::from_millis(200));
        terminal.send(":images\r");
        terminal.wait_png(64, 32);
        terminal.send("q");
        terminal.restart();
        terminal.wait_png(128, 48);
    }

    #[test]
    fn a_running_turn_and_its_pending_approval_survive_a_restart() {
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        for _ in 0..2 {
            terminal.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        let host = Agent::parent(&pid);
        let config = agent.dir().join("config.lua");
        let original = fs::read_to_string(&config).unwrap();
        fs::write(
            &config,
            format!("{original}\nnaive.g.hide_sidebar = true\n"),
        )
        .unwrap();
        for _ in 0..2 {
            terminal.send(":lua naive.system({'sleep', '0.5'}, {cwd = '/'}, function() end)\r");
            terminal.send(":restart\r");
            terminal.reopened_approval();
            assert!(Agent::alive(&pid));
        }
        terminal.send("gay");
        wait_visible(&terminal, &mut screen(), &format!("end-{pid}"));
        Agent::ends(&pid);

        terminal.send(":restart\r");
        let mut grid = screen();
        let opened = terminal.wait_after("\x1b[?1049h", "first-reply");
        grid.vt_write(opened.as_bytes());
        let next = Agent::follow_up(&mut terminal, grid);
        assert_eq!(Agent::parent(&next), host);
        terminal.send("\x1b");
        std::thread::sleep(Duration::from_millis(200));
        terminal.send("gay");
        wait_visible(&terminal, &mut screen(), &format!("end-{next}"));
    }

    #[tokio::main(flavor = "current_thread")]
    async fn remote_control_is_denied(data: &Path, port: u16) {
        use naive_protocol::{
            ClientFrame, ClientRequest as C, DaemonEvent as E, DaemonReply as R, VERSION, frame,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(data.join("remote.json")).unwrap()).unwrap();
        let target=serde_json::from_value(serde_json::json!({
            "name":"Office","key":saved["computers"][0]["key"],"command":["nc","127.0.0.1",port.to_string()]
        })).unwrap();
        let probe = async {
            for first in [true, false] {
                let mut stream = naive_remote::connect(data, &target).await.unwrap();
                let requests = if first {
                    vec![C::Stop { force: true }]
                } else {
                    vec![
                        C::Hello(VERSION),
                        C::Stop { force: true },
                        C::Restart {
                            force: true,
                            data: None,
                        },
                        C::WindowResult {
                            token: 1,
                            accepted: true,
                        },
                    ]
                };
                for (id, request) in (0..).zip(requests) {
                    let hello = matches!(request, C::Hello(_));
                    stream
                        .write_all(&frame::encode(&ClientFrame::Request { id, request }).unwrap())
                        .await
                        .unwrap();
                    loop {
                        let len = stream.read_u32().await.unwrap();
                        let mut bytes = vec![0; len as usize];
                        stream.read_exact(&mut bytes).await.unwrap();
                        if let E::Reply { id: reply, result } =
                            serde_json::from_slice(&bytes).unwrap()
                        {
                            assert_eq!(reply, id);
                            if hello {
                                let R::Welcome { capabilities, .. } = result.unwrap() else {
                                    panic!()
                                };
                                assert_eq!(
                                    capabilities,
                                    naive_protocol::WorkspaceCapabilities {
                                        remote: true,
                                        ..Default::default()
                                    }
                                );
                            } else {
                                assert!(result.unwrap_err().contains("Local workspace control"));
                            }
                            break;
                        }
                    }
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), probe)
            .await
            .unwrap();
    }

    /// Runs the CLI client of a paired computer in this terminal, as a standalone window does.
    const NEST: &str = r#"
        naive.on_client(function()
          naive.commands.add("nest",function(name)
            local command={naive.executable}
            for _,arg in ipairs(naive.config_args) do table.insert(command,arg) end
            for _,arg in ipairs{"connect","--",name} do table.insert(command,arg) end
            naive.system(command,{cwd=".",foreground=true})
          end,{desc="Open a computer in this terminal",args=true})
        end)
    "#;

    #[test]
    fn interrupting_a_dial_returns_to_the_local_workspace() {
        for (flags, command) in [
            (&["--config", "config.lua"][..], ":nest Slow\r"),
            (
                &["--config", "config.lua", "--standalone"],
                ":connect Slow\r",
            ),
        ] {
            let laptop = Agent::new();
            laptop.configure(r#"
                naive.remote.register("stall", {
                  share=function() return "desk" end,
                  connect=function()
                    return {command={"sh","-c","echo dialing >/dev/tty; exec sleep 30"}}
                  end
                })
                naive.remote.computers=function()
                  return {{name="Slow",transport="stall",address="desk",port=4281,key=string.rep("ab",32)}}
                end
            "#);
            laptop.configure(NEST);
            let mut client = Terminal::with_args(laptop.dir(), 100, flags);
            client.open_project();
            client.send("\x03");
            client.wait("NORMAL");
            client.send(command);
            client.wait("dialing");
            let interrupt = Instant::now();
            client.send("\x03");
            client.wait("NORMAL");
            assert!(interrupt.elapsed() < Duration::from_secs(10));
            client.send("i");
            client.wait("INSERT");
        }
    }

    #[test]
    fn a_pending_connection_leaves_the_workspace_usable_until_cancelled() {
        let laptop = Agent::new();
        let marker = laptop.dir().join("dialing");
        laptop.configure(
            &r#"
            naive.remote.register("stall", {
              share=function() return "desk" end,
              connect=function()
                return {command={"sh","-c","echo $$ >'MARKER'; exec sleep 30"}}
              end
            })
            naive.remote.computers=function()
              return {{name="Slow",transport="stall",address="desk",port=4281,key=string.rep("ab",32)}}
            end
        "#
            .replace("MARKER", marker.to_str().unwrap()),
        );
        let mut client = laptop.open();
        let mut grid = screen();
        wait_visible(&client, &mut grid, "alpha");
        client.send("\r");
        wait_visible(&client, &mut grid, "Write a message");
        client.send("\x03");
        wait_visible(&client, &mut grid, "NORMAL");
        client.send(":connect Slow\r");
        wait_visible(&client, &mut grid, "Connecting to Slow");
        client.send("i");
        wait_visible(&client, &mut grid, "INSERT");
        client.paste("still typing");
        wait_visible(&client, &mut grid, "still typing");
        let deadline = Instant::now() + Duration::from_secs(5);
        let pid = loop {
            let text = fs::read_to_string(&marker).unwrap_or_default();
            if let Ok(pid) = text.trim().parse() {
                break nix::unistd::Pid::from_raw(pid);
            }
            assert!(Instant::now() < deadline, "the transport did not start");
            std::thread::sleep(Duration::from_millis(30));
        };
        client.send("\x03");
        wait_visible(&client, &mut grid, "NORMAL");
        client.send(":disconnect\r");
        wait_visible(&client, &mut grid, "Stopped connecting to Slow");
        wait_hidden(&client, &mut grid, "Connecting to Slow");
        let deadline = Instant::now() + Duration::from_secs(5);
        while nix::sys::signal::kill(pid, None).is_ok() {
            assert!(Instant::now() < deadline, "the transport kept running");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    #[test]
    fn stopped_foreground_job_resumes_and_returns_the_terminal() {
        let agent = Agent::new();
        agent.configure(r#"
            naive.on_client(function()
              naive.commands.add("pausejob",function()
                naive.system({"sh","-c","echo before-stop; read line; kill -TSTP $$; echo after-stop; read line; exit 7"},
                  {foreground=true,timeout=5000})
              end,"Stop a foreground job")
            end)
        "#);
        let mut client = agent.open();
        client.open_project();
        client.send("\x03");
        client.wait("NORMAL");
        client.send(":pausejob\r");
        client.wait("before-stop");
        client.send("\r");
        client.wait("after-stop");
        client.send("\r");
        client.wait("NORMAL");
        client.send("i");
        client.wait("INSERT");
    }

    #[test]
    fn successful_foreground_job_leaves_background_children_running() {
        let agent = Agent::new();
        agent.configure(
            r#"
            naive.on_client(function()
              naive.commands.add("background",function()
                naive.system({"sh","-c","sleep 20 </dev/null >/dev/null 2>&1 & echo spawned-$!"},
                  {foreground=true})
              end,"Start a background process")
            end)
        "#,
        );
        let mut client = agent.open();
        client.open_project();
        client.send("\x03");
        client.wait("NORMAL");
        client.send(":background\r");
        let pid = wait_pid(&client.output, "spawned-");
        client.wait("NORMAL");
        assert!(Agent::alive(&pid));
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
    }

    #[test]
    fn cancelling_foreground_jobs_ends_descendants() {
        let agent = Agent::new();
        agent.configure(
            r#"
            naive.on_client(function()
              local argv={"sh","-c","trap 'wait; exit' TERM; sleep 30 & echo descendant-$!; wait"}
              naive.commands.add("expire",function()
                naive.system(argv,{foreground=true,timeout=1000})
              end,"Time out a foreground job")
              naive.commands.add("cancel",function()
                local job=naive.system(argv,{foreground=true},function() end)
                naive.defer(1000,function() job:kill() end)
              end,"Cancel a foreground job")
            end)
        "#,
        );
        let mut client = agent.open();
        client.open_project();
        client.send("\x03");
        client.wait("NORMAL");
        for command in [":expire\r", ":cancel\r"] {
            client.send(command);
            let pid = wait_pid(&client.output, "descendant-");
            client.wait("NORMAL");
            Agent::ends(&pid);
        }
    }

    fn restored(mut nested: Terminal) {
        assert!(nested.child.wait().unwrap().success());
        use nix::sys::termios::LocalFlags;
        let flags = nested.master.get_termios().unwrap().local_flags;
        assert!(
            flags.contains(LocalFlags::ICANON | LocalFlags::ECHO | LocalFlags::ISIG),
            "{flags:?}"
        );
        let cleanup: Vec<_> = nested.output.iter().flatten().collect();
        let cleanup = String::from_utf8_lossy(&cleanup);
        assert!(cleanup.contains("\x1b[?1049l") && cleanup.contains("\x1b[?1000l"));
    }

    #[tokio::main(flavor = "current_thread")]
    async fn studio_session_saved(agent: &Agent, uuid: &str) -> bool {
        naive_store::read_sessions(&agent.dir().join("data"))
            .await
            .unwrap()
            .iter()
            .any(|row| row.uuid.to_string() == uuid)
    }

    #[test]
    fn multi_daemon_client_keeps_local_turns_and_shells_on_revocation() {
        let host = Agent::new();
        let laptop = Agent::new();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let transport = r#"
            naive.remote.register("pipe", {
              share=function() return "desk" end,
              connect=function(_,port) return {command={"nc","127.0.0.1",tostring(port)}} end
            })
            naive.remote.setup{transport="pipe",name="Office",port=PORT}
            naive.on_client(function()
              naive.commands.add("removepeer",function()
                local devices=assert(naive.bridge.call("naive.remote.share",{action="devices"}))
                assert(naive.bridge.call("naive.remote.share",{action="revoke",key=devices[1].key}))
              end,"Remove laptop")
            end)
        "#
        .replace("PORT", &port.to_string());
        host.configure(&transport);
        for (agent, name) in [(&host, "studio"), (&laptop, "laptop")] {
            fs::write(agent.dir().join("projects/alpha/location"), name).unwrap();
            fs::write(
                agent.dir().join("lua/shell.lua"),
                r#"return {
              capabilities={interrupt=true},connect=function()
                local live={}
                return {
                  submit=function(run,text)
                    live[run.session]=naive.spawn({"/bin/sh","-c","echo $0 > \"$1\"; echo ready; read line",text,"$MARK"},{
                      on_line=function() run:started(text) run:final("turn", "running-"..text) end,
                      on_exit=function() run:finish("completed") end
                    })
                  end,
                  interrupt=function(run) live[run.session]:kill() end
                }
              end
            }"#
                .replace("$MARK", agent.dir().join("turn").to_str().unwrap()),
            )
            .unwrap();
        }
        let mut control = host.open();
        let mut grid = screen();
        let code = invite(&mut control, &mut grid);
        laptop.configure(&transport);
        laptop.configure(&r#"
          naive.on_client(function()
            local function add(name,fn) naive.commands.add(name,fn,name) end
            add("mounttest",function()
              local target=naive.json.decode(naive.remote.resolve(naive.json.encode{host="pipe:desk:PORT",code="CODE"}))
              assert(not target.error,target.error)
              target.name="studio"
              naive.hosts.connect(target,function(ok,err)
                assert(ok,err)
                assert(#naive.hosts.list()==2)
                local sessions=naive.sessions.list()
                assert(#sessions==2 and not sessions[1].host and sessions[2].host=="studio")
                naive.notify("mounted-both")
              end)
            end)
            add("services",function()
              local paths=naive.projects.scan(nil,{host="studio"})
              local cwd=assert(paths[1])
              assert(naive.host.read(cwd.."/location",{host="studio"})=="studio")
              assert(naive.host.list_files(cwd,{host="studio",query="location"})[1]=="location")
              local result=naive.host.system({"sh","-c","cd \"$NAIVE_PROJECTS\" && pwd -P"},{host="studio",cwd="/"})
              assert(cwd==result.stdout:match("([^\n]+)").."/alpha",result.stdout)
              naive.notify("services-ok")
            end)
            add("localturn",function()
              naive.sessions.create{cwd=naive.projects.current(),background=true,prompt="local-turn",title="local-turn"}
            end)
            add("farturn",function()
              naive.sessions.create({host="studio",cwd=naive.sessions.list()[2].cwd,title="OnlyStudio",prompt="studio-turn"},function(session)
                assert(session.host=="studio")
                assert(naive.fs.write("UUID_PATH",session.uuid))
                naive.notify("remote-created")
              end)
            end)
            add("shelltest",function()
              naive.terminals.open{window=true,command={"sh","-c","echo pty-$(cat location)-$(cat $NAIVE_PROJECTS/alpha/location); exec sh"}}
            end)
            add("bothshells",function()
              local t=naive.terminals.list()
              local working={}
              for _,s in ipairs(naive.sessions.list()) do
                if s.status=="working" then working[s.host or "local"]=true end
              end
              assert(working.studio and working["local"])
              assert(#t==2 and t[1].id~=t[2].id and t[1].host=="studio" and not t[2].host)
              naive.notify("two-shells")
            end)
            naive.state.watch(naive.hosts.connections,function(current, previous)
              if previous.studio and not current.studio then
                assert(#naive.hosts.list()==1)
                local t=naive.terminals.list()
                assert(#t==1 and not t[1].host)
                local sessions=naive.sessions.list()
                assert(#sessions==2 and not sessions[1].host and not sessions[2].host)
                assert(naive.sessions.list({active=true})[1])
                naive.notify("only-local")
              end
            end)
            add("backtoshell",function()
              naive.terminals.open{resource=naive.terminals.list()[1].resource}
            end)
          end)
        "#.replace("PORT",&port.to_string()).replace("CODE",&code).replace("UUID_PATH",laptop.dir().join("uuid").to_str().unwrap()));
        let mut client = laptop.open();
        let mut screen = screen();
        wait_visible(&client, &mut screen, "alpha");
        for (input, expected) in [
            ("\r", "Write a message"),
            ("\x03", "NORMAL"),
            (":mounttest\r", "mounted-both"),
            (":services\r", "services-ok"),
            (":shelltest\r", "pty-laptop-laptop"),
            ("\x1b[24~", "NORMAL"),
            (":localturn\r", "local-turn"),
            (":farturn\r", "remote-created"),
        ] {
            client.send(input);
            wait_visible(&client, &mut screen, expected);
        }
        for (agent, name) in [(&host, "studio-turn"), (&laptop, "local-turn")] {
            let deadline = Instant::now() + Duration::from_secs(10);
            while fs::read_to_string(agent.dir().join("turn"))
                .unwrap_or_default()
                .trim()
                != name
            {
                assert!(Instant::now() < deadline, "missing {name}");
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let uuid = fs::read_to_string(laptop.dir().join("uuid")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !studio_session_saved(&host, &uuid) {
            assert!(
                Instant::now() < deadline,
                "remote UUID {uuid} missing in SQLite"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(!studio_session_saved(&laptop, &uuid));
        client.send("\x03:shelltest\r");
        wait_visible(&client, &mut screen, "pty-studio-studio");
        client.send("\x1b[24~");
        wait_visible(&client, &mut screen, "NORMAL");
        client.send(":bothshells\r");
        wait_visible(&client, &mut screen, "two-shells");
        control.send(":removepeer\r");
        wait_visible(&client, &mut screen, "only-local");
        client.send(":backtoshell\r");
        wait_visible(&client, &mut screen, "TERMINAL");
        client.send("echo $((91000+373))\r");
        wait_visible(&client, &mut screen, "91373");
    }

    #[test]
    fn auto_pair_remounts_after_restart_and_revocation_requires_a_code() {
        let host = Agent::new();
        let laptop = Agent::new();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let config = r#"
            naive.remote.register("pipe", {
              bind=function() return "127.0.0.1" end,
              share=function() return "studio" end,
              authorize=function(peer) return peer:match("^127%.0%.0%.1:%d+$") ~= nil end,
              connect=function(address)
                assert(address=="studio")
                return {tcp="127.0.0.1:PORT"}
              end
            })
            naive.remote.setup{transport="pipe",name="studio",port=PORT}
            naive.on_client(function()
              naive.commands.add("studio",function()
                naive.sessions.set_title(naive.sessions.list({active=true})[1].id,"StudioProject")
              end,"Name the session")
              naive.commands.add("revoke",function()
                local devices=assert(naive.bridge.call("naive.remote.share",{action="devices"}))
                assert(devices[1].connected)
                assert(naive.bridge.call("naive.remote.share",{action="revoke",key=devices[1].key}))
                naive.notify("Revoked access")
              end,"Remove the connected client")
            end)
        "#
        .replace("PORT", &port.to_string());
        host.configure(&config);
        laptop.configure(&config);
        let mut control = host.open();
        let mut grid = screen();
        invite(&mut control, &mut grid);
        control.send(":studio\r");
        wait_visible(&control, &mut grid, "StudioProject");

        let mut client = laptop.open();
        let mut view = screen();
        wait_visible(&client, &mut view, "alpha");
        client.send("\r");
        wait_visible(&client, &mut view, "Write a message");
        client.send("\x03");
        wait_visible(&client, &mut view, "NORMAL");
        client.send(":connect studio\r");
        wait_visible(&client, &mut view, "StudioProject");
        client.send(":quit\r");
        assert!(client.child.wait().unwrap().success());
        let mut client = laptop.open();
        let mut view = screen();
        wait_visible(&client, &mut view, "StudioProject");
        client.send("\x03");
        wait_visible(&client, &mut view, "NORMAL");
        assert!(host.stop(true).contains("Naive stopped"));
        wait_hidden(&client, &mut view, "StudioProject");
        wait_visible(&client, &mut view, "Disconnected from studio, reconnecting");
        let mut control = host.open();
        let mut grid = screen();
        wait_visible(&control, &mut grid, "StudioProject");
        control.send("\x03");
        wait_visible(&control, &mut grid, "NORMAL");
        wait_visible(&client, &mut view, "StudioProject");
        control.send(":revoke\r");
        wait_visible(&control, &mut grid, "Revoked access");
        wait_hidden(&client, &mut view, "StudioProject");
        wait_visible(&client, &mut view, "no longer paired");
        client.send(":connect\r");
        wait_visible(&client, &mut view, "paired · pipe");
        client.send("\x18");
        wait_visible(&client, &mut view, "Forgot studio");
        client.send(":connect studio\r");
        wait_visible(&client, &mut view, "Code that :share shows");
    }

    #[test]
    fn connect_shows_both_computers_and_disconnect_removes_one() {
        let host = Agent::new();
        let laptop = Agent::new();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let transport = r#"
            naive.remote.register("pipe", {
              share=function() return "desk" end,
              connect=function(_,port) return {command={"nc","127.0.0.1",tostring(port)}} end
            })
            naive.remote.setup{transport="pipe",name="studio",port=PORT}
            naive.on_client(function()
              naive.commands.add("rename",function(title)
                naive.sessions.set_title(naive.sessions.list({active=true})[1].id,title)
              end,{desc="Name the session",args=true})
            end)
        "#
        .replace("PORT", &port.to_string());
        host.configure(&transport);
        laptop.configure(&transport);
        fs::create_dir(host.dir().join("projects/alpha/made")).unwrap();
        host.configure(
            r#"
            require("naive.checkouts").create=function(path,done) done{cwd=path.."/made"} end
        "#,
        );

        let mut control = host.open();
        let mut grid = screen();
        let code = invite(&mut control, &mut grid);
        control.send(":rename Farwork\r");
        wait_visible(&control, &mut grid, "Farwork");

        let mut client = laptop.open();
        let mut screen = screen();
        wait_visible(&client, &mut screen, "alpha");
        client.send("\r");
        wait_visible(&client, &mut screen, "Write a message");
        client.send("\x03");
        wait_visible(&client, &mut screen, "NORMAL");
        client.send(":rename Nearwork\r");
        wait_visible(&client, &mut screen, "Nearwork");
        assert!(!visible_text(&screen).contains("@studio"));

        client.send(&format!(":connect pipe:desk:{port}\r"));
        wait_visible(&client, &mut screen, "Code that :share shows");
        client.send(&format!("{code}\r"));
        wait_visible(&client, &mut screen, "Connected to studio · 1 session");
        wait_visible(&client, &mut screen, "@studio");
        wait_visible(&client, &mut screen, "Nearwork");
        wait_visible(&client, &mut screen, "Farwork");

        client.send(":connect studio\r");
        wait_visible(&client, &mut screen, "@studio ");
        wait_visible(&client, &mut screen, "Farwork");

        client.send(":disconnect\r");
        wait_visible(&client, &mut screen, "Disconnected from studio");
        wait_hidden(&client, &mut screen, "Farwork");
        wait_hidden(&client, &mut screen, "@studio");
        wait_visible(&client, &mut screen, "Nearwork");

        client.send(":connect studio\r");
        wait_visible(&client, &mut screen, "Connected to studio · 1 session");
        wait_visible(&client, &mut screen, "@studio");

        let project = host.dir().join("projects/alpha");
        client.send(&format!(":new project={} host=studio\r", project.display()));
        wait_visible(&client, &mut screen, "@studio ");
        wait_visible(&client, &mut screen, "INSERT");
        client.paste("go");
        client.send("\r");
        wait_visible(&client, &mut screen, "projects/alpha/made");
    }

    #[test]
    fn encrypted_workspace_keeps_views_independent_and_revokes_live_clients() {
        let host = Agent::new();
        let laptop = Agent::new();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let transport = r#"
            naive.remote.register("pipe",{
              share=function() assert(naive.role=="daemon") return "desk" end,
              connect=function(address,port)
                assert(naive.role=="client" and address=="desk")
                return {command={"nc","127.0.0.1",tostring(port)}}
              end
            })
            naive.remote.setup{transport="pipe",name="Office",port=PORT}
            naive.on_client(function()
              local remote=naive.host.remote
              naive.commands.add("scope",function()
                local s=naive.sessions.list({active=true})[1]
                naive.notify("scope-"..tostring(remote).."-"..s.id.."-"..naive.sessions.draft(s.id))
              end,"Check the client")
              naive.commands.add("second",function()
                naive.sessions.create{cwd=naive.projects.current(),title="Session Bravo"}
              end,"Create another session")
              naive.commands.add("probe",function()
                local value,reason=naive.bridge.call("naive.remote.share",{action="status"})
                assert(value==nil and reason:find("Only local clients"))
                naive.notify("Management refused")
              end,"Probe the remote bridge")
              naive.commands.add("revoke",function()
                local devices=assert(naive.bridge.call("naive.remote.share",{action="devices"}))
                assert(devices[1].connected)
                assert(naive.bridge.call("naive.remote.share",{action="revoke",key=devices[1].key}))
                naive.notify("Removed laptop")
              end,"Remove the connected client")
            end)
        "#
        .replace("PORT", &port.to_string());
        host.configure(&transport);
        laptop.configure(&transport);
        laptop.configure(NEST);
        fs::write(host.dir().join("lua/shell.lua"),r#"return {capabilities={},connect=function() return {
            submit=function(run,text) run:started("turn") run:final("answer","answered-"..text) run:finish("completed") end
        } end}"#).unwrap();
        let mut local = host.open();
        let mut grid = screen();
        wait_visible(&local, &mut grid, "alpha");
        local.send("\r");
        wait_visible(&local, &mut grid, "Write a message");
        local.paste("localdraft");
        wait_visible(&local, &mut grid, "localdraft");
        local.send("\x03");
        wait_visible(&local, &mut grid, "NORMAL");
        local.send(":share\r");
        wait_visible(&local, &mut grid, "copy code");
        let bytes = Formatter::new(&grid, FormatterOptions::new().with_trim(true))
            .unwrap()
            .format_alloc()
            .unwrap();
        let visible = String::from_utf8_lossy(&bytes);
        assert!(visible.contains(":connect pipe:desk"));
        let code = visible
            .split_whitespace()
            .find(|part| part.len() == 19 && part.matches('-').count() == 3)
            .unwrap();
        let address = format!("pipe:desk:{port}");
        let connect = || {
            Terminal::with_args(
                laptop.dir(),
                100,
                &["--config", "config.lua", "connect", &address],
            )
        };
        let mut remote = connect();
        let mut remote_grid = screen();
        wait_visible(&remote, &mut remote_grid, "Pairing code");
        remote.send(&format!("{code}\r"));
        wait_visible(&remote, &mut remote_grid, "NORMAL");
        remote_control_is_denied(&laptop.dir().join("data"), port);
        remote.send(":scope\r");
        wait_visible(&remote, &mut remote_grid, "scope-true-1-");
        remote.send(":probe\r");
        wait_visible(&remote, &mut remote_grid, "Management refused");
        remote.send(":share\r");
        wait_visible(&remote, &mut remote_grid, "Sharing is only available");
        remote.send(":restart\r");
        wait_visible(
            &remote,
            &mut remote_grid,
            "Restart is only available on the local computer",
        );
        fs::write(
            host.dir().join("bin/zoxide"),
            "#!/bin/sh\necho /work/host-project\n",
        )
        .unwrap();
        remote.send(":new\r");
        wait_visible(&remote, &mut remote_grid, "host-project");
        remote.send("\x03");
        wait_visible(&remote, &mut remote_grid, "NORMAL");
        remote.send(":second\r");
        wait_visible(&remote, &mut remote_grid, "Session Bravo");
        wait_visible(&remote, &mut remote_grid, "INSERT");
        remote.paste("privatedraft");
        wait_visible(&remote, &mut remote_grid, "privatedraft");
        wait_visible(&local, &mut grid, "Session Bravo");
        local.send(":scope\r");
        wait_visible(&local, &mut grid, "scope-false-1-localdraft");
        remote.send("\r");
        wait_visible(&remote, &mut remote_grid, "answered-privatedraft");
        remote.send("\x03");
        wait_visible(&remote, &mut remote_grid, "NORMAL");
        remote.send(":scratch\r");
        wait_visible(&remote, &mut remote_grid, "No project");
        wait_visible(&remote, &mut remote_grid, "INSERT");
        let scratch = |agent: &Agent| {
            fs::read_dir(agent.dir().join("data"))
                .unwrap()
                .any(|entry| {
                    entry
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".naive-scratch-")
                })
        };
        assert!(scratch(&host));
        assert!(!scratch(&laptop));
        remote.send("\x03");
        wait_visible(&remote, &mut remote_grid, "NORMAL");
        remote.send(":quit\r");
        assert!(remote.child.wait().unwrap().success());
        let mut again = connect();
        let mut again_grid = screen();
        wait_visible(&again, &mut again_grid, "NORMAL");
        again.send(" t");
        wait_visible(&again, &mut again_grid, "TERMINAL");
        again.send("echo $((500000+323))\r");
        wait_visible(&again, &mut again_grid, "500323");
        let mut nested = laptop.open();
        let mut nested_grid = screen();
        wait_visible(&nested, &mut nested_grid, "alpha");
        nested.send("\r");
        wait_visible(&nested, &mut nested_grid, "Write a message");
        nested.send("\x03");
        wait_visible(&nested, &mut nested_grid, "NORMAL");
        let enter = |nested: &mut Terminal| {
            nested.send(":nest Office\r");
            nested.wait_reopened("NORMAL");
            let mut grid = screen();
            nested.send(":scope\r");
            wait_visible(nested, &mut grid, "scope-true-");
        };
        let back = |nested: &mut Terminal| {
            nested.wait_reopened("NORMAL");
            let mut grid = screen();
            nested.send(":scope\r");
            wait_visible(nested, &mut grid, "scope-false-");
        };
        enter(&mut nested);
        nested.send(":quit\r");
        back(&mut nested);
        enter(&mut nested);
        let mut control = laptop.open();
        control.wait("NORMAL");
        control.send(":restart\r");
        back(&mut nested);
        enter(&mut nested);
        control.wait_reopened("NORMAL");
        enter(&mut control);
        let pid = nix::unistd::Pid::from_raw(control.child.process_id().unwrap() as i32);
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
        restored(control);
        laptop.stop(true);
        restored(nested);
        local.send(":revoke\r");
        wait_visible(&local, &mut grid, "Removed laptop");
        again.wait("Disconnected from Office");
        assert!(!again.child.wait().unwrap().success());
        let mut refused = connect();
        wait_visible(&refused, &mut screen(), "no longer paired");
        assert!(!refused.child.wait().unwrap().success());
        let mut returned = laptop.open();
        let mut returned_grid = screen();
        wait_visible(&returned, &mut returned_grid, "NORMAL");
        returned.send(":connect Office\r");
        wait_visible(&returned, &mut returned_grid, "no longer paired");
    }

    #[test]
    fn invalid_plugin_reply_only_disconnects_its_sender() {
        use naive_protocol::{ClientFrame, ClientRequest, PluginMessage, VERSION, frame};
        let agent = Agent::new();
        let mut healthy = agent.open();
        healthy.open_project();
        let key = fs::read_dir(agent.dir().join("data"))
            .unwrap()
            .find_map(|entry| {
                let name = entry.ok()?.file_name();
                Some(
                    name.to_str()?
                        .strip_prefix("server-")?
                        .strip_suffix(".lock")?
                        .to_owned(),
                )
            })
            .unwrap();
        let uid = rustix::process::getuid().as_raw();
        let mut bad =
            std::os::unix::net::UnixStream::connect(format!("/tmp/naive-{uid}/{key}.sock"))
                .unwrap();
        bad.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        for message in [
            ClientFrame::Request {
                id: 1,
                request: ClientRequest::Hello(VERSION),
            },
            ClientFrame::Plugin(PluginMessage::PluginReply {
                id: u64::MAX,
                result: naive_protocol::PluginResult::Ok(serde_json::Value::Null),
                unhandled: false,
            }),
        ] {
            bad.write_all(&frame::encode(&message).unwrap()).unwrap();
        }
        let mut data = Vec::new();
        bad.read_to_end(&mut data).unwrap();
        assert!(matches!(
            frame::decode::<naive_protocol::DaemonEvent>(&mut data.as_slice()).unwrap(),
            Some(naive_protocol::DaemonEvent::Reply {
                id: 1,
                result: Ok(_)
            })
        ));
        healthy.paste("still here");
        healthy.send("\r");
        healthy.wait("begin-");
    }

    fn screen() -> ghostty_vt::Terminal {
        screen_with(100)
    }

    fn screen_with(cols: u16) -> ghostty_vt::Terminal {
        ghostty_vt::Terminal::new(TerminalOptions {
            cols,
            rows: 24,
            ..Default::default()
        })
        .unwrap()
    }

    fn visible_text(screen: &ghostty_vt::Terminal) -> String {
        let bytes = Formatter::new(screen, FormatterOptions::new().with_trim(true))
            .unwrap()
            .format_alloc()
            .unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn wait_screen(
        client: &Terminal,
        screen: &mut ghostty_vt::Terminal,
        expected: &str,
        matches: impl Fn(&str) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let visible = visible_text(screen);
            if matches(&visible) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(output) = client.output.recv_timeout(left) else {
                panic!("{expected} in {visible}");
            };
            screen.vt_write(&output);
        }
    }

    fn wait_visible(client: &Terminal, screen: &mut ghostty_vt::Terminal, text: &str) {
        wait_screen(
            client,
            screen,
            &format!("{text:?} not visible"),
            |visible| visible.contains(text),
        );
    }

    fn wait_hidden(client: &Terminal, screen: &mut ghostty_vt::Terminal, text: &str) {
        wait_screen(
            client,
            screen,
            &format!("{text:?} still visible"),
            |visible| !visible.contains(text),
        );
    }

    /// Open a session, share the workspace and return the pairing code.
    fn invite(control: &mut Terminal, grid: &mut ghostty_vt::Terminal) -> String {
        wait_visible(control, grid, "alpha");
        control.send("\r");
        wait_visible(control, grid, "Write a message");
        control.send("\x03");
        wait_visible(control, grid, "NORMAL");
        control.send(":share\r");
        wait_visible(control, grid, "copy code");
        let code = visible_text(grid)
            .split_whitespace()
            .find(|part| part.len() == 19 && part.matches('-').count() == 3)
            .unwrap()
            .to_owned();
        control.send("q");
        code
    }

    #[test]
    fn terminal_picker_previews_and_ends_a_shared_shell() {
        let agent = Agent::new();
        let mut viewer = agent.open();
        let mut grid = viewer.open_project();
        viewer.send("\x1b");
        wait_visible(&viewer, &mut grid, "NORMAL");
        viewer.send(" t");
        wait_visible(&viewer, &mut grid, "TERMINAL");
        viewer.send("echo $((723000 + 45))\r");
        wait_visible(&viewer, &mut grid, "723045");
        viewer.send("\x01o");
        wait_visible(&viewer, &mut grid, "^x kill");
        wait_visible(&viewer, &mut grid, "723045");
        viewer.send("\x18");
        wait_hidden(&viewer, &mut grid, "^x kill");
        wait_visible(&viewer, &mut grid, "Write a message");
        viewer.send("\x01o");
        wait_visible(&viewer, &mut grid, "No running terminals");
    }

    #[test]
    fn hiding_an_alternate_screen_preserves_shell_output_and_scrollback() {
        let agent = Agent::new();
        let mut viewer = agent.open();
        let mut grid = screen();
        wait_visible(&viewer, &mut grid, "alpha");
        viewer.send("\r");
        wait_visible(&viewer, &mut grid, "Write a message");
        viewer.send("\x1b");
        wait_visible(&viewer, &mut grid, "NORMAL");
        viewer.send(" t");
        wait_visible(&viewer, &mut grid, "TERMINAL");
        viewer.send("python3 -c 'for i in range(40): print(\"history-%02d\" % i)'\r");
        wait_visible(&viewer, &mut grid, "history-39");
        viewer.send(
            "printf '\\033[?1049h\\033[Heditor-%s' active; read -r line; printf '\\033[?1049l'\r",
        );
        wait_visible(&viewer, &mut grid, "editor-active");
        viewer.send("\x1b[24~");
        wait_visible(&viewer, &mut grid, "NORMAL");
        viewer.send(" t");
        wait_visible(&viewer, &mut grid, "editor-active");
        viewer.send("\r");
        wait_visible(&viewer, &mut grid, "history-39");
        viewer.send(&"\x1b[<64;60;10M".repeat(8));
        wait_visible(&viewer, &mut grid, "history-10");
    }

    #[test]
    fn shell_receives_a_burst_of_two_thousand_keystrokes() {
        let agent = Agent::new();
        let mut viewer = agent.open();
        viewer.open_project();
        viewer.send("\x1b");
        viewer.wait("NORMAL");
        viewer.send(" t");
        viewer.wait("TERMINAL");
        viewer.send("stty raw -echo; echo $((880000 + 1)); python3 -c 'import sys; print(880000 + sys.stdin.buffer.read(2000).count(120))'; stty sane\r");
        viewer.wait("880001");
        viewer.send(&"x".repeat(2000));
        viewer.wait("882000");
        viewer.send("echo $((700000+1))\r");
        viewer.wait("700001");
    }

    #[test]
    fn shell_flood_keeps_viewer_and_unattached_client_responsive() {
        let agent = Agent::new();
        let mut viewer = agent.open();
        viewer.open_project();
        let mut other = agent.open();
        other.wait("NORMAL");
        viewer.send("\x1b");
        viewer.wait("NORMAL");
        viewer.send(" t");
        viewer.wait("TERMINAL");
        viewer.send("python3 -c 'print(\"x\"*4194304)' && echo $((300000+42))\r");
        viewer.wait("300042");
        viewer.send("echo $((788888+1))\r");
        viewer.wait("788889");
        other.send("i");
        other.wait("INSERT");
        other.paste("independent");
        other.wait("independent");
    }

    #[test]
    fn lua_panes_keep_the_same_shell_after_hiding_and_retiring_its_view() {
        let agent = Agent::new();
        fs::OpenOptions::new()
            .append(true)
            .open(agent.dir().join("config.lua"))
            .unwrap()
            .write_all(
                br#"
        naive.on_client(function()
          local tree
          local ui = naive.ui
          naive.keymap.set("n", "<prefix>Q", function()
            if not tree then
              tree = require("naive.panes").new("test", {
                kind = "tabs", name = "tools", children = {
                  { kind = "window", key = "agent", resource = naive.sessions.list({ active = true })[1].conversation },
                },
              })
              ui.root(function(ctx)
                local count = #tree.root.children
                local label = tree.root.active == 2 and "Live shell" or count == 2 and "Hidden shell" or "View closed"
                return ui.column { ui.text(label, {height = 1}), tree:render(ctx) }
              end)
            end
            tree:open(naive.terminals.list()[1].resource, {group = "tools"})
          end)
          naive.keymap.set("n", "<prefix>Y", function() tree:previous() end)
          naive.keymap.set("n", "<prefix>X", function() tree:close() end)
        end)
        "#,
            )
            .unwrap();
        let mut viewer = agent.open();
        let mut grid = viewer.open_project();
        viewer.send("\x1b");
        wait_visible(&viewer, &mut grid, "NORMAL");
        viewer.send(" t");
        wait_visible(&viewer, &mut grid, "TERMINAL");
        viewer.send("token=429000; echo $((token + 1))\r");
        wait_visible(&viewer, &mut grid, "429001");
        viewer.send("\x1b[24~");
        wait_visible(&viewer, &mut grid, "NORMAL");
        viewer.send("\x01Q");
        wait_visible(&viewer, &mut grid, "Live shell");
        for (key, label, sum) in [("Y", "Hidden shell", 2), ("X", "View closed", 3)] {
            viewer.send(&format!("\x01{key}"));
            wait_visible(&viewer, &mut grid, label);
            viewer.send("\x01Q");
            wait_visible(&viewer, &mut grid, "Live shell");
            viewer.send(&format!("echo $((token + {sum}))\r"));
            wait_visible(&viewer, &mut grid, &(429000 + sum).to_string());
        }
    }

    #[test]
    fn hidden_shell_alerts_reach_lua_once_per_emission() {
        let agent = Agent::new();
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(agent.dir().join("config.lua"))
            .unwrap();
        config
            .write_all(
                br#"
        naive.on_client(function()
          alerts = {}
          naive.terminals.bell:on(function() table.insert(alerts, "bell") end)
          naive.terminals.notification:on(function(e)
            table.insert(alerts, e.terminal.visible and "visible" or "hidden")
          end)
        end)
        "#,
            )
            .unwrap();
        let mut client = agent.open();
        client.open_project();
        client.send("\x1b");
        client.wait("NORMAL");
        client.send(" t");
        client.wait("TERMINAL");
        client.send("echo $((123400+56)); sleep 1; printf '\\007\\033]9;hidden-note\\007'\r");
        client.wait("123456");
        client.send("\x1b[24~");
        client.wait("NORMAL");
        client.wait("hidden-note");
        client.send(" t");
        client.wait("TERMINAL");
        client.send("printf '\\007\\033]9;visible-note\\007'; echo $((543200+10))\r");
        client.wait("543210");
        client.send("\x1b[24~");
        client.wait("NORMAL");
        client.send(":lua naive.notify(table.concat(alerts, '-'))\r");
        client.wait("bell-hidden-bell-visible");
    }

    #[test]
    fn storage_failure_warns_current_and_late_clients() {
        let agent = Agent::new();
        let mut first = agent.open();
        let mut grid = screen();
        wait_visible(&first, &mut grid, "alpha");
        first.send("\r");
        wait_visible(&first, &mut grid, "Write a message");
        let fail_save = r#"
import sqlite3
with sqlite3.connect("data/naive.db") as db:
    db.execute("CREATE TRIGGER fail_save BEFORE UPDATE ON sessions BEGIN SELECT RAISE(FAIL,'disk full'); END")
"#;
        assert!(
            Command::new("python3")
                .current_dir(agent.dir())
                .args(["-c", fail_save])
                .status()
                .unwrap()
                .success()
        );
        first.paste("trigger write");
        first.send("\r");
        let warning = "SQLite error · changes won't be saved";
        wait_visible(&first, &mut grid, warning);
        wait_visible(&agent.open(), &mut screen(), warning);
    }

    #[test]
    fn thousand_final_items_converge_on_both_clients() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
        return {capabilities={},connect=function() return {
          submit=function(run)
            run:started("burst")
            for i=1,1000 do run:final("item"..i,"final-"..i) end
            run:finish("completed")
          end
        } end}
        "#,
        )
        .unwrap();
        let mut first = agent.open();
        first.open_project();
        let mut second = agent.open();
        second.wait("NORMAL");
        first.paste("go");
        first.send("\r");
        wait_visible(&first, &mut screen(), "final-1000");
        wait_visible(&second, &mut screen(), "final-1000");
        first.send("\x1b");
        first.wait("NORMAL");
        for client in [&mut first, &mut second] {
            client.send(":lua local a=naive.sessions.turns(1)[1].items; for i,v in ipairs(a) do assert(v.text=='final-'..i) end; naive.notify('ordered-'..#a)\r");
            client.wait("ordered-1000");
        }
    }

    #[test]
    fn four_thousand_deltas_reach_both_clients() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
        return {capabilities={},connect=function() return {
          submit=function(run)
            run:started("burst")
            for i=1,4096 do run:delta("a","x") end
            run:delta("a","burst-done")
            run:finish("completed")
          end
        } end}
        "#,
        )
        .unwrap();
        let mut first = agent.open();
        first.open_project();
        let mut second = agent.open();
        second.wait("NORMAL");
        first.paste("go");
        first.send("\r");
        first.wait("burst-done");
        second.wait("burst-done");
        second.send(":lua naive.notify('length-' .. #naive.sessions.turns(1)[1].items[1].text)\r");
        second.wait("length-4106");
        first.paste("ready again");
        first.wait("ready again");
    }

    #[test]
    fn attached_composers_show_the_daemons_nested_defaults_and_session_choices() {
        let agent = Agent::new();
        agent.configure(r#"naive.backends.setup("*", { reasoning = "high" })"#);
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
            return {
              capabilities = {},
              connect = function()
                return {
                  options = function(publish)
                    publish {
                      { id = "model", name = "Model", default = "demo", choices = {
                        { id = "small", options = {
                          { id = "reasoning", name = "Reasoning", default = "low",
                            choices = { { id = "medium" }, { id = "low" } } },
                        } },
                        { id = "demo", options = {
                          { id = "reasoning", name = "Reasoning", default = "medium",
                            choices = { { id = "medium" }, { id = "high" } } },
                        } },
                      } },
                    }
                  end,
                  submit = function(run, text, cwd, native_id, chosen)
                    run:started("thread")
                    run:final("result", "received-" .. chosen.reasoning)
                    run:finish("completed")
                  end,
                }
              end,
            }
            "#,
        )
        .unwrap();
        let mut first = agent.open();
        let mut grid = first.open_project();
        wait_visible(&first, &mut grid, "demo · high");
        first.paste("check");
        first.send("\r");
        wait_visible(&first, &mut grid, "received-high");

        let mut second = agent.open();
        let mut other = screen();
        wait_visible(&second, &mut other, "demo · high");
        second.send("gam");
        wait_visible(&second, &mut other, "● demo");
        second.send("small\r");
        wait_visible(&second, &mut other, "small · low");
        second.send("gam");
        wait_visible(&second, &mut other, "● small");
        second.send("demo\r");
        wait_visible(&second, &mut other, "demo · high");
        second.send("gar");
        wait_visible(&second, &mut other, "● high");
        second.send("medium\r");
        wait_visible(&second, &mut other, "demo · medium");
        wait_visible(&first, &mut grid, "demo · medium");
        first.paste("check again");
        first.send("\r");
        wait_visible(&first, &mut grid, "received-medium");
    }

    #[test]
    fn daemon_hook_completion_allows_the_next_submission() {
        let agent = Agent::new();
        agent.configure(
            r#"
          naive.on_daemon(function()
            naive.sessions.before_submit:add(function(event)
              if event.text == "cancel" then event.cancelled = true end
              if event.text == "fail" then error("hook failed") end
            end)
          end)
          naive.on_client(function()
            naive.sessions.events.finished:on(function(event) naive.notify("client-" .. event.outcome) end)
          end)
        "#,
        );
        let mut client = agent.open();
        let mut grid = screen();
        wait_visible(&client, &mut grid, "alpha");
        client.send("\r");
        wait_visible(&client, &mut grid, "Write a message");
        for (text, outcome) in [("cancel", "interrupted"), ("fail", "failed")] {
            client.paste(text);
            wait_visible(&client, &mut grid, text);
            client.send("\r");
            wait_visible(&client, &mut grid, &format!("client-{outcome}"));
            client.send("\x1b");
            wait_visible(&client, &mut grid, "NORMAL");
            client.send(":lua naive.sessions.set_draft(1, '')\r");
            client.send("i");
            wait_visible(&client, &mut grid, "INSERT");
        }
        client.paste("retry");
        client.send("\r");
        client.wait("begin-");
    }

    #[test]
    fn daemon_shell_startup_has_no_agent_tab() {
        let agent = Agent::new();
        agent.configure(r#"
          naive.g.default_tab = "shell"
          naive.on_client(function()
            naive.windows.opened:on(function(event)
              naive.defer(0, function()
                naive.notify(event.startup and naive.tabs.shell_only(event.session) and naive.tabs.count() == 1 and "shell-only" or "extra-tab")
              end)
            end)
          end)
        "#);
        let mut client = agent.open();
        client.wait("alpha");
        client.send("\r");
        client.wait("shell-only");
    }

    #[test]
    fn search_saved_turns_standalone_and_via_daemon() {
        for standalone in [true, false] {
            let agent = Agent::new();
            fs::write(
                agent.dir().join("lua/shell.lua"),
                r#"
              return { connect = function()
                return { submit = function(run, text)
                  run:started("thread")
                  local later = ("Progress line\n"):rep(48) .. "Later reply"
                  run:final("answer", text == "Review storage" and "Archived migration plan" or later)
                  run:finish("completed")
                end }
              end }
            "#,
            )
            .unwrap();
            let mut client = if standalone {
                Terminal::with_args(
                    agent.dir(),
                    100,
                    &["--config", "config.lua", "--standalone"],
                )
            } else {
                agent.open()
            };
            let mut grid = client.open_project();
            client.paste("Review storage");
            client.send("\r");
            wait_visible(&client, &mut grid, "Archived migration plan");
            client.send("\x1b");
            wait_visible(&client, &mut grid, "NORMAL");
            if standalone {
                client.send(":lua naive.sessions.follow_up(1, 'another turn')\r");
                wait_visible(&client, &mut grid, "Later reply");
                wait_hidden(&client, &mut grid, "Archived migration plan");
            }
            client.send(" t");
            wait_visible(&client, &mut grid, "TERMINAL");
            client.send("\x1b[24~");
            wait_visible(&client, &mut grid, "NORMAL");
            client.send(":search\r");
            wait_visible(&client, &mut grid, "Type to search local history");
            client.paste("missing");
            wait_visible(&client, &mut grid, "No matching turns");
            client.send("\x15");
            client.paste("migr");
            wait_visible(&client, &mut grid, "1/1");
            if !standalone {
                let mut observer = agent.open();
                let mut second = screen();
                wait_visible(&observer, &mut second, "Archived migration plan");
                observer.send(":lua naive.sessions.follow_up(1, 'another turn')\r");
                wait_visible(&observer, &mut second, "Later reply");
            }
            client.send("\r");
            wait_screen(
                &client,
                &mut grid,
                "first answer in the conversation",
                |text| {
                    !text.contains("Saved turns")
                        && text.contains("Archived migration plan")
                        && text.contains("another turn")
                        && !text.contains("Later reply")
                },
            );
        }
    }

    #[test]
    fn parent_returns_to_the_turn_a_side_question_came_from() {
        for standalone in [true, false] {
            let agent = Agent::new();
            fs::write(
                agent.dir().join("lua/shell.lua"),
                r#"
              return { connect = function()
                return { submit = function(run, text)
                  run:started(text:find("^Why") and "side" or "thread")
                  local later = ("Progress line\n"):rep(48) .. "Later reply"
                  run:final("answer", text == "Review storage" and "Archived migration plan" or later)
                  run:finish("completed")
                end }
              end }
            "#,
            )
            .unwrap();
            let mut client = if standalone {
                Terminal::with_args(
                    agent.dir(),
                    100,
                    &["--config", "config.lua", "--standalone"],
                )
            } else {
                agent.open()
            };
            let mut grid = client.open_project();
            client.paste("Review storage");
            client.send("\r");
            wait_visible(&client, &mut grid, "Archived migration plan");
            client.paste("/side Why");
            client.send("\r");
            wait_visible(&client, &mut grid, "Later reply");
            client.send("\x1b");
            wait_visible(&client, &mut grid, "NORMAL");
            client.send(":lua naive.sessions.follow_up(1, 'another turn')\r");
            let saved = r#"
import sqlite3, sys, time
query = """SELECT group_concat(r.kind), min(f.prompt), min(t.session_id != f.session_id),
  (SELECT count(*) FROM sessions WHERE links LIKE '%naive:source%'),
  (SELECT count(*) FROM turns WHERE prompt='another turn' AND status='completed')
  FROM turn_relations r JOIN turns f ON f.id=r.from_turn_id JOIN turns t ON t.id=r.to_turn_id"""
for _ in range(100):
    row = sqlite3.connect("data/naive.db").execute(query).fetchone()
    if row == ("branched", "Review storage", 1, 0, 1): sys.exit()
    time.sleep(0.05)
sys.exit(str(row))
"#;
            assert!(
                Command::new("python3")
                    .current_dir(agent.dir())
                    .args(["-c", saved])
                    .status()
                    .unwrap()
                    .success()
            );
            client.send(":parent\r");
            wait_screen(
                &client,
                &mut grid,
                "the turn that asked the side question",
                |text| {
                    text.contains("Archived migration plan")
                        && text.contains("another turn")
                        && !text.contains("Later reply")
                        && !text.contains("Quoted context")
                },
            );
        }
    }

    #[test]
    fn submit_only_daemon_restores_the_archive_after_stop_and_force_stop() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
          return { connect = function()
            return { submit = function(run, text, _, native_id)
              assert(native_id == "thread" or text == "first")
              run:started("thread")
              run:final("reply", "accepted-" .. text)
              if text ~= "unfinished" then run:finish("completed") end
            end }
          end }
        "#,
        )
        .unwrap();
        let mut client = agent.open();
        let mut grid = client.open_project();
        client.paste("first");
        client.send("\r");
        wait_visible(&client, &mut grid, "accepted-first");
        assert_eq!(agent.stop(true).trim(), "Naive stopped");
        client.child.wait().unwrap();

        let mut client = agent.open();
        let mut grid = screen();
        wait_visible(&client, &mut grid, "accepted-first");
        client.send(":lua naive.sessions.focus(1, { follow = true })\r");
        wait_visible(&client, &mut grid, "shell does not support history");
        wait_visible(&client, &mut grid, "accepted-first");
        client.send("i");
        wait_visible(&client, &mut grid, "INSERT");
        client.paste("second");
        client.send("\r");
        wait_visible(&client, &mut grid, "accepted-second");
        client.paste("unfinished");
        client.send("\r");
        wait_visible(&client, &mut grid, "accepted-unfinished");
        assert_eq!(agent.stop(true).trim(), "Naive stopped");
        client.child.wait().unwrap();

        let mut client = agent.open();
        let mut grid = screen();
        wait_visible(&client, &mut grid, "Interrupted");
        wait_visible(&client, &mut grid, "accepted-second");
        client.send(":sync\r");
        wait_visible(&client, &mut grid, "shell does not support history");
    }

    #[test]
    fn sync_refreshes_attached_transcripts_once() {
        let agent = Agent::new();
        fs::write(agent.dir().join("lua/shell.lua"),r#"
          return { capabilities = { history = true }, connect = function()
            return {
              submit = function(run)
                run:started("thread")
                run:final("first", "local reply")
                run:finish("completed")
              end,
              history = function(_, done)
                done({
                  { prompt = "local question", status = "completed", items = {} },
                  { prompt = "outside", status = "completed",
                    items = {{ id = "two", kind = "message", status = "completed", text = "external reply" }} },
                })
              end,
            }
          end }
        "#).unwrap();
        let mut client = agent.open();
        let mut grid = client.open_project();
        client.paste("local question");
        client.send("\r");
        wait_visible(&client, &mut grid, "local reply");
        let observer = agent.open();
        let mut other = screen();
        wait_visible(&observer, &mut other, "local reply");
        client.send("\x1b");
        wait_visible(&client, &mut grid, "NORMAL");
        client.send(":sync\r");
        wait_visible(&client, &mut grid, "Synced 1 turn");
        wait_visible(&client, &mut grid, "external reply");
        wait_visible(&observer, &mut other, "external reply");
        client.send(":sync\r");
        wait_visible(&client, &mut grid, "Already up to date");
    }

    #[test]
    fn daemon_follows_a_native_child_and_streams_its_turn() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
          return { capabilities = { history = true }, connect = function()
            return { submit = function() end, history = function(id, done, _, _, _, follow)
              if not follow then return done(nil, "missing follow") end
              done({}, nil, nil, function(run)
                run:final("answer", "live-child-" .. id)
              end, "child prompt")
            end }
          end }
        "#,
        )
        .unwrap();
        let mut client = agent.open();
        client.open_project();
        client.send("\x1b");
        client.wait("NORMAL");
        client
            .send(":lua naive.sessions.create({parent=1, backend='shell', native_id='native'})\r");
        wait_visible(&client, &mut screen(), "live-child-native");
    }

    #[test]
    fn simultaneous_submits_keep_the_losing_draft_and_the_winning_turn() {
        race("");
    }

    #[test]
    fn simultaneous_submits_keep_edits_made_before_rejection() {
        race("x");
    }

    fn race(extra: &str) {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
        return {capabilities={},connect=function() return {
          submit=function(run,text)
            run:started("race")
            run:delta("answer","tick-1 for " .. text)
            naive.spawn({"/bin/sh","-c","sleep 0.4; echo tick-2"},{
              on_line=function(line)
                run:delta("answer"," " .. line)
                run:finish("completed")
              end, on_exit=function() end,
            })
          end
        } end}
        "#,
        )
        .unwrap();
        let mut a = agent.open();
        a.open_project();
        let mut b = agent.open();
        b.wait("NORMAL");
        b.send("i");
        b.wait("INSERT");
        a.paste("from-A");
        b.paste("from-B");
        a.wait("from-A");
        b.wait("from-B");
        let name = agent.dir().file_name().unwrap().to_str().unwrap();
        let pattern = format!("{}.*config.lua server", name.trim_start_matches('.'));
        let signal = |sig: &str| {
            assert!(
                Command::new("pkill")
                    .args([sig, "-f", &pattern])
                    .status()
                    .unwrap()
                    .success()
            )
        };
        signal("-STOP");
        a.send("\r");
        b.send("\r");
        if !extra.is_empty() {
            a.paste(extra);
            b.paste(extra);
        }
        std::thread::sleep(Duration::from_millis(200));
        signal("-CONT");
        let mut drafts = 0;
        for (client, own) in [(&mut a, "from-A"), (&mut b, "from-B")] {
            let seen = client.wait("tick-2");
            assert!(seen.contains("tick-1"));
            client.send("\x1b");
            client.wait("NORMAL");
            client.send(":lua local t=naive.sessions.turns(1); naive.notify(((#t..'/'..t[1].prompt..'/'..t[1].items[1].text..'/'..naive.sessions.draft(1)..'/'..'ok'):gsub('%s','_')))\r");
            let seen = client.wait("/ok");
            let other = if own == "from-A" { "from-B" } else { "from-A" };
            let suffix = if extra.is_empty() { "" } else { "__x" };
            if seen.contains(&format!(
                "1/{other}/tick-1_for_{other}_tick-2/{own}{suffix}/ok"
            )) {
                drafts += 1;
            } else {
                assert!(
                    seen.contains(&format!("1/{own}/tick-1_for_{own}_tick-2/{extra}/ok")),
                    "{seen}"
                );
            }
        }
        assert_eq!(drafts, 1);
    }

    #[test]
    fn backend_connect_failure_reaches_the_client() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"return {capabilities={},connect=function() error("connection-refused-236",0) end}"#,
        )
        .unwrap();
        let mut client = agent.open();
        client.wait("alpha");
        client.send("\r");
        client.wait("connection-refused-236");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn lua_sees_a_silent_foreground_job() {
        let agent = Agent::new();
        let mut client = agent.open();
        client.open_project();
        let mut observer = agent.open();
        observer.wait("NORMAL");
        client.send("\x1b");
        client.wait("NORMAL");
        client.send(" t");
        client.wait("TERMINAL");
        client.send("echo job-$((6+3)); sleep 12\r");
        client.wait("job-9");
        std::thread::sleep(Duration::from_millis(750));
        observer.send(":lua naive.notify('running-'..naive.terminals.list()[1].process)\r");
        observer.wait("running-sleep");
        client.send("\x03");
    }

    #[test]
    fn scrolling_a_shared_transcript_keeps_the_other_view_at_the_bottom() {
        let agent = Agent::new();
        fs::write(
            agent.dir().join("lua/shell.lua"),
            r#"
        return {capabilities={},connect=function() return {
          submit=function(run)
            run:started("scroll")
            run:final("lines","top-of-report\n" .. string.rep("middle\n",60) .. "bottom-of-report")
            run:finish("completed")
          end
        } end}
        "#,
        )
        .unwrap();
        let mut first = agent.open();
        first.open_project();
        let mut second = agent.open();
        second.wait("NORMAL");
        first.paste("report");
        first.send("\r");
        wait_visible(&first, &mut screen(), "bottom-of-report");
        wait_visible(&second, &mut screen(), "bottom-of-report");
        second.send("gg");
        wait_visible(&second, &mut screen(), "top-of-report");
        first.paste("keep following");
        let seen = first.wait("keep following");
        assert!(!seen.contains("top-of-report"));
        second.send("G");
        wait_visible(&second, &mut screen(), "bottom-of-report");
    }

    #[test]
    fn shared_session_keeps_the_stage_set_by_import() {
        let agent = Agent::new();
        let mut creator = agent.open();
        creator.open_project();
        creator.send("\x1b");
        creator.wait("NORMAL");
        let mut observer = agent.open();
        observer.wait("NORMAL");
        creator.send(concat!(
            ":lua require('naive.import').attach({cwd=naive.sessions.list({id=1})[1].cwd,",
            "backend='shell',id='imported',stage='settled'}, {background=true}, function() end)\r"
        ));
        observer.wait("Settled");
        for client in [&mut creator, &mut observer] {
            client.send(
                ":lua naive.notify('stage-'..tostring(naive.sessions.list({id=2})[1].stage))\r",
            );
            client.wait("stage-settled");
        }
    }

    #[test]
    fn shared_session_promotion_reaches_another_client() {
        let agent = Agent::new();
        let mut creator = agent.open();
        creator.open_project();
        creator.send("\x1b");
        creator.wait("NORMAL");
        let mut observer = agent.open();
        observer.wait("NORMAL");
        creator.send(":lua naive.sessions.create({parent=1, title='Nested'})\r");
        creator.wait("INSERT");
        creator.send("\x1b");
        creator.wait("NORMAL");
        observer.wait("Nested");
        observer.send(
            ":lua naive.notify('parent-'..tostring(naive.sessions.list({id=2})[1].parent))\r",
        );
        observer.wait("parent-1");
        creator.send(":promote\r");
        wait_visible(&creator, &mut screen(), "Session is now independent");
        creator.send(":lua naive.sessions.set_title(1, 'Original session')\r");
        observer.wait("Original session");
        for client in [&mut creator, &mut observer] {
            client.send(
                ":lua naive.notify('parent-'..tostring(naive.sessions.list({id=2})[1].parent))\r",
            );
            client.wait("parent-nil");
        }
    }

    #[test]
    fn focus_mode_and_split_layout_stay_local() {
        let agent = Agent::new();
        let mut first = agent.open();
        first.open_project();
        first.paste("unsent");
        first.wait("unsent");
        let mut second = agent.open();
        second.wait("NORMAL");
        second.send(":lua naive.sessions.create({ parent = 1, title = 'Other view' })\r");
        second.wait("INSERT");
        second.send("\x1b");
        second.wait("NORMAL");
        second.send(":lua naive.windows.split('right')\r");
        second.send(":lua naive.notify(naive.sessions.list({active=true})[1].id .. '-' .. #naive.windows.list() .. '-views')\r");
        second.wait("2-3-views");
        first.paste(" addition");
        first.wait("addition");
        first.send("\x1b");
        first.wait("NORMAL");
        first.send(":lua naive.notify(naive.sessions.list({active=true})[1].id .. '-' .. #naive.windows.list() .. '-' .. naive.sessions.draft(1))\r");
        first.wait("1-1-unsent addition");
    }

    #[test]
    fn two_clients_share_turns_and_approvals_without_sharing_drafts() {
        let agent = Agent::new();
        let mut first = agent.open();
        first.open_project();
        first.paste("hello agent");
        first.wait("hello agent");
        let mut second = agent.open();
        let seen = second.wait("NORMAL");
        assert!(!seen.contains("hello agent"));
        second.send("i");
        second.wait("INSERT");
        second.paste("private note");
        second.wait("private note");
        first.send("\r");
        let pid = wait_pid(&first.output, "begin-");
        second.wait(&format!("begin-{pid}"));
        first.paste("revision");
        first.send("\r");
        second.wait("accepted-revision");
        second.send("\x1b");
        second.wait("NORMAL");
        second.send("gay");
        wait_visible(&first, &mut screen(), &format!("end-{pid}"));
        wait_visible(&second, &mut screen(), &format!("end-{pid}"));
        second.send("i");
        second.wait("INSERT");
        second.paste(" suffix");
        second.wait("suffix");
        second.send("\x1b");
        second.wait("NORMAL");
        second.send("u");
        second.send(":lua naive.notify(naive.sessions.draft(1) == 'private note' and ('undo' .. '-ok') or 'undo-failed')\r");
        second.wait("undo-ok");
    }

    #[test]
    fn changed_backend_flags_replace_the_host_after_its_last_turn() {
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        let host = Agent::parent(&pid);
        let config = agent.dir().join("config.lua");
        let original = fs::read_to_string(&config).unwrap();
        fs::write(
            &config,
            format!("{original}\nnaive.backends.setup('shell', {{ flag = true }})\n"),
        )
        .unwrap();
        terminal.send("\x1b");
        std::thread::sleep(Duration::from_millis(200));
        terminal.send(":restart\r");
        let mut grid = terminal.reopened_approval();
        assert!(Agent::alive(&pid));
        terminal.send("gay");
        wait_visible(&terminal, &mut grid, &format!("end-{pid}"));
        Agent::ends(&host);
        let next = Agent::follow_up(&mut terminal, grid);
        assert_ne!(Agent::parent(&next), host);
    }

    #[test]
    fn a_crashed_workspace_leaves_its_agents_to_the_next_one() {
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        agent.crash();
        terminal.child.wait().unwrap();
        assert!(agent.stop(false).contains("--force"));
        assert!(Agent::alive(&pid));

        let mut standalone = Terminal::with_args(
            agent.dir(),
            100,
            &["--config", "config.lua", "--standalone"],
        );
        wait_visible(&standalone, &mut screen(), "read only");
        standalone.send(":quit\r");
        standalone.child.wait().unwrap();

        let mut terminal = agent.open();
        let mut grid = screen();
        wait_visible(&terminal, &mut grid, "first-reply");
        terminal.send("gay");
        wait_visible(&terminal, &mut grid, &format!("end-{pid}"));

        Agent::follow_up(&mut terminal, grid);
    }

    #[test]
    fn an_agent_whose_session_was_never_saved_does_not_linger() {
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        std::thread::sleep(Duration::from_millis(500));
        agent.kill();
        terminal.child.wait().unwrap();
        for name in ["naive.db", "naive.db-wal", "naive.db-shm"] {
            let _ = fs::remove_file(agent.dir().join("data").join(name));
        }
        agent.open().wait("alpha");
        Agent::ends(&pid);
    }

    #[test]
    fn a_suspended_agent_host_does_not_block_reopening_or_forced_stop() {
        use rustix::process::{Pid, Signal, kill_process};
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        let parent = Agent::parent(&pid);
        let host = Pid::from_raw(parent.trim().parse().unwrap()).unwrap();
        assert!(host.as_raw_pid() > 1);
        let cmd = Command::new("ps")
            .args(["-o", "command=", "-p", parent.trim()])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&cmd.stdout).contains("naive agents "));
        agent.crash();
        terminal.child.wait().unwrap();
        kill_process(host, Signal::STOP).unwrap();
        struct Resume(Pid);
        impl Drop for Resume {
            fn drop(&mut self) {
                let _ = kill_process(self.0, Signal::CONT);
            }
        }
        let resume = Resume(host);
        let mut reopened = agent.open();
        wait_visible(&reopened, &mut screen(), "read only");
        assert!(agent.stop(false).contains("--force"));
        assert!(Agent::alive(&pid));
        assert_eq!(agent.stop(true).trim(), "Naive stopped");
        reopened.child.wait().unwrap();
        Agent::ends(&pid);
        drop(resume);
    }

    #[test]
    fn stopping_by_force_also_ends_agents_without_a_workspace() {
        let agent = Agent::new();
        let mut terminal = agent.open();
        let pid = agent.begin(&mut terminal);
        assert!(agent.stop(false).contains("1 agent"));
        assert_eq!(agent.stop(true).trim(), "Naive stopped");
        Agent::ends(&pid);
        terminal.child.wait().unwrap();

        let mut terminal = agent.open();
        wait_screen(
            &terminal,
            &mut screen(),
            "restored first-reply and recovered-tail",
            |visible| visible.contains("first-reply") && visible.contains("recovered-tail"),
        );
        terminal.send("i");
        terminal.wait("INSERT");
        terminal.paste("again");
        terminal.send("\r");
        let seen = terminal.wait("begin-");
        let digits = seen.rsplit_once("begin-").unwrap().1;
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let pid = digits[..end].to_owned();
        agent.crash();
        assert_eq!(agent.stop(true).trim(), "Naive stopped");
        Agent::ends(&pid);
        assert!(agent.stop(false).contains("not running"));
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
        let mut first_grid = screen_with(100);
        wait_visible(&first, &mut first_grid, "alpha");
        let mut second = Terminal::open(dir, 80);
        let mut second_grid = screen_with(80);
        wait_visible(&second, &mut second_grid, "beta");
        first.paste("private-filter");
        wait_visible(&first, &mut first_grid, "private-filter");
        second.paste("another-filter");
        wait_visible(&second, &mut second_grid, "another-filter");
        assert!(!visible_text(&second_grid).contains("private-filter"));

        for _ in 0..2 {
            first.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        first.send(" t");
        wait_visible(&first, &mut first_grid, "TERMINAL");
        first.send("VALUE=kept\r");
        wait_visible(&first, &mut first_grid, "VALUE=kept");
        for _ in 0..2 {
            second.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        second.send(" t");
        wait_visible(&second, &mut second_grid, "VALUE=kept");
        fs::write(
            dir.join("queries.py"),
            r#"import os, re, select, termios, tty
old = termios.tcgetattr(0)
try:
    tty.setraw(0)
    os.write(1, b'\x1b[c\x1b[6n\x1b]10;?\x07\x1b]11;?\x07\x1b[?996n')
    data = b''
    while select.select([0], [], [], 0.5)[0]:
        data += os.read(0, 4096)
finally:
    termios.tcsetattr(0, termios.TCSANOW, old)
assert all(data.count(prefix) == 1 for prefix in (b'\x1b]10;rgb:', b'\x1b]11;rgb:', b'\x1b[?997;')), data
print("query-counts", data.count(b'\x1b[?62;22c'), len(re.findall(rb'\x1b\[\d+;\d+R', data)), sep='-')
"#,
        )
        .unwrap();
        second.send("python3 queries.py\r");
        wait_visible(&first, &mut first_grid, "query-counts-1-1");
        wait_visible(&second, &mut second_grid, "query-counts-1-1");
        first.child.kill().unwrap();
        first.child.wait().unwrap();
        second.send("echo is-$VALUE\r");
        wait_visible(&second, &mut second_grid, "is-kept");

        second.send("\x1b[24~");
        wait_visible(&second, &mut second_grid, "NORMAL");
        second.send(":restart\r");
        wait_visible(&second, &mut second_grid, "Cannot");
        second.send("\x01d");
        second.wait("1 terminal still running");
        assert!(second.child.wait().unwrap().success());
        assert!(workspace.stop(false).contains("--force"));
        let mut third = Terminal::open(dir, 90);
        let mut third_grid = screen_with(90);
        wait_visible(&third, &mut third_grid, "alpha");
        for _ in 0..2 {
            third.send("\x1b");
            std::thread::sleep(Duration::from_millis(200));
        }
        third.send(" t");
        wait_visible(&third, &mut third_grid, "is-kept");
        assert_eq!(workspace.stop(true).trim(), "Naive stopped");
        third.wait("Naive stopped");
        assert!(third.child.wait().unwrap().success());

        let mut last = Terminal::open(dir, 90);
        let mut last_grid = screen_with(90);
        wait_visible(&last, &mut last_grid, "INSERT");
        last.send("\x03");
        wait_visible(&last, &mut last_grid, "NORMAL");
        last.send("\x01d");
        assert!(last.child.wait().unwrap().success());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(workspace.stop(false).trim(), "Naive stopped");
        assert!(workspace.stop(false).contains("not running"));
    }

    #[test]
    fn idle_daemon_stays_running_across_detach_until_stopped() {
        let agent = Agent::new();
        agent.configure(
            r#"
            naive.g.github = false
            naive.g.schedules = false
            naive.on_daemon(function()
              local count = 0
              naive.bridge.handle("lifecycle.ping", function()
                count = count + 1
                return count
              end)
            end)
            naive.on_client(function()
              naive.commands.add("ping", function()
                naive.notify("daemon-ping-" .. naive.bridge.call("lifecycle.ping"))
              end, "Ping daemon")
            end)
        "#,
        );

        let mut first = agent.open();
        let mut first_grid = first.open_project();
        first.send("\x03");
        wait_visible(&first, &mut first_grid, "NORMAL");
        first.send(":ping\r");
        wait_visible(&first, &mut first_grid, "daemon-ping-1");
        first.send(":quit\r");
        assert!(first.child.wait().unwrap().success());

        std::thread::sleep(Duration::from_millis(200));

        let mut second = agent.open();
        let mut second_grid = screen();
        wait_visible(&second, &mut second_grid, "NORMAL");
        second.send(":ping\r");
        wait_visible(&second, &mut second_grid, "daemon-ping-2");
        second.send("\x01d");
        assert!(second.child.wait().unwrap().success());

        assert_eq!(agent.stop(false).trim(), "Naive stopped");
        assert!(agent.stop(false).contains("not running"));

        let mut third = agent.open();
        let mut third_grid = screen();
        wait_visible(&third, &mut third_grid, "NORMAL");
        third.send(":ping\r");
        wait_visible(&third, &mut third_grid, "daemon-ping-1");
        third.send(":quit\r");
        assert!(third.child.wait().unwrap().success());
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
