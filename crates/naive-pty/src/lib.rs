//! One local process per host. The owner routes ordered events to clients
//! and keeps the host alive independently of those clients.
mod foreground;

use std::{
    collections::VecDeque,
    env,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, mpsc as sync},
    thread,
};

use foreground::Foreground;
pub use portable_pty::PtySize;
use portable_pty::{Child, CommandBuilder, native_pty_system};
use serde::{Deserialize, Serialize};

pub type PtyId = u64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySpec {
    pub cwd: PathBuf,
    /// Empty launches the user's interactive shell.
    pub argv: Vec<String>,
    /// Local control socket exposed to this command, if enabled.
    pub control: Option<PathBuf>,
}

/// Events share one zero-based sequence per PTY. Only output advances the byte offset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtyEvent {
    /// Offset of the first byte since spawn.
    Output {
        seq: u64,
        offset: u64,
        bytes: Vec<u8>,
    },
    Resized {
        seq: u64,
        size: PtySize,
    },
    /// The slave closed. No further output will follow.
    Exited {
        seq: u64,
        status: Option<PtyExitStatus>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtyExitStatus {
    Code(u32),
    Signal(String),
}

/// Historical output only. Discard DA/CPR replies, bells and notifications
/// while replaying. The size is current, not a history of previous sizes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySnapshot {
    pub size: PtySize,
    /// Raw suffix ending at next_offset (exclusive). Truncation may split
    /// a character or escape sequence. This is not a screen checkpoint.
    pub bytes: Vec<u8>,
    pub next_offset: u64,
    /// First event not covered by this snapshot, including resizes and exit.
    pub next_seq: u64,
    pub exited: bool,
    pub status: Option<PtyExitStatus>,
}

const MAX_PENDING_RESIZES: usize = 256;
const REPLAY_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct Replay {
    size: PtySize,
    bytes: VecDeque<u8>,
    next_offset: u64,
    next_seq: u64,
    exited: bool,
    status: Option<PtyExitStatus>,
    eof: bool,
    sink: Option<Sink>,
    pending: VecDeque<PtyEvent>,
}

impl Replay {
    fn sequence(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    fn append(&mut self, bytes: &[u8]) -> u64 {
        let offset = self.next_offset;
        self.next_offset += bytes.len() as u64;
        let tail = &bytes[bytes.len().saturating_sub(REPLAY_BYTES)..];
        let discard = (self.bytes.len() + tail.len()).saturating_sub(REPLAY_BYTES);
        self.bytes.drain(..discard);
        self.bytes.extend(tail);
        offset
    }
}

struct Process {
    child: Box<dyn Child + Send + Sync>,
    status: sync::Sender<portable_pty::ExitStatus>,
}

type Sink = Box<dyn FnMut(PtyEvent) + Send>;

struct Stream {
    replay: Mutex<Replay>,
    idle: Condvar,
}

impl Stream {
    // The reader waits for the sink to preserve backpressure. A resize
    // can come from the UI draining output, so it must never wait for it.
    fn reader(&self) -> MutexGuard<'_, Replay> {
        self.idle
            .wait_while(self.replay.lock().unwrap(), |r| r.sink.is_none())
            .unwrap()
    }

    fn publish(&self, mut replay: MutexGuard<'_, Replay>, mut event: PtyEvent) {
        let Some(mut sink) = replay.sink.take() else {
            replay.pending.push_back(event);
            return;
        };
        drop(replay);
        loop {
            sink(event);
            let mut replay = self.replay.lock().unwrap();
            let Some(next) = replay.pending.pop_front() else {
                if !replay.exited {
                    replay.sink = Some(sink);
                    self.idle.notify_one();
                }
                return;
            };
            event = next;
        }
    }
}

pub struct PtyHost {
    child: Arc<Mutex<Option<Process>>>,
    foreground: Mutex<Foreground>,
    writer: sync::SyncSender<Vec<u8>>,
    stream: Arc<Stream>,
}

impl PtyHost {
    /// The callback runs serially on the reader or resizing thread, outside the replay lock.
    /// Blocking it applies backpressure to the process.
    pub fn spawn(
        id: PtyId,
        spec: PtySpec,
        size: PtySize,
        mut emit: impl FnMut(PtyId, PtyEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let pair = native_pty_system()
            .openpty(size)
            .map_err(io::Error::other)?;
        let mut cmd = if let Some((program, args)) = spec.argv.split_first() {
            let mut cmd = CommandBuilder::new(program);
            cmd.args(args);
            cmd
        } else {
            let mut cmd =
                CommandBuilder::new(env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
            cmd.arg("-i");
            cmd
        };
        cmd.cwd(&spec.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PWD", &spec.cwd);
        for key in [
            "LINES",
            "COLUMNS",
            "TERM_PROGRAM",
            "NAIVE_GRAPHICS",
            "KITTY_WINDOW_ID",
            "KITTY_LISTEN_ON",
            "TMUX",
            "TMUX_PANE",
        ] {
            cmd.env_remove(key);
        }
        if let Some(path) = spec.control {
            cmd.env("NAIVE_SOCKET", path);
            cmd.env("NAIVE_TERMINAL_ID", id.to_string());
            cmd.env("NAIVE_BIN", env::current_exe()?);
        } else {
            for key in ["NAIVE_SOCKET", "NAIVE_TERMINAL_ID", "NAIVE_BIN"] {
                cmd.env_remove(key);
            }
        }
        let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
        let program = cmd
            .get_argv()
            .first()
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
        let launched = child
            .process_id()
            .zip(program)
            .map(|(pid, name)| (pid as i32, name));
        drop(pair.slave);

        // Neither a long paste nor a busy background command should block the UI.
        let (tx, rx) = sync::sync_channel::<Vec<u8>>(256);
        let (status, exit) = sync::channel();
        let host = Self {
            child: Arc::new(Mutex::new(Some(Process { child, status }))),
            foreground: Mutex::new(Foreground::new(pair.master, launched)),
            writer: tx,
            stream: Arc::new(Stream {
                idle: Condvar::new(),
                replay: Mutex::new(Replay {
                    sink: Some(Box::new(move |event| emit(id, event))),
                    size,
                    ..Default::default()
                }),
            }),
        };
        let stream = host.stream.clone();
        let child = host.child.clone();
        thread::Builder::new()
            .name("naive-pty-input".into())
            .spawn(move || {
                for bytes in rx {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("naive-pty-output".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                loop {
                    let len = match reader.read(&mut buffer) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => 0, // A closed slave commonly reports EIO.
                        Ok(len) => len,
                    };
                    if len == 0 {
                        stream.replay.lock().unwrap().eof = true;
                        let status = shutdown(&child, false)
                            .ok()
                            .and_then(|()| exit.recv().ok())
                            .map(|status| match status.signal() {
                                Some(signal) => PtyExitStatus::Signal(signal.to_owned()),
                                None => PtyExitStatus::Code(status.exit_code()),
                            });
                        let mut replay = stream.reader();
                        replay.exited = true;
                        replay.status = status.clone();
                        let seq = replay.sequence();
                        stream.publish(replay, PtyEvent::Exited { seq, status });
                        break;
                    }
                    let bytes = buffer[..len].to_vec();
                    let mut replay = stream.reader();
                    let offset = replay.append(&bytes);
                    let seq = replay.sequence();
                    stream.publish(replay, PtyEvent::Output { seq, offset, bytes });
                }
            })?;
        Ok(host)
    }

    /// Queue input without waiting for the program to read it.
    pub fn write(&self, bytes: Vec<u8>) -> Result<(), sync::TrySendError<Vec<u8>>> {
        if self.stream.replay.lock().unwrap().eof {
            return Err(sync::TrySendError::Disconnected(bytes));
        }
        self.writer.try_send(bytes)
    }

    /// Returns WouldBlock if a slow callback has filled the resize queue.
    /// No resize is applied in that case.
    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        let mut replay = self.stream.replay.lock().unwrap();
        if replay.eof {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if replay.pending.len() >= MAX_PENDING_RESIZES {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.foreground
            .lock()
            .unwrap()
            .master
            .resize(size)
            .map_err(io::Error::other)?;
        replay.size = size;
        let event = PtyEvent::Resized {
            seq: replay.sequence(),
            size,
        };
        self.stream.publish(replay, event);
        Ok(())
    }

    pub fn foreground_process(&self) -> Option<String> {
        self.foreground.lock().unwrap().name()
    }

    /// Queue events before attaching, then skip events with seq below next_seq.
    /// Discard query replies (DA/CPR), bells and notifications from historical
    /// replay. Stage 2 must designate one live query responder per PTY.
    pub fn snapshot(&self) -> PtySnapshot {
        let replay = self.stream.replay.lock().unwrap();
        PtySnapshot {
            size: replay.size,
            bytes: replay.bytes.iter().copied().collect(),
            next_offset: replay.next_offset,
            next_seq: replay.next_seq,
            exited: replay.exited,
            status: replay.status.clone(),
        }
    }

    /// Allow the child to handle hangup before forcing termination on Unix.
    pub fn close(&self) -> io::Result<()> {
        shutdown(&self.child, false)
    }

    /// Force termination without the hangup grace period.
    pub fn kill(&self) -> io::Result<()> {
        shutdown(&self.child, true)
    }
}

impl Drop for PtyHost {
    fn drop(&mut self) {
        let _ = shutdown(&self.child, false);
    }
}

// EOF and explicit shutdown can race. Only one path may signal and reap.
fn shutdown(process: &Mutex<Option<Process>>, force: bool) -> io::Result<()> {
    let mut guard = process.lock().unwrap();
    let Some(Process { child, status }) = guard.as_mut() else {
        return Ok(());
    };
    if let Some(result) = child.try_wait()? {
        let _ = status.send(result);
        guard.take();
        return Ok(());
    }
    #[cfg(unix)]
    if force {
        use rustix::process::{Pid, Signal, kill_process};
        let pid = child
            .process_id()
            .and_then(|id| Pid::from_raw(id as i32))
            .ok_or_else(|| io::Error::other("Missing PTY process ID"))?;
        kill_process(pid, Signal::KILL)?;
    } else {
        child.kill()?;
    }
    #[cfg(not(unix))]
    {
        let _ = force;
        child.kill()?;
    }
    // A killed program can wait for its output to drain or the PTY to close.
    let Process { mut child, status } = guard.take().unwrap();
    thread::Builder::new()
        .name("naive-pty-exit".into())
        .spawn(move || {
            if let Ok(result) = child.wait() {
                let _ = status.send(result);
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests;
