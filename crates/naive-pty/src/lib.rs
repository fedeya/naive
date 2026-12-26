//! One local process per host. The owner routes ordered events to clients
//! and keeps the host alive independently of those clients.
mod foreground;

use std::{
    collections::VecDeque,
    env,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc as sync},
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtyEvent {
    /// Offset of the first byte since spawn.
    Output { offset: u64, bytes: Vec<u8> },
    /// The slave closed. No further output will follow.
    Exited,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySnapshot {
    pub size: PtySize,
    /// Raw suffix ending at next_offset (exclusive). Truncation may split
    /// a character or escape sequence. This is not a screen checkpoint.
    pub bytes: Vec<u8>,
    pub next_offset: u64,
    pub exited: bool,
}

const REPLAY_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct Replay {
    size: PtySize,
    bytes: VecDeque<u8>,
    next_offset: u64,
    exited: bool,
}

impl Replay {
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

type Process = Mutex<Option<Box<dyn Child + Send + Sync>>>;

pub struct PtyHost {
    child: Arc<Process>,
    foreground: Foreground,
    writer: sync::SyncSender<Vec<u8>>,
    replay: Arc<Mutex<Replay>>,
}

impl PtyHost {
    /// The callback runs on the reader thread, outside the replay lock.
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
        let host = Self {
            child: Arc::new(Mutex::new(Some(child))),
            foreground: Foreground::new(pair.master, launched),
            writer: tx,
            replay: Arc::new(Mutex::new(Replay {
                size,
                ..Default::default()
            })),
        };
        let replay = host.replay.clone();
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
                        replay.lock().unwrap().exited = true;
                        let _ = shutdown(&child, false);
                        emit(id, PtyEvent::Exited);
                        break;
                    }
                    let bytes = buffer[..len].to_vec();
                    let offset = replay.lock().unwrap().append(&bytes);
                    emit(id, PtyEvent::Output { offset, bytes });
                }
            })?;
        Ok(host)
    }

    /// Queue input without waiting for the program to read it.
    pub fn write(&self, bytes: Vec<u8>) -> Result<(), sync::TrySendError<Vec<u8>>> {
        if self.replay.lock().unwrap().exited {
            return Err(sync::TrySendError::Disconnected(bytes));
        }
        self.writer.try_send(bytes)
    }

    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        let mut replay = self.replay.lock().unwrap();
        self.foreground
            .master
            .resize(size)
            .map_err(io::Error::other)?;
        replay.size = size;
        Ok(())
    }

    pub fn foreground_process(&self) -> Option<String> {
        self.foreground.name()
    }

    /// Start queuing events before taking this snapshot. Skip output with
    /// offset below next_offset and ignore a queued exit if exited is set.
    pub fn snapshot(&self) -> PtySnapshot {
        let replay = self.replay.lock().unwrap();
        PtySnapshot {
            size: replay.size,
            bytes: replay.bytes.iter().copied().collect(),
            next_offset: replay.next_offset,
            exited: replay.exited,
        }
    }

    /// Allow the child to handle hangup before forcing termination on Unix.
    pub fn close(self) -> io::Result<()> {
        shutdown(&self.child, false)
    }

    /// Force termination without the hangup grace period.
    pub fn kill(self) -> io::Result<()> {
        shutdown(&self.child, true)
    }
}

impl Drop for PtyHost {
    fn drop(&mut self) {
        let _ = shutdown(&self.child, false);
    }
}

// EOF and explicit shutdown can race. Only one path may signal and reap.
fn shutdown(process: &Process, force: bool) -> io::Result<()> {
    let mut guard = process.lock().unwrap();
    let Some(child) = guard.as_mut() else {
        return Ok(());
    };
    if child.try_wait()?.is_some() {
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
    let mut child = guard.take().unwrap();
    thread::Builder::new()
        .name("naive-pty-exit".into())
        .spawn(move || child.wait())?;
    Ok(())
}

#[cfg(test)]
mod tests;
