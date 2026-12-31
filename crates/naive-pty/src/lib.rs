//! One local process per host. The owner routes ordered events to clients
//! and keeps the host alive independently of those clients.
mod foreground;

use std::{
    env,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc as sync},
    thread,
    time::{Duration, Instant},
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

const MAX_PENDING_RESIZES: usize = 256;

struct Stream {
    size: PtySize,
    next_seq: u64,
    pending_resizes: usize,
    eof: bool,
}

impl Stream {
    fn sequence(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }
}

struct Process {
    child: Box<dyn Child + Send + Sync>,
    status: sync::Sender<portable_pty::ExitStatus>,
    deadline: Option<Instant>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

pub struct PtyHost {
    child: Arc<SharedProcess>,
    foreground: Mutex<Foreground>,
    writer: sync::SyncSender<Vec<u8>>,
    stream: Arc<Mutex<Stream>>,
    events: sync::SyncSender<PtyEvent>,
}

impl PtyHost {
    /// The callback runs serially on a dedicated thread, outside the stream lock.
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

        let (tx, rx) = sync::sync_channel::<Vec<u8>>(256);
        let (status, exit) = sync::channel();
        let (events, pending) = sync::sync_channel(MAX_PENDING_RESIZES + 1);
        let (delivered, ack) = sync::sync_channel(0);
        let host = Self {
            child: Arc::new(Mutex::new(Some(Process {
                child,
                status,
                deadline: None,
            }))),
            foreground: Mutex::new(Foreground::new(pair.master, launched)),
            writer: tx,
            stream: Arc::new(Mutex::new(Stream {
                size,
                next_seq: 0,
                pending_resizes: 0,
                eof: false,
            })),
            events: events.clone(),
        };
        let stream = host.stream.clone();
        thread::Builder::new()
            .name("naive-pty-events".into())
            .spawn(move || {
                for event in pending {
                    match event {
                        PtyEvent::Resized { .. } => {
                            lock(&stream).pending_resizes -= 1;
                            emit(id, event);
                        }
                        PtyEvent::Output { .. } => {
                            emit(id, event);
                            if delivered.send(()).is_err() {
                                break;
                            }
                        }
                        PtyEvent::Exited { .. } => {
                            emit(id, event);
                            break;
                        }
                    }
                }
            })?;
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
        let keep_input_open = host.writer.clone();
        thread::Builder::new()
            .name("naive-pty-output".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                let mut offset = 0;
                loop {
                    let len = match reader.read(&mut buffer) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => 0,
                        Ok(len) => len,
                    };
                    if len == 0 {
                        lock(&stream).eof = true;
                        finish(&child);
                        let status = exit.recv().ok().map(|status| match status.signal() {
                            Some(signal) => PtyExitStatus::Signal(signal.to_owned()),
                            None => PtyExitStatus::Code(status.exit_code()),
                        });
                        let seq = lock(&stream).sequence();
                        let _ = events.send(PtyEvent::Exited { seq, status });
                        break;
                    }
                    let bytes = buffer[..len].to_vec();
                    {
                        let mut stream = lock(&stream);
                        let seq = stream.sequence();
                        if events
                            .try_send(PtyEvent::Output { seq, offset, bytes })
                            .is_err()
                        {
                            break;
                        }
                    }
                    if ack.recv().is_err() {
                        break;
                    }
                    offset += len as u64;
                }
                drop(keep_input_open);
            })?;
        Ok(host)
    }

    /// Queue input without waiting for the program to read it.
    pub fn write(&self, bytes: Vec<u8>) -> Result<(), sync::TrySendError<Vec<u8>>> {
        if lock(&self.stream).eof {
            return Err(sync::TrySendError::Disconnected(bytes));
        }
        self.writer.try_send(bytes)
    }

    /// Returns WouldBlock if a slow callback has filled the resize queue.
    /// No resize is applied in that case.
    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        let mut stream = lock(&self.stream);
        if stream.eof {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if stream.pending_resizes >= MAX_PENDING_RESIZES {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        lock(&self.foreground)
            .master
            .resize(size)
            .map_err(io::Error::other)?;
        stream.size = size;
        let event = PtyEvent::Resized {
            seq: stream.sequence(),
            size,
        };
        self.events
            .try_send(event)
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        stream.pending_resizes += 1;
        Ok(())
    }

    pub fn size(&self) -> PtySize {
        lock(&self.stream).size
    }

    pub fn foreground_process(&self) -> Option<String> {
        lock(&self.foreground).name()
    }

    /// On Unix, send SIGHUP and allow 200 ms for the child to exit before killing its group.
    pub fn close(&self) -> io::Result<()> {
        let mut guard = lock(&self.child);
        let Some(process) = running(&mut guard) else {
            return Ok(());
        };
        if process.deadline.is_some() {
            return Ok(());
        }
        let child = self.child.clone();
        thread::Builder::new()
            .name("naive-pty-hangup".into())
            .spawn(move || finish(&child))?;
        process.hangup()
    }

    /// Force termination without the hangup grace period.
    pub fn kill(&self) -> io::Result<()> {
        force(&self.child)
    }
}

impl Drop for PtyHost {
    fn drop(&mut self) {
        finish(&self.child);
    }
}

type SharedProcess = Mutex<Option<Process>>;

impl Process {
    fn wait(mut self) {
        if let Ok(status) = self.child.wait() {
            let _ = self.status.send(status);
        }
    }

    fn hangup(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.deadline = Some(Instant::now() + Duration::from_millis(200));
            self.child.clone_killer().kill()
        }
        #[cfg(not(unix))]
        {
            self.deadline = Some(Instant::now());
            Ok(())
        }
    }
}

fn running(guard: &mut Option<Process>) -> Option<&mut Process> {
    let process = guard.as_mut()?;
    if let Ok(Some(status)) = process.child.try_wait() {
        let _ = process.status.send(status);
        *guard = None;
        return None;
    }
    guard.as_mut()
}

fn finish(child: &SharedProcess) {
    loop {
        let mut guard = lock(child);
        let Some(process) = running(&mut guard) else {
            return;
        };
        if process.deadline.is_none() {
            let _ = process.hangup();
        }
        let remaining = process
            .deadline
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(Instant::now());
        drop(guard);
        if remaining.is_zero() {
            let _ = force(child);
            return;
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
    }
}

fn force(child: &SharedProcess) -> io::Result<()> {
    #[cfg(unix)]
    let signal = |process: &mut Process| kill_group(process, rustix::process::kill_process_group);
    #[cfg(not(unix))]
    let signal = |process: &mut Process| process.child.kill();
    terminate(child, signal)
}

#[cfg(unix)]
fn kill_group(
    process: &mut Process,
    signal: impl FnOnce(rustix::process::Pid, rustix::process::Signal) -> rustix::io::Result<()>,
) -> io::Result<()> {
    use rustix::process::{Pid, Signal, kill_process};
    let pid = process
        .child
        .process_id()
        .and_then(|id| Pid::from_raw(id as i32))
        .ok_or_else(|| io::Error::other("Missing PTY process ID"))?;
    if signal(pid, Signal::KILL).is_err() && process.child.try_wait()?.is_none() {
        kill_process(pid, Signal::KILL)?;
    }
    Ok(())
}

fn terminate(
    child: &SharedProcess,
    signal: impl FnOnce(&mut Process) -> io::Result<()>,
) -> io::Result<()> {
    let mut guard = lock(child);
    let Some(process) = running(&mut guard) else {
        return Ok(());
    };
    let result = signal(process);
    let Some(process) = guard.take() else {
        return result;
    };
    thread::Builder::new()
        .name("naive-pty-exit".into())
        .spawn(move || process.wait())?;
    result
}

#[cfg(test)]
mod tests;
