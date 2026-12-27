//! Run the processes that plugins request. The UI never waits for them.
use std::{
    collections::HashMap,
    future::pending,
    io,
    path::{Path, PathBuf},
    pin::pin,
    process::{ExitStatus, Stdio},
};

use naive_client::{
    ProcessEvent, ProcessInput, ProcessRequest, ProcessResult, ProcessSpec, Stream,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    time::{Duration, sleep, timeout},
};

use crate::projects;

/// The most output to keep in memory for one stream.
const LIMIT: usize = 16 << 20;
/// The UI cannot wait for a slow child to drain its pipe.
const INPUT_QUEUE: usize = 64;
/// How long a process has to exit after a polite request.
const GRACE: Duration = Duration::from_secs(2);

type Events = mpsc::Sender<(u64, ProcessEvent)>;

struct Handle {
    service: bool,
    /// Dropping the sender stops the process. Send a reason on failure.
    stop: Option<oneshot::Sender<String>>,
    input: Option<mpsc::Sender<Vec<u8>>>,
}

pub struct Job {
    command: Command,
    stderr: Option<(u64, Stream, Events)>,
    done: oneshot::Sender<io::Result<ExitStatus>>,
}

#[cfg(unix)]
struct Terminal {
    owner: nix::unistd::Pid,
    modes: nix::sys::termios::Termios,
    changes: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Terminal {
    fn save() -> io::Result<Self> {
        Ok(Self {
            owner: nix::unistd::tcgetpgrp(io::stdin())?,
            modes: nix::sys::termios::tcgetattr(io::stdin())?,
            changes: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::child())?,
        })
    }

    fn give_to(&self, group: &Group) -> io::Result<()> {
        let pid = nix::unistd::Pid::from_raw(group.pid()?.as_raw_pid());
        nix::unistd::tcsetpgrp(io::stdin(), pid)?;
        group.signal(rustix::process::Signal::CONT);
        Ok(())
    }

    fn reclaim(&self) -> io::Result<()> {
        use nix::sys::{
            signal::{SigSet, SigmaskHow, Signal},
            termios::{SetArg, tcsetattr},
        };
        let mut mask = SigSet::empty();
        mask.add(Signal::SIGTTOU);
        let old = mask.thread_swap_mask(SigmaskHow::SIG_BLOCK)?;
        let result = nix::unistd::tcsetpgrp(io::stdin(), self.owner)
            .and_then(|()| tcsetattr(io::stdin(), SetArg::TCSANOW, &self.modes));
        old.thread_set_mask()?;
        Ok(result?)
    }

    async fn wait(&mut self, child: &mut Child, group: &Group) -> io::Result<ExitStatus> {
        loop {
            tokio::select! {
                status = child.wait() => return status,
                Some(()) = self.changes.recv() => self.resume_stopped(group)?,
            }
        }
    }

    fn resume_stopped(&self, group: &Group) -> io::Result<()> {
        use nix::sys::{
            signal::{Signal, raise},
            termios::{SetArg, tcgetattr, tcsetattr},
        };
        use rustix::process::{WaitId, WaitIdOptions, waitid};
        let opts = WaitIdOptions::STOPPED | WaitIdOptions::NOHANG;
        let status = match waitid(WaitId::Pid(group.pid()?), opts) {
            Ok(Some(status)) if status.stopped() => status,
            Ok(_) | Err(rustix::io::Errno::CHILD) => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        if status.stopping_signal() == Some(Signal::SIGTSTP as i32) {
            let modes = tcgetattr(io::stdin())?;
            self.reclaim()?;
            raise(Signal::SIGTSTP)?;
            tcsetattr(io::stdin(), SetArg::TCSANOW, &modes)?;
            self.give_to(group)?;
        } else {
            group.signal(rustix::process::Signal::CONT);
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.reclaim();
    }
}

impl Job {
    pub async fn run(self, cancel: oneshot::Receiver<()>) {
        let mut done = self.done;
        if done.is_closed() {
            return;
        }
        let result = Self::execute(self.command, self.stderr, &mut done, cancel).await;
        if result.as_ref().is_ok_and(|status| status.code().is_none()) {
            naive_tui::Console::restore();
        }
        let _ = done.send(result);
    }

    async fn execute(
        mut command: Command,
        report: Option<(u64, Stream, Events)>,
        done: &mut oneshot::Sender<io::Result<ExitStatus>>,
        cancel: oneshot::Receiver<()>,
    ) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        let mut terminal = Terminal::save()?;
        if report.is_some() {
            command.stderr(Stdio::piped());
        }
        let (mut group, mut child) = spawn_group(command).await?;
        #[cfg(unix)]
        terminal.give_to(&group)?;
        let pipe = child.stderr.take();
        let stderr = async move {
            if let Some(pipe) = pipe {
                read(pipe, report, false).await?;
            }
            io::Result::Ok(())
        };
        let wait = async {
            #[cfg(unix)]
            let exit = terminal.wait(&mut child, &group);
            #[cfg(not(unix))]
            let exit = child.wait();
            tokio::select! {
                biased;
                _ = cancel => {}
                _ = done.closed() => {}
                status = exit => {
                    let status = status?;
                    if status.code().is_some() {
                        group.0 = None;
                    }
                    return Ok(status);
                }
            }
            group.terminate();
            match timeout(GRACE, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    group.kill();
                    #[cfg(not(unix))]
                    child.start_kill()?;
                    timeout(GRACE, child.wait()).await?
                }
            }
        };
        tokio::pin!(wait, stderr);
        tokio::select! {
            status = &mut wait => {
                let status = status?;
                timeout(GRACE, stderr).await??;
                Ok(status)
            }
            logged = &mut stderr => {
                logged?;
                wait.await
            }
        }
    }
}

pub struct Processes {
    console: Option<mpsc::Sender<Job>>,
    live: HashMap<u64, Handle>,
    events: Events,
    received: mpsc::Receiver<(u64, ProcessEvent)>,
}

impl Processes {
    pub fn new() -> Self {
        let (events, received) = mpsc::channel(64);
        Self {
            live: HashMap::new(),
            console: None,
            events,
            received,
        }
    }

    pub fn len(&self) -> usize {
        self.live.values().filter(|h| !h.service).count()
    }
    pub fn active(&self) -> bool {
        !self.live.is_empty()
    }
    pub fn interactive() -> (Self, mpsc::Receiver<Job>) {
        let (tx, rx) = mpsc::channel(1);
        (
            Self {
                console: Some(tx),
                ..Self::new()
            },
            rx,
        )
    }

    pub fn apply(&mut self, request: ProcessRequest, base: &Path) {
        match request {
            ProcessRequest::Start(id, spec) => {
                let (stop, stopped) = oneshot::channel();
                let (input, writes) = if spec.stdin == Some(ProcessInput::Pipe) {
                    let (tx, rx) = mpsc::channel(INPUT_QUEUE);
                    (Some(tx), Some(rx))
                } else {
                    (None, None)
                };
                self.live.insert(
                    id,
                    Handle {
                        service: spec.service,
                        stop: Some(stop),
                        input,
                    },
                );
                let (events, base) = (self.events.clone(), base.to_owned());
                let console = self.console.clone();
                tokio::spawn(async move {
                    let result = if spec.foreground {
                        let stderr = spec
                            .stream_stderr
                            .then(|| (id, Stream::Stderr, events.clone()));
                        foreground(spec, base, console, stopped, stderr).await
                    } else {
                        execute(id, spec, base, &events, stopped, writes).await
                    };
                    let result = result.unwrap_or_else(|error| ProcessResult {
                        error: Some(error.to_string()),
                        ..Default::default()
                    });
                    let _ = events.send((id, ProcessEvent::Exited(result))).await;
                });
            }
            ProcessRequest::Write(id, data) => {
                if let Some(handle) = self.live.get_mut(&id)
                    && let Some(input) = &handle.input
                    && let Err(mpsc::error::TrySendError::Full(_)) = input.try_send(data)
                    && let Some(stop) = handle.stop.take()
                {
                    handle.input = None;
                    let _ = stop.send("Process input queue full".into());
                }
            }
            ProcessRequest::CloseStdin(id) => {
                if let Some(handle) = self.live.get_mut(&id) {
                    handle.input = None;
                }
            }
            ProcessRequest::Kill(id) => {
                if let Some(handle) = self.live.get_mut(&id) {
                    handle.stop = None;
                }
            }
        }
    }

    pub async fn next(&mut self) -> (u64, ProcessEvent) {
        let (id, event) = self.received.recv().await.unwrap();
        if matches!(event, ProcessEvent::Exited(_)) {
            self.live.remove(&id);
        }
        (id, event)
    }
}

async fn spawn_group(mut command: Command) -> io::Result<(Group, Child)> {
    #[cfg(unix)]
    command.process_group(0);
    tokio::task::spawn_blocking(move || command.spawn().map(|child| (Group(child.id()), child)))
        .await?
}

/// The process and its descendants. They end together unless disarmed.
struct Group(Option<u32>);

impl Group {
    #[cfg(unix)]
    fn pid(&self) -> io::Result<rustix::process::Pid> {
        self.0
            .and_then(|id| i32::try_from(id).ok())
            .and_then(rustix::process::Pid::from_raw)
            .ok_or_else(|| io::Error::other("Missing child PID"))
    }

    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        if let Ok(id) = self.pid() {
            let _ = rustix::process::kill_process_group(id, signal);
        }
    }

    fn terminate(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
    }

    fn kill(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::KILL);
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

/// A registered tool runs away from the workspace thread. Closing the MCP
/// request drops the execution future and terminates its process group.
#[cfg(unix)]
pub async fn tool(
    spec: ProcessSpec,
    mut reply: oneshot::Sender<Result<serde_json::Value, String>>,
) {
    let (_keep, stop) = oneshot::channel();
    let (events, _) = mpsc::channel(1);
    let result = tokio::select! {
        _ = reply.closed() => return,
        result = execute(0, spec, PathBuf::from("."), &events, stop, None) => result,
    };
    let _ = reply.send(match result {
        Err(err) => Err(err.to_string()),
        Ok(ProcessResult {
            error: Some(reason),
            ..
        }) => Err(reason),
        Ok(result) if result.code == Some(0) => {
            Ok(String::from_utf8_lossy(&result.stdout).into_owned().into())
        }
        Ok(result) => Err(format!(
            "Tool exited with {:?} · {}",
            result.code, result.stderr
        )),
    });
}

async fn foreground(
    spec: ProcessSpec,
    base: PathBuf,
    console: Option<mpsc::Sender<Job>>,
    mut stop: oneshot::Receiver<String>,
    stderr: Option<(u64, Stream, Events)>,
) -> io::Result<ProcessResult> {
    let (done, result) = oneshot::channel();
    let mut command = Command::new(&spec.argv[0]);
    command
        .args(&spec.argv[1..])
        .envs(spec.env)
        .current_dir(base.join(spec.cwd.unwrap_or_default()))
        .kill_on_drop(true);
    let unavailable = || io::Error::other("No terminal available");
    console
        .ok_or_else(unavailable)?
        .try_send(Job {
            command,
            done,
            stderr,
        })
        .map_err(|_| unavailable())?;
    let status = tokio::select! {
        status = result => status.map_err(|_| unavailable())??,
        reason = &mut stop => return Err(io::Error::other(reason.unwrap_or_default())),
        _ = sleep(spec.timeout.unwrap_or_default()), if spec.timeout.is_some() => return Err(io::Error::from(io::ErrorKind::TimedOut)),
    };
    Ok(ProcessResult {
        code: status.code(),
        signal: signal(status),
        ..Default::default()
    })
}

async fn execute(
    id: u64,
    spec: ProcessSpec,
    base: PathBuf,
    events: &Events,
    stopped: oneshot::Receiver<String>,
    writes: Option<mpsc::Receiver<Vec<u8>>>,
) -> io::Result<ProcessResult> {
    let cwd = spec.cwd.as_deref().unwrap_or(Path::new("."));
    let cwd = projects::resolve(&base, cwd)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", cwd.display())))?;
    let mut command = Command::new(&spec.argv[0]);
    command
        .args(&spec.argv[1..])
        .current_dir(&cwd)
        .envs(spec.env)
        .stdin(match &spec.stdin {
            Some(ProcessInput::File(path)) => naive_backend::file_stdin(cwd.join(path)).await?,
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let (mut group, mut child) = spawn_group(command)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", spec.argv[0])))?;
    let input = child.stdin.take();
    let write = async move {
        let Some(mut pipe) = input else { return };
        if let Some(ProcessInput::Text(text)) = spec.stdin {
            let _ = pipe.write_all(text.as_bytes()).await;
        } else if let Some(mut writes) = writes {
            while let Some(data) = writes.recv().await {
                if pipe.write_all(&data).await.is_err() {
                    break;
                }
            }
        }
    };
    let report = |stream, enabled: bool| enabled.then(|| (id, stream, events.clone()));
    let stdout = read(
        child.stdout.take().unwrap(),
        report(Stream::Stdout, spec.stream_stdout),
        spec.binary,
    );
    let stderr = read(
        child.stderr.take().unwrap(),
        report(Stream::Stderr, spec.stream_stderr),
        false,
    );
    let mut output = pin!(async {
        let (stdout, stderr) = tokio::try_join!(stdout, stderr)?;
        io::Result::Ok((child.wait().await?, stdout, stderr))
    });
    let mut work = pin!(async {
        tokio::select! {
            result = &mut output => result,
            () = write => output.await,
        }
    });
    let stop = async {
        let expired = async {
            match spec.timeout {
                Some(limit) => sleep(limit).await,
                None => pending().await,
            }
        };
        tokio::select! {
            reason = stopped => reason.ok(),
            () = expired => Some(format!("{} timed out", spec.argv[0])),
        }
    };
    let mut error = None;
    let finished = tokio::select! {
        finished = &mut work => Some(finished),
        reason = stop => {
            error = reason;
            None
        }
    };
    let (status, stdout, stderr) = match finished {
        Some(finished) => finished?,
        None => {
            group.terminate();
            match timeout(GRACE, &mut work).await {
                Ok(finished) => finished?,
                Err(_) => {
                    group.kill();
                    timeout(GRACE, &mut work).await??
                }
            }
        }
    };
    group.0 = None;
    Ok(ProcessResult {
        code: status.code(),
        signal: signal(status),
        stdout,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        error,
    })
}

#[cfg(unix)]
fn signal(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

#[cfg(not(unix))]
fn signal(_: ExitStatus) -> Option<i32> {
    None
}

/// Collect a stream, or report its complete lines or raw bytes as they arrive.
async fn read(
    mut pipe: impl AsyncRead + Unpin,
    report: Option<(u64, Stream, Events)>,
    raw: bool,
) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    loop {
        buffer.reserve(8 << 10);
        let ended = pipe.read_buf(&mut buffer).await? == 0;
        if let Some((id, stream, events)) = &report {
            let end = if raw || ended {
                buffer.len()
            } else {
                buffer
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .map_or(0, |i| i + 1)
            };
            if end > 0 {
                let rest = buffer.split_off(end);
                let data = std::mem::replace(&mut buffer, rest);
                let event = if raw {
                    ProcessEvent::Data(data)
                } else {
                    let text = String::from_utf8_lossy(&data);
                    ProcessEvent::Output(*stream, text.lines().map(Into::into).collect())
                };
                let _ = events.send((*id, event)).await;
            }
        }
        if ended {
            return Ok(buffer);
        }
        if buffer.len() > LIMIT {
            return Err(io::Error::other("The process wrote more than 16 MiB"));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tool_program_uses_the_calling_checkout_and_literal_arguments() {
        use naive_client::{App, Command};
        use naive_runtime::{ToolReply, config::Source};
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let config = root.join("init.lua");
        fs::write(&config, format!("require('naive.dev').setup({root:?})")).unwrap();
        let mut runtime = Source::Explicit(config).load().unwrap().runtime;
        let mut app = App::default();
        app.open(root.clone());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "preview".into(),
        });
        app.dispatch(Command::Submit);
        app.open("/another".into());
        let (tools, _) = runtime.agent_config(&app, session).unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "dev_type"));
        let path = root.join("scripts/preview");
        fs::create_dir(root.join("scripts")).unwrap();
        fs::write(
            &path,
            r#"#!/bin/sh
test -f init.lua || exit 1
printf '%s\n' "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let args = serde_json::json!({"text":"--config=$(pwd)"});
        let ToolReply::Program(spec) = runtime
            .call_tool(&mut app, session, "dev_type", args)
            .unwrap()
        else {
            panic!()
        };
        let (reply, result) = oneshot::channel();
        tool(spec, reply).await;
        assert_eq!(
            result.await.unwrap().unwrap(),
            "type\n--\n--config=$(pwd)\n"
        );
    }

    fn shell(script: &str) -> ProcessSpec {
        ProcessSpec {
            argv: ["sh", "-c", script].map(Into::into).into(),
            cwd: None,
            env: vec![],
            stdin: None,
            timeout: None,
            stream_stdout: false,
            stream_stderr: false,
            binary: false,
            foreground: false,
            service: false,
        }
    }

    async fn finish(processes: &mut Processes, spec: ProcessSpec) -> (Vec<String>, ProcessResult) {
        processes.apply(ProcessRequest::Start(1, spec), Path::new("/"));
        let mut lines = vec![];
        loop {
            match processes.next().await.1 {
                ProcessEvent::Output(_, more) => lines.extend(more),
                ProcessEvent::Data(_) => panic!("unexpected raw output"),
                ProcessEvent::Exited(result) => return (lines, result),
            }
        }
    }

    #[tokio::test]
    async fn file_input_is_relative_to_the_child_and_rejects_directories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("demo clip"), b"abc\0\xff").unwrap();
        let mut spec = shell("cat");
        spec.cwd = Some(dir.path().into());
        spec.stdin = Some(ProcessInput::File("demo clip".into()));
        let mut processes = Processes::new();
        let (_, result) = finish(&mut processes, spec.clone()).await;
        assert_eq!(result.stdout, b"abc\0\xff");
        spec.stdin = Some(ProcessInput::File(".".into()));
        let (_, result) = finish(&mut processes, spec).await;
        assert!(result.error.unwrap().contains("regular file"));
    }

    #[tokio::test]
    async fn a_failed_spawn_reports_the_program_and_releases_the_handle() {
        let mut processes = Processes::new();
        let mut spec = shell("");
        spec.argv = vec!["/missing/naive-test-program".into()];
        let (_, result) = finish(&mut processes, spec).await;
        assert!(result.error.unwrap().contains("naive-test-program"));
        assert_eq!(processes.len(), 0);
    }

    #[tokio::test]
    async fn stdout_preserves_binary_data() {
        let mut processes = Processes::new();
        let (_, result) = finish(&mut processes, shell(r"printf '\000\377abc'")).await;
        assert_eq!(result.stdout, b"\0\xffabc");
    }

    #[tokio::test]
    async fn raw_output_arrives_without_waiting_for_a_line() {
        let mut processes = Processes::new();
        let mut spec = shell(r"printf '\000\377{}'; read -r reply; printf %s $reply");
        spec.stdin = Some(ProcessInput::Pipe);
        spec.stream_stdout = true;
        spec.binary = true;
        processes.apply(ProcessRequest::Start(1, spec), Path::new("/"));
        let (_, event) = processes.next().await;
        assert_eq!(event, ProcessEvent::Data(b"\0\xff{}".to_vec()));
        processes.apply(ProcessRequest::Write(1, b"done\n".to_vec()), Path::new("/"));
        let (_, event) = processes.next().await;
        assert_eq!(event, ProcessEvent::Data(b"done".to_vec()));
        let (_, ProcessEvent::Exited(result)) = processes.next().await else {
            panic!()
        };
        assert_eq!((result.code, result.stdout), (Some(0), vec![]));
    }

    #[tokio::test]
    async fn output_status_and_input_reach_the_result() {
        let mut processes = Processes::new();
        let mut spec = shell("cat; pwd; echo $NAME >&2; exit 3");
        spec.stdin = Some(ProcessInput::Text("typed\n".into()));
        spec.env = vec![("NAME".into(), "naive".into())];
        let (lines, result) = finish(&mut processes, spec).await;
        assert!(lines.is_empty());
        assert_eq!(result.stdout, b"typed\n/\n");
        assert_eq!(result.stderr, "naive\n");
        assert_eq!((result.code, result.error), (Some(3), None));
        assert_eq!(processes.len(), 0);

        let mut spec = shell("");
        spec.argv = vec!["naive-missing-program".into()];
        let (_, result) = finish(&mut processes, spec).await;
        assert!(result.error.unwrap().contains("naive-missing-program"));
    }

    #[tokio::test]
    async fn writes_are_ordered_and_close_sends_eof_after_the_last_chunk() {
        let mut processes = Processes::new();
        let mut spec = shell("read request; echo \"$request\"; cat; echo done");
        spec.stdin = Some(ProcessInput::Pipe);
        spec.stream_stdout = true;
        spec.timeout = Some(Duration::from_secs(5));
        let base = Path::new("/");
        processes.apply(ProcessRequest::Start(1, spec), base);
        processes.apply(ProcessRequest::Write(1, "probe\n".into()), base);
        let (_, ProcessEvent::Output(_, lines)) = processes.next().await else {
            panic!()
        };
        assert_eq!(lines, ["probe"]);
        processes.apply(ProcessRequest::Write(1, "a".into()), base);
        processes.apply(ProcessRequest::Write(1, "b\n".into()), base);
        processes.apply(ProcessRequest::CloseStdin(1), base);
        processes.apply(ProcessRequest::Write(1, "late".into()), base);
        let mut output = vec![];
        loop {
            match processes.next().await.1 {
                ProcessEvent::Output(_, lines) => output.extend(lines),
                ProcessEvent::Data(_) => panic!("unexpected raw output"),
                ProcessEvent::Exited(result) => {
                    assert_eq!(result.code, Some(0));
                    break;
                }
            }
        }
        assert_eq!(output, ["ab", "done"]);
    }

    #[tokio::test]
    async fn an_open_input_handle_does_not_hold_up_exit_or_timeout() {
        let mut processes = Processes::new();
        for script in ["exit 3", "cat"] {
            let mut spec = shell(script);
            spec.stdin = Some(ProcessInput::Pipe);
            spec.timeout = Some(Duration::from_millis(500));
            let (_, result) = finish(&mut processes, spec).await;
            if script == "cat" {
                assert!(result.error.unwrap().contains("timed out"));
            } else {
                assert_eq!(result.code, Some(3));
            }
        }
    }

    #[tokio::test]
    async fn a_full_input_queue_reports_failure_instead_of_blocking_the_ui() {
        let mut processes = Processes::new();
        let mut spec = shell("sleep 60");
        spec.stdin = Some(ProcessInput::Pipe);
        spec.timeout = Some(Duration::from_secs(5));
        let base = Path::new("/");
        processes.apply(ProcessRequest::Start(1, spec), base);
        for _ in 0..=INPUT_QUEUE {
            processes.apply(ProcessRequest::Write(1, "x".into()), base);
        }
        let (_, ProcessEvent::Exited(result)) = processes.next().await else {
            panic!()
        };
        assert_eq!(result.error.as_deref(), Some("Process input queue full"));
    }

    #[tokio::test]
    async fn streams_report_whole_lines_and_the_last_partial_one() {
        let mut processes = Processes::new();
        let mut spec = shell("printf 'one\\ntw'; sleep 0.05; printf 'o\\n\\nlast'");
        spec.stream_stdout = true;
        let (lines, result) = finish(&mut processes, spec).await;
        assert_eq!(lines, ["one", "two", "", "last"]);
        assert_eq!(
            (result.code, result.stdout.as_slice()),
            (Some(0), b"".as_slice())
        );
    }

    #[tokio::test]
    async fn stopping_a_process_reaches_its_descendants() {
        let mut processes = Processes::new();
        let mut spec = shell("sleep 60 & echo $!; wait");
        spec.timeout = Some(Duration::from_millis(100));
        let (_, result) = finish(&mut processes, spec).await;
        assert_eq!(result.signal, Some(15));
        assert!(result.error.unwrap().contains("timed out"));
        assert!(!result.stdout.is_empty());

        processes.apply(ProcessRequest::Start(2, shell("sleep 60")), Path::new("/"));
        processes.apply(ProcessRequest::Kill(2), Path::new("/"));
        let (id, ProcessEvent::Exited(result)) = processes.next().await else {
            panic!()
        };
        assert_eq!((id, result.signal, result.error), (2, Some(15), None));
    }
}
