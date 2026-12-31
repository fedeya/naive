//! Process-group lifetime, file input and bounded subprocess output.
use std::{
    io::{self, Read},
    path::Path,
    process::Stdio,
    time::Duration,
};

/// The most output to keep in memory for one stream.
pub const LIMIT: usize = 16 << 20;
/// How long a process has to exit after a polite request.
pub const GRACE: Duration = Duration::from_secs(2);

/// The process and its descendants. They end together unless disarmed.
pub struct Group(Option<u32>);

impl Group {
    pub fn new(id: Option<u32>) -> Self {
        Self(id)
    }
    pub fn disarm(&mut self) {
        self.0 = None;
    }

    #[cfg(unix)]
    pub fn pid(&self) -> io::Result<rustix::process::Pid> {
        self.0
            .and_then(|id| i32::try_from(id).ok())
            .and_then(rustix::process::Pid::from_raw)
            .ok_or_else(|| io::Error::other("Missing child PID"))
    }

    #[cfg(unix)]
    pub fn signal(&self, signal: rustix::process::Signal) {
        if let Ok(id) = self.pid() {
            let _ = rustix::process::kill_process_group(id, signal);
        }
    }

    pub fn terminate(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
    }

    pub fn kill(&self) {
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
pub fn capture(
    argv: Vec<String>,
    input: Option<String>,
    deadline: Duration,
) -> io::Result<std::process::Output> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::os::unix::process::CommandExt;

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
