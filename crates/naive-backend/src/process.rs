//! Backend processes support streaming line-based protocols and bounded
//! one-shot commands with binary output.
use std::{
    collections::HashMap,
    io::{self, Read},
    path::Path,
    pin::pin,
    process::Stdio,
};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Duration, Instant, sleep_until, timeout},
};

/// How long a program has to exit after a polite request.
const GRACE: Duration = Duration::from_secs(2);
/// The end of stderr usually explains a failure.
const STDERR: usize = 4 << 10;

#[derive(Debug)]
pub(crate) struct Spec {
    pub argv: Vec<String>,
    pub plain_text: bool,
    pub cwd: Option<String>,
    pub env: HashMap<String, String>,
}

#[derive(Debug)]
pub(crate) enum Request {
    Start(u64, Spec),
    Send(u64, Value),
    /// End its input. The program decides when to exit.
    Close(u64),
    CloseAfter(u64, Duration),
    Kill(u64),
}

#[derive(Debug, Default)]
pub(crate) struct Exit {
    pub code: Option<i32>,
    pub stderr: String,
    pub error: Option<String>,
}

#[derive(Debug)]
pub(crate) enum Event {
    Message(Value),
    Exited(Exit),
}

struct Handle {
    input: Option<mpsc::UnboundedSender<Vec<u8>>>,
    close_at: Option<Instant>,
    /// Dropping the sender stops the program.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

pub(crate) struct Processes {
    live: HashMap<u64, Handle>,
    events: mpsc::Sender<(u64, Event)>,
    received: mpsc::Receiver<(u64, Event)>,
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

    pub fn apply(&mut self, request: Request) -> io::Result<()> {
        match request {
            Request::Start(id, spec) => {
                let (input, lines) = mpsc::unbounded_channel();
                let (stop, stopped) = oneshot::channel();
                let events = self.events.clone();
                let task = tokio::spawn(async move {
                    let exit = execute(id, spec, lines, &events, stopped).await;
                    let exit = exit.unwrap_or_else(|error| Exit {
                        error: Some(error.to_string()),
                        ..Default::default()
                    });
                    let _ = events.send((id, Event::Exited(exit))).await;
                });
                let handle = Handle {
                    input: Some(input),
                    close_at: None,
                    stop: Some(stop),
                    task,
                };
                self.live.insert(id, handle);
            }
            Request::Send(id, message) => {
                if let Some(input) = self.live.get(&id).and_then(|p| p.input.as_ref()) {
                    let mut bytes = serde_json::to_vec(&message)?;
                    bytes.push(b'\n');
                    let _ = input.send(bytes);
                }
            }
            Request::Close(id) => {
                if let Some(process) = self.live.get_mut(&id) {
                    process.input = None;
                    process.close_at = None;
                }
            }
            Request::CloseAfter(id, delay) => {
                if let Some(process) = self.live.get_mut(&id) {
                    process.close_at = Some(Instant::now() + delay);
                }
            }
            Request::Kill(id) => {
                if let Some(process) = self.live.get_mut(&id) {
                    process.stop = None;
                }
            }
        }
        Ok(())
    }

    pub async fn next(&mut self) -> (u64, Event) {
        let (id, event) = loop {
            let next = self
                .live
                .iter()
                .filter_map(|(&id, process)| Some((process.close_at?, id)))
                .min();
            let Some((deadline, id)) = next else {
                break self.received.recv().await.unwrap();
            };
            tokio::select! {
                event = self.received.recv() => break event.unwrap(),
                () = sleep_until(deadline) => {
                    let process = self.live.get_mut(&id).unwrap();
                    process.input = None;
                    process.close_at = None;
                }
            }
        };
        if matches!(event, Event::Exited(_)) {
            self.live.remove(&id);
        }
        (id, event)
    }

    /// Stop every program and wait for it.
    pub async fn shutdown(self) {
        let Self { live, received, .. } = self;
        drop(received);
        let tasks: Vec<_> = live.into_values().map(|process| process.task).collect();
        for task in tasks {
            let _ = task.await;
        }
    }
}

/// The program and its descendants.
pub(crate) struct Group(Option<u32>);

impl Group {
    pub(crate) fn new(id: Option<u32>) -> Self {
        Self(id)
    }

    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }

    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        let id = self.0.and_then(|id| i32::try_from(id).ok());
        if let Some(id) = id.and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(id, signal);
        }
    }

    pub(crate) fn terminate(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
    }

    pub(crate) fn kill(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::KILL);
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

fn open_file_stdin(path: &Path) -> io::Result<Stdio> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    let file = std::fs::File::from(open(path, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file for stdin"));
    }
    Ok(Stdio::from(file))
}

/// Keep file input seekable for tools which read headers at the end of a file.
pub async fn file_stdin(path: std::path::PathBuf) -> io::Result<Stdio> {
    tokio::task::spawn_blocking(move || open_file_stdin(&path)).await?
}

fn drain_pipe(pipe: &mut Option<impl Read>, output: &mut Vec<u8>, limit: usize) -> io::Result<()> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(());
    };
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => {
                *pipe = None;
                return Ok(());
            }
            Ok(count) => {
                output.extend_from_slice(&buffer[..count]);
                if output.len() > limit {
                    return Err(io::Error::other("Process output exceeded 16 MiB"));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn set_nonblocking(fd: impl std::os::fd::AsFd) -> io::Result<()> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    let flags = fcntl_getfl(&fd)?;
    fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
    Ok(())
}

/// Run a bounded one-shot command directly with non-blocking pipe polling and
/// process-group isolation instead of spawning a per-call runtime thread.
#[cfg(unix)]
pub(super) fn capture(
    argv: Vec<String>,
    input: Option<String>,
    deadline: Duration,
) -> io::Result<std::process::Output> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::os::unix::process::CommandExt;

    const LIMIT: usize = 16 << 20;

    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::other("Empty command"))?;
    let end = std::time::Instant::now()
        .checked_add(deadline)
        .ok_or_else(|| io::Error::other("Command timeout out of range"))?;
    let stdin = match input {
        Some(path) => open_file_stdin(Path::new(&path))?,
        None => Stdio::null(),
    };
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command.spawn()?;
    let mut group = Group::new(Some(child.id()));
    let mut stdout_pipe = Some(child.stdout.take().expect("piped stdout"));
    let mut stderr_pipe = Some(child.stderr.take().expect("piped stderr"));

    let result = (|| -> io::Result<std::process::Output> {
        set_nonblocking(stdout_pipe.as_ref().unwrap())?;
        set_nonblocking(stderr_pipe.as_ref().unwrap())?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();

        while stdout_pipe.is_some() || stderr_pipe.is_some() {
            let remaining = end.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let slice = remaining.min(Duration::from_secs(60));
            let ts = Timespec {
                tv_sec: slice.as_secs() as _,
                tv_nsec: slice.subsec_nanos() as _,
            };
            let poll_result = match (&stdout_pipe, &stderr_pipe) {
                (Some(out), Some(err)) => {
                    let mut fds = [
                        PollFd::new(out, PollFlags::IN),
                        PollFd::new(err, PollFlags::IN),
                    ];
                    poll(&mut fds, Some(&ts))
                }
                (Some(out), None) => {
                    let mut fds = [PollFd::new(out, PollFlags::IN)];
                    poll(&mut fds, Some(&ts))
                }
                (None, Some(err)) => {
                    let mut fds = [PollFd::new(err, PollFlags::IN)];
                    poll(&mut fds, Some(&ts))
                }
                (None, None) => break,
            };
            match poll_result {
                Ok(0) => {
                    if std::time::Instant::now() >= end {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    continue;
                }
                Ok(_) => {
                    drain_pipe(&mut stdout_pipe, &mut stdout, LIMIT)?;
                    drain_pipe(&mut stderr_pipe, &mut stderr, LIMIT)?;
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
        }

        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(std::process::Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            let remaining = end.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
    })();

    match result {
        Ok(output) => {
            group.disarm();
            Ok(output)
        }
        Err(error) => {
            drop(stdout_pipe);
            drop(stderr_pipe);
            group.kill();
            group.disarm();
            let _ = child.wait();
            Err(error)
        }
    }
}

async fn execute(
    id: u64,
    spec: Spec,
    mut input: mpsc::UnboundedReceiver<Vec<u8>>,
    events: &mpsc::Sender<(u64, Event)>,
    mut stopped: oneshot::Receiver<()>,
) -> io::Result<Exit> {
    let program = &spec.argv[0];
    let mut command = Command::new(program);
    command
        .args(&spec.argv[1..])
        .envs(spec.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd {
        std::fs::read_dir(cwd).map_err(|e| io::Error::new(e.kind(), format!("{cwd} · {e}")))?;
        command.current_dir(cwd);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("{program} · {e}")))?;
    let mut group = Group(child.id());

    let mut stdin = child.stdin.take().expect("piped stdin");
    let mut write = pin!(async move {
        while let Some(bytes) = input.recv().await {
            if stdin.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });
    let mut lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
    let read = async {
        while let Some(line) = lines.next_line().await? {
            let message = if spec.plain_text {
                Value::String(line)
            } else if line.starts_with('{') {
                serde_json::from_str(&line)
                    .map_err(|e| io::Error::other(format!("Invalid message · {e}")))?
            } else {
                continue;
            };
            if events.send((id, Event::Message(message))).await.is_err() {
                break;
            }
        }
        io::Result::Ok(())
    };
    let mut stderr = child.stderr.take().expect("piped stderr");
    let errors = async {
        let (mut tail, mut buffer) = (Vec::new(), [0; 1024]);
        while let Ok(count @ 1..) = stderr.read(&mut buffer).await {
            tail.extend_from_slice(&buffer[..count]);
            let excess = tail.len().saturating_sub(STDERR);
            tail.drain(..excess);
        }
        String::from_utf8_lossy(&tail).into_owned()
    };
    let mut output = pin!(async {
        let ((), tail) = tokio::try_join!(read, async { Ok(errors.await) })?;
        io::Result::Ok(tail)
    });

    let mut writing = true;
    let mut deadline = None;
    let tail = loop {
        tokio::select! {
            tail = &mut output => break tail?,
            () = &mut write, if writing => writing = false,
            _ = &mut stopped, if deadline.is_none() => {
                group.terminate();
                deadline = Some(Instant::now() + GRACE);
            }
            () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                group.kill();
                break String::new();
            }
        }
    };
    let status = timeout(GRACE, child.wait()).await;
    if status.is_ok() {
        group.0 = None;
    }
    Ok(Exit {
        code: status.ok().transpose()?.and_then(|status| status.code()),
        stderr: tail,
        error: None,
    })
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn delayed_close_ends_input_even_without_more_output() {
    let mut processes = Processes::new();
    let spec = Spec {
        argv: vec!["cat".into()],
        plain_text: true,
        cwd: None,
        env: HashMap::new(),
    };
    processes.apply(Request::Start(1, spec)).unwrap();
    processes
        .apply(Request::CloseAfter(1, Duration::from_millis(10)))
        .unwrap();
    let (id, event) = timeout(Duration::from_secs(3), processes.next())
        .await
        .unwrap();
    assert_eq!(id, 1);
    assert!(matches!(event, Event::Exited(Exit { code: Some(0), .. })));
    processes.shutdown().await;
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn capture_preserves_binary_streams_and_exit_status() {
    let output = capture(
        vec![
            "sh".into(),
            "-c".into(),
            r"printf '\000\377'; printf 'oops' >&2; exit 7".into(),
        ],
        None,
        Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"\0\xff");
    assert_eq!(output.stderr, b"oops");
}

#[cfg(all(test, unix))]
#[test]
fn capture_stops_stalled_or_oversized_commands() {
    let error = capture(
        vec!["sleep".into(), "5".into()],
        None,
        Duration::from_millis(50),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    let error = capture(vec!["yes".into()], None, Duration::from_secs(5)).unwrap_err();
    assert!(error.to_string().contains("16 MiB"));
}

#[cfg(all(test, unix))]
#[test]
fn capture_drains_large_concurrent_stdout_and_stderr_without_deadlock() {
    let output = capture(
        vec![
            "sh".into(),
            "-c".into(),
            "head -c 131072 /dev/zero | tr '\\0' 'a' & head -c 131072 /dev/zero | tr '\\0' 'b' >&2 & wait"
                .into(),
        ],
        None,
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout.len(), 131072);
    assert_eq!(output.stderr.len(), 131072);
    assert!(output.stdout.iter().all(|&b| b == b'a'));
    assert!(output.stderr.iter().all(|&b| b == b'b'));
}

#[cfg(all(test, unix))]
#[test]
fn capture_handles_huge_and_overflowing_timeouts() {
    let error = capture(vec!["true".into()], None, Duration::MAX).unwrap_err();
    assert!(error.to_string().contains("timeout out of range"));

    match capture(
        vec!["sh".into(), "-c".into(), "sleep 0.02; printf ok".into()],
        None,
        Duration::from_millis(u64::MAX),
    ) {
        Ok(output) => {
            assert_eq!(output.status.code(), Some(0));
            assert_eq!(output.stdout, b"ok");
        }
        Err(error) => assert!(error.to_string().contains("timeout out of range")),
    }
}
