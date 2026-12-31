//! Find, start and stop the background workspace. There is one for each data
//! directory and configuration.
use std::{
    env,
    fs::{self, DirBuilder, File, TryLockError},
    io::{self, Read, Seek, SeekFrom},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use naive_runtime::config::Source;
use tokio::{
    net::{UnixListener, UnixStream},
    time::{Duration, Instant, sleep, timeout},
};

use crate::workspace::wire;
use naive_protocol::{ClientFrame, ClientRequest, DaemonEvent, DaemonReply};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LEGACY_CELL_PROBE: &[u8] = b"\x00\x00\x00\x00\x0d{\"Cell\":null}";

async fn probe_legacy(path: &Path) -> bool {
    let Ok(mut probe) = UnixStream::connect(path).await else {
        return false;
    };
    if probe.write_all(LEGACY_CELL_PROBE).await.is_err() || probe.flush().await.is_err() {
        return false;
    }
    let mut header = [0u8; 5];
    if probe.read_exact(&mut header).await.is_err() || header[0] != 0 {
        return false;
    }
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let Ok(len) = naive_protocol::frame::checked_len(len) else {
        return false;
    };
    let mut payload = Vec::with_capacity(len.min(64 * 1024));
    if probe
        .take(len as u64)
        .read_to_end(&mut payload)
        .await
        .is_err()
        || payload.len() != len
    {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(&payload)
        .ok()
        .and_then(|value| {
            value
                .get("Refused")
                .and_then(serde_json::Value::as_str)
                .map(|_| ())
        })
        .is_some()
}

pub fn incompatible() -> io::Error {
    io::Error::other(
        "A different version of Naive may be running. Run `naive stop` with the previous executable and try again",
    )
}
pub async fn handshake(
    stream: &mut UnixStream,
    frame: &ClientFrame,
) -> io::Result<Result<DaemonReply, String>> {
    let path = stream.peer_addr()?.as_pathname().map(Path::to_owned);
    exchange(stream, frame, Endpoint::Local(path)).await
}
pub enum Endpoint {
    Local(Option<PathBuf>),
    Remote,
}

pub async fn exchange(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    frame: &ClientFrame,
    endpoint: Endpoint,
) -> io::Result<Result<DaemonReply, String>> {
    let remote = matches!(endpoint, Endpoint::Remote);
    stream
        .write_all(&wire::encode(frame, &[])?)
        .await
        .map_err(|error| if remote { error } else { incompatible() })?;
    let legacy = async {
        sleep(Duration::from_millis(250)).await;
        if let Endpoint::Local(Some(path)) = endpoint
            && probe_legacy(&path).await
        {
            return;
        }
        std::future::pending().await
    };
    tokio::select! {
        _=legacy=>Err(incompatible()),
        result=timeout(START,wire::read(stream))=>match result? {
            Ok(DaemonEvent::Reply{id:0,result})=>Ok(result),
            Err(error) if remote && error.kind() != io::ErrorKind::InvalidData => Err(error),
            _=>Err(incompatible()),
        }
    }
}

const START: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_millis(20);

struct Paths {
    socket: PathBuf,
    lock: PathBuf,
    log: PathBuf,
}

impl Paths {
    /// `data` must exist, so a symlink cannot change the result later.
    fn new(data: &Path, source: &Source) -> io::Result<Self> {
        let data = data.canonicalize()?;
        let config = match source {
            Source::Bundled => PathBuf::new(),
            Source::Default(path) => path.clone(),
            Source::Explicit(path) => absolute(path)?,
        };
        let name = [data.as_os_str(), config.as_os_str()]
            .iter()
            .flat_map(|part| part.as_bytes().iter().chain(&[0]))
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let run = run_dir();
        Ok(Self {
            socket: run.join(format!("{name:016x}.sock")),
            lock: data.join(format!("server-{name:016x}.lock")),
            log: data.join(format!("server-{name:016x}.log")),
        })
    }
}

pub(crate) fn run_dir() -> PathBuf {
    PathBuf::from(format!("/tmp/naive-{}", rustix::process::getuid().as_raw()))
}

fn absolute(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize().or_else(|_| std::path::absolute(path))
}

/// Refuse a directory that someone else could have prepared in /tmp.
pub(crate) fn private_run_dir(dir: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let info = fs::symlink_metadata(dir)?;
    let owner = rustix::process::getuid().as_raw();
    if info.is_dir() && info.uid() == owner && info.mode() & 0o077 == 0 {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{} must be a directory that only you can access",
        dir.display()
    )))
}

/// Held by the only server for these paths.
pub struct Lock {
    _file: File,
    socket: PathBuf,
}

/// Return None when another server keeps running.
pub async fn lock(data: &Path, source: &Source) -> io::Result<Option<Lock>> {
    naive_store::private_dir(data)?;
    let paths = Paths::new(data, source)?;
    let file = naive_store::private_file(&paths.lock)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match file.try_lock() {
            Ok(()) => {
                return Ok(Some(Lock {
                    _file: file,
                    socket: paths.socket,
                }));
            }
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => sleep(RETRY).await,
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

impl Lock {
    /// The start of every socket path for the agents of this workspace.
    pub fn agents(&self) -> PathBuf {
        self.socket.with_extension("")
    }

    pub fn path(&self) -> &Path {
        &self.socket
    }

    pub fn listen(&self) -> io::Result<Listener> {
        private_run_dir(self.socket.parent().expect("socket directory"))?;
        let remote = naive_remote::socket(&self.socket);
        for socket in [&self.socket, &remote] {
            match fs::remove_file(socket) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(Listener {
            remote: UnixListener::bind(remote)?,
            listener: UnixListener::bind(&self.socket)?,
            socket: self.socket.clone(),
        })
    }
}

pub struct Listener {
    listener: UnixListener,
    remote: UnixListener,
    socket: PathBuf,
}

impl Listener {
    pub async fn accept(&self) -> (UnixStream, bool) {
        loop {
            let (result, remote) = tokio::select! {
                s = self.listener.accept() => (s, false),
                s = self.remote.accept() => (s, true),
            };
            match result {
                Ok((stream, _)) => return (stream, remote),
                Err(_) => sleep(Duration::from_millis(100)).await,
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_file(naive_remote::socket(&self.socket));
    }
}

fn spawn(source: &Source, log: &Path, data: Option<&str>) -> io::Result<Child> {
    let mut command = Command::new(env::current_exe()?);
    if let Some(data) = data {
        command.arg(format!("--restart-data={data}"));
    }
    match source {
        Source::Bundled => {
            command.arg("--clean");
        }
        Source::Default(_) => {}
        Source::Explicit(path) => {
            command.arg("--config").arg(absolute(path)?);
        }
    }
    command
        .arg("server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::options().append(true).open(log)?)
        .spawn()
}

/// Attach to the workspace and return its farewell.
pub async fn attach(source: &Source, restart: Option<&str>) -> io::Result<naive_tui::Farewell> {
    let data = crate::prepare_workspace_data_dir(source)?;
    naive_store::private_dir(&data)?;
    let paths = Paths::new(&data, source)?;
    let deadline = Instant::now() + START;
    let mut server: Option<(Child, u64)> = None;
    loop {
        if let Ok(stream) = UnixStream::connect(&paths.socket).await
            && let Some(farewell) = crate::workspace::client::attach(
                stream,
                || source.load_as(naive_runtime::Role::Client),
                restart,
                Some(paths.socket.clone()),
            )
            .await?
        {
            return Ok(farewell);
        }
        let exited = match &mut server {
            Some((child, _)) => child.try_wait()?,
            None => None,
        };
        match (&server, exited) {
            (Some((_, start)), Some(status)) if !status.success() => {
                let mut log = File::open(&paths.log)?;
                log.seek(SeekFrom::Start(*start))?;
                let mut reason = String::new();
                log.read_to_string(&mut reason)?;
                let reason = reason.trim().trim_start_matches("naive: ");
                return Err(io::Error::other(if reason.is_empty() {
                    format!("The background workspace failed · {status}")
                } else {
                    reason.to_owned()
                }));
            }
            (None, _) | (_, Some(_)) => {
                let log = naive_store::private_file(&paths.log)?;
                server = Some((spawn(source, &paths.log, restart)?, log.metadata()?.len()));
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "The background workspace did not start · {}",
                    paths.log.display()
                ),
            ));
        }
        sleep(RETRY).await;
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn stop(source: &Source, force: bool) -> io::Result<&'static str> {
    const NOTHING: &str = "Naive is not running";
    let data = crate::workspace_data_dir(source)?;
    if !data.exists() {
        return Ok(NOTHING);
    }
    let paths = Paths::new(&data, source)?;
    let running = if let Ok(mut stream) = UnixStream::connect(&paths.socket).await {
        handshake(
            &mut stream,
            &ClientFrame::Request {
                id: 0,
                request: ClientRequest::Stop { force },
            },
        )
        .await?
        .map_err(io::Error::other)?;
        if !force {
            return Ok("Naive stopped");
        }
        true
    } else {
        false
    };
    private_run_dir(paths.socket.parent().expect("socket directory"))?;
    let Some(lock) = lock(&data, source).await? else {
        return Err(io::Error::other("Another workspace owns these agents"));
    };
    let agents = crate::agents::stop(&lock.agents(), force).await?;
    Ok(if running || agents {
        "Naive stopped"
    } else {
        NOTHING
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[tokio::test]
    async fn a_remote_drop_during_hello_is_not_a_version_mismatch() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        server.shutdown().await.unwrap();
        let hello = ClientFrame::Request {
            id: 0,
            request: ClientRequest::Hello(naive_protocol::VERSION),
        };
        let error = exchange(&mut client, &hello, Endpoint::Remote)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    async fn send_legacy_refusal(stream: &mut UnixStream, reason: &str) {
        let body = serde_json::to_vec(&serde_json::json!({ "Refused": reason })).unwrap();
        let mut frame = Vec::with_capacity(5 + body.len());
        frame.push(0);
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(&body);
        stream.write_all(&frame).await.unwrap();
        stream.flush().await.unwrap();
    }

    #[tokio::test]
    async fn legacy_reader_waiting_for_a_fifth_header_byte_is_identified_promptly() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("old.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let mut client = UnixStream::connect(socket).await.unwrap();
        let (_old, _) = listener.accept().await.unwrap();
        let task = tokio::spawn(async move {
            let (mut probe, _) = listener.accept().await.unwrap();
            let mut received = vec![0; LEGACY_CELL_PROBE.len()];
            probe.read_exact(&mut received).await.unwrap();
            assert_eq!(received, LEGACY_CELL_PROBE);
            send_legacy_refusal(&mut probe, "old").await;
        });
        let hello = ClientFrame::Request {
            id: 0,
            request: ClientRequest::Hello(naive_protocol::VERSION),
        };
        let error = timeout(Duration::from_secs(2), handshake(&mut client, &hello))
            .await
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("naive stop"));
        task.await.unwrap();
    }

    #[tokio::test]
    async fn legacy_refusal_and_disconnect_explain_how_to_upgrade() {
        for request in [
            ClientRequest::Hello(naive_protocol::VERSION),
            ClientRequest::Stop { force: false },
        ] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let task = tokio::spawn(async move {
                let frame = wire::read::<ClientFrame>(&mut server).await.unwrap();
                if matches!(
                    frame,
                    ClientFrame::Request {
                        request: ClientRequest::Hello(_),
                        ..
                    }
                ) {
                    send_legacy_refusal(&mut server, "old").await;
                }
            });
            let error = handshake(&mut client, &ClientFrame::Request { id: 0, request })
                .await
                .unwrap_err();
            assert!(error.to_string().contains("naive stop"));
            task.await.unwrap();
        }
    }

    #[tokio::test]
    async fn one_server_owns_each_configuration_and_replaces_a_stale_socket() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let first = lock(&data, &Source::Bundled).await.unwrap().unwrap();
        let socket = first.socket.clone();
        let other = Source::Explicit(tmp.path().join("init.lua"));
        assert_ne!(lock(&data, &other).await.unwrap().unwrap().socket, socket);

        private_run_dir(socket.parent().unwrap()).unwrap();
        drop(UnixListener::bind(&socket).unwrap());
        let closed = async {
            while UnixStream::connect(&socket).await.is_ok() {
                sleep(RETRY).await;
            }
        };
        timeout(START, closed).await.unwrap();
        let listener = first.listen().unwrap();
        let (client, _) = tokio::join!(UnixStream::connect(&socket), listener.accept());
        client.unwrap();

        let rival = lock(&data, &Source::Bundled);
        assert!(timeout(Duration::from_millis(100), rival).await.is_err());
        drop(listener);
        assert!(!socket.exists());

        let still_held = lock(&data, &Source::Bundled);
        assert!(
            timeout(Duration::from_millis(100), still_held)
                .await
                .is_err()
        );
        drop(first);
        let reacquired = lock(&data, &Source::Bundled).await.unwrap();
        assert!(reacquired.is_some());
    }

    #[test]
    fn paths_identify_the_same_workspace_from_any_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let link = tmp.path().join("link");
        let data = tmp.path().join("data");
        fs::create_dir(&data).unwrap();
        symlink(&data, &link).unwrap();
        fs::write(data.join("init.lua"), "").unwrap();
        let paths = |data: &Path, config: PathBuf| {
            Paths::new(data, &Source::Explicit(config)).unwrap().socket
        };
        let socket = paths(&data, data.join("init.lua"));
        assert_eq!(paths(&link, link.join("../data/init.lua")), socket);
        assert!(socket.as_os_str().len() < 100);
    }

    #[test]
    fn a_shared_run_directory_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        private_run_dir(&dir).unwrap();
        private_run_dir(&dir).unwrap();
        symlink(&dir, tmp.path().join("link")).unwrap();
        assert!(private_run_dir(&tmp.path().join("link")).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_run_dir(&dir).is_err());
    }
}
