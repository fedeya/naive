//! Run the processes that plugins request. The UI never waits for them.
use std::{
    collections::HashMap,
    future::pending,
    io,
    path::{Path, PathBuf},
    pin::pin,
    process::{ExitStatus, Stdio},
};

use naive_client::{ProcessEvent, ProcessRequest, ProcessResult, ProcessSpec, Stream};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{mpsc, oneshot},
    time::{Duration, sleep, timeout},
};

use crate::projects;

/// The most output to keep in memory for one stream.
const LIMIT: usize = 16 << 20;
/// How long a process has to exit after a polite request.
const GRACE: Duration = Duration::from_secs(2);

type Events = mpsc::Sender<(u64, ProcessEvent)>;

pub struct Processes {
    /// Dropping a sender stops its process.
    live: HashMap<u64, oneshot::Sender<()>>,
    events: Events,
    received: mpsc::Receiver<(u64, ProcessEvent)>,
}

impl Processes {
    pub fn new() -> Self {
        let (events, received) = mpsc::channel(64);
        Self {
            live: HashMap::new(),
            events,
            received,
        }
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn apply(&mut self, request: ProcessRequest, base: &Path) {
        match request {
            ProcessRequest::Start(id, spec) => {
                let (stop, stopped) = oneshot::channel();
                self.live.insert(id, stop);
                let (events, base) = (self.events.clone(), base.to_owned());
                tokio::spawn(async move {
                    let result = execute(id, spec, base, &events, stopped).await;
                    let result = result.unwrap_or_else(|error| ProcessResult {
                        error: Some(error.to_string()),
                        ..Default::default()
                    });
                    let _ = events.send((id, ProcessEvent::Exited(result))).await;
                });
            }
            // It still reports its exit.
            ProcessRequest::Kill(id) => {
                if let Some(stop) = self.live.get_mut(&id) {
                    *stop = oneshot::channel().0;
                }
            }
        }
    }

    pub async fn next(&mut self) -> (u64, ProcessEvent) {
        // This struct holds a sender, so the channel cannot close.
        let (id, event) = self.received.recv().await.unwrap();
        if matches!(event, ProcessEvent::Exited(_)) {
            self.live.remove(&id);
        }
        (id, event)
    }
}

/// The process and its descendants. They end together unless disarmed.
struct Group(Option<u32>);

impl Group {
    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        let id = self.0.and_then(|id| i32::try_from(id).ok());
        if let Some(id) = id.and_then(rustix::process::Pid::from_raw) {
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
        result = execute(0, spec, PathBuf::from("."), &events, stop) => result,
    };
    let _ = reply.send(match result {
        Err(err) => Err(err.to_string()),
        Ok(ProcessResult {
            error: Some(reason),
            ..
        }) => Err(reason),
        Ok(result) if result.code == Some(0) => Ok(result.stdout.into()),
        Ok(result) => Err(format!(
            "Tool exited with {:?} · {}",
            result.code, result.stderr
        )),
    });
}

async fn execute(
    id: u64,
    spec: ProcessSpec,
    base: PathBuf,
    events: &Events,
    stopped: oneshot::Receiver<()>,
) -> io::Result<ProcessResult> {
    let cwd = spec.cwd.as_deref().unwrap_or(Path::new("."));
    let cwd = projects::resolve(&base, cwd)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", cwd.display())))?;
    let mut command = Command::new(&spec.argv[0]);
    command
        .args(&spec.argv[1..])
        .current_dir(cwd)
        .envs(spec.env)
        .stdin(if spec.stdin.is_some() || spec.keep_stdin_open {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", spec.argv[0])))?;
    let mut group = Group(child.id());

    let mut input = child.stdin.take();
    let write = async {
        if let (Some(pipe), Some(text)) = (&mut input, spec.stdin) {
            // The process may exit without reading everything.
            let _ = pipe.write_all(text.as_bytes()).await;
        }
        if !spec.keep_stdin_open {
            input.take();
        }
        Ok(())
    };
    let report = |stream, enabled: bool| enabled.then(|| (id, stream, events.clone()));
    let stdout = read(
        child.stdout.take().unwrap(),
        report(Stream::Stdout, spec.stream_stdout),
    );
    let stderr = read(
        child.stderr.take().unwrap(),
        report(Stream::Stderr, spec.stream_stderr),
    );
    let mut work = pin!(async {
        let (stdout, stderr, ()) = tokio::try_join!(stdout, stderr, write)?;
        // Reap it last, so its ID stays valid for as long as we may signal it.
        io::Result::Ok((child.wait().await?, stdout, stderr))
    });
    let stop = async {
        let expired = async {
            match spec.timeout {
                Some(limit) => sleep(limit).await,
                None => pending().await,
            }
        };
        tokio::select! {
            _ = stopped => None,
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
        stderr,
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

/// Collect a stream, or report its complete lines as they arrive.
async fn read(
    mut pipe: impl AsyncRead + Unpin,
    report: Option<(u64, Stream, Events)>,
) -> io::Result<String> {
    let mut buffer = Vec::new();
    loop {
        buffer.reserve(8 << 10);
        let ended = pipe.read_buf(&mut buffer).await? == 0;
        if let Some((id, stream, events)) = &report {
            let end = if ended {
                buffer.len()
            } else {
                buffer
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .map_or(0, |i| i + 1)
            };
            if end > 0 {
                let rest = buffer.split_off(end);
                let text = String::from_utf8_lossy(&buffer);
                let lines = text.lines().map(Into::into).collect();
                buffer = rest;
                let event = ProcessEvent::Output(*stream, lines);
                let _ = events.send((*id, event)).await;
            }
        }
        if ended {
            return Ok(String::from_utf8_lossy(&buffer).into_owned());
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
            keep_stdin_open: false,
            timeout: None,
            stream_stdout: false,
            stream_stderr: false,
        }
    }

    async fn finish(processes: &mut Processes, spec: ProcessSpec) -> (Vec<String>, ProcessResult) {
        processes.apply(ProcessRequest::Start(1, spec), Path::new("/"));
        let mut lines = vec![];
        loop {
            match processes.next().await.1 {
                ProcessEvent::Output(_, more) => lines.extend(more),
                ProcessEvent::Exited(result) => return (lines, result),
            }
        }
    }

    #[tokio::test]
    async fn output_status_and_input_reach_the_result() {
        let mut processes = Processes::new();
        let mut spec = shell("cat; pwd; echo $NAME >&2; exit 3");
        spec.stdin = Some("typed\n".into());
        spec.env = vec![("NAME".into(), "naive".into())];
        let (lines, result) = finish(&mut processes, spec).await;
        assert!(lines.is_empty());
        assert_eq!(result.stdout, "typed\n/\n");
        assert_eq!(result.stderr, "naive\n");
        assert_eq!((result.code, result.error), (Some(3), None));
        assert_eq!(processes.len(), 0);

        let mut spec = shell("");
        spec.argv = vec!["naive-missing-program".into()];
        let (_, result) = finish(&mut processes, spec).await;
        assert!(result.error.unwrap().contains("naive-missing-program"));
    }

    #[tokio::test]
    async fn keep_stdin_open_allows_a_reply_before_eof() {
        let mut processes = Processes::new();
        let mut spec = shell("read request; echo \"$request\"; read more || echo eof");
        spec.stdin = Some("probe\n".into());
        spec.keep_stdin_open = true;
        spec.stream_stdout = true;
        spec.timeout = Some(Duration::from_secs(5));
        processes.apply(ProcessRequest::Start(1, spec), Path::new("/"));
        let (_, ProcessEvent::Output(_, lines)) = processes.next().await else {
            panic!()
        };
        assert_eq!(lines, ["probe"]);
        processes.apply(ProcessRequest::Kill(1), Path::new("/"));
        let (_, ProcessEvent::Exited(result)) = processes.next().await else {
            panic!()
        };
        assert_eq!(result.signal, Some(15));
    }

    #[tokio::test]
    async fn streams_report_whole_lines_and_the_last_partial_one() {
        let mut processes = Processes::new();
        let mut spec = shell("printf 'one\\ntw'; sleep 0.05; printf 'o\\n\\nlast'");
        spec.stream_stdout = true;
        let (lines, result) = finish(&mut processes, spec).await;
        assert_eq!(lines, ["one", "two", "", "last"]);
        assert_eq!((result.code, result.stdout.as_str()), (Some(0), ""));
    }

    #[tokio::test]
    async fn stopping_a_process_reaches_its_descendants() {
        let mut processes = Processes::new();
        // The child keeps the pipe open, so this ends only when both stop.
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
