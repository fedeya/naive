//! Backend processes support streaming line-based protocols and bounded
//! one-shot commands with binary output.
use std::{collections::HashMap, io, pin::pin, process::Stdio};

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
                    // A program that has exited reports it separately.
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
        // This struct holds a sender, so the channel cannot close.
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
        // Nobody reads the remaining events. A blocked send must fail.
        drop(received);
        let tasks: Vec<_> = live.into_values().map(|process| process.task).collect();
        for task in tasks {
            let _ = task.await;
        }
    }
}

/// The program and its descendants.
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

/// The provider runs on a current-thread runtime. Drive the command and its
/// deadline separately while the synchronous Lua caller waits.
pub(super) fn capture(
    argv: Vec<String>,
    input: Option<String>,
    deadline: Duration,
) -> io::Result<std::process::Output> {
    std::thread::Builder::new()
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(run_once(argv, input, deadline))
        })?
        .join()
        .map_err(|_| io::Error::other("Command thread panicked"))?
}

async fn read_bytes(pipe: impl tokio::io::AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    const LIMIT: u64 = 16 << 20;
    let mut bytes = Vec::new();
    pipe.take(LIMIT + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Process output exceeded 16 MiB"));
    }
    Ok(bytes)
}

/// Keep file input seekable for tools which read headers at the end of a file.
pub async fn file_stdin(path: std::path::PathBuf) -> io::Result<Stdio> {
    use rustix::fs::{Mode, OFlags, open};
    tokio::task::spawn_blocking(move || {
        // A path can become a FIFO between a plugin's stat and launch.
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
        let file = std::fs::File::from(open(path, flags, Mode::empty())?);
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Expected a regular file for stdin"));
        }
        Ok(Stdio::from(file))
    })
    .await?
}

async fn run_once(
    argv: Vec<String>,
    input: Option<String>,
    deadline: Duration,
) -> io::Result<std::process::Output> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::other("Empty command"))?;
    let stdin = match input {
        Some(path) => file_stdin(path.into()).await?,
        None => Stdio::null(),
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn()?;
    let mut group = Group(child.id());
    let stdout = read_bytes(child.stdout.take().expect("piped stdout"));
    let stderr = read_bytes(child.stderr.take().expect("piped stderr"));
    let read = async {
        let (stdout, stderr) = tokio::try_join!(stdout, stderr)?;
        let status = child.wait().await?;
        group.0 = None;
        Ok(std::process::Output {
            status,
            stdout,
            stderr,
        })
    };
    let result = timeout(deadline, read)
        .await
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
    if result.is_err() {
        drop(group);
        let _ = child.kill().await;
    }
    result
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
        // A missing directory would look like a missing program.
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
        // The ID can belong to another program once this one has been reaped.
        // Descendants that outlive it on purpose keep running.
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
