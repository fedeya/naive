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

use crate::protocol::{self, Control, Reply, Request};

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
        // FNV-1a. The name must not change between builds, unlike std's hasher.
        let name = [data.as_os_str(), config.as_os_str()]
            .iter()
            .flat_map(|part| part.as_bytes().iter().chain(&[0]))
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            });
        // sockaddr_un is too short for an arbitrary data directory.
        let run = format!("/tmp/naive-{}", rustix::process::getuid().as_raw());
        Ok(Self {
            socket: Path::new(&run).join(format!("{name:016x}.sock")),
            lock: data.join(format!("server-{name:016x}.lock")),
            log: data.join(format!("server-{name:016x}.log")),
        })
    }
}

fn absolute(path: &Path) -> io::Result<PathBuf> {
    // The server reports a missing file, after looking for it in the same place.
    path.canonicalize().or_else(|_| std::path::absolute(path))
}

/// Refuse a directory that someone else could have prepared in /tmp.
fn private_run_dir(dir: &Path) -> io::Result<()> {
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
    file: File,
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
                    file,
                    socket: paths.socket,
                }));
            }
            // The previous server may still be saving.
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

    pub fn listen(self) -> io::Result<Listener> {
        private_run_dir(self.socket.parent().expect("socket directory"))?;
        // The lock proves that nobody listens on a socket left by a crash.
        match fs::remove_file(&self.socket) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(Listener {
            listener: UnixListener::bind(&self.socket)?,
            socket: self.socket,
            lock: Some(self.file),
        })
    }
}

pub struct Listener {
    listener: UnixListener,
    socket: PathBuf,
    lock: Option<File>,
}

impl Listener {
    pub async fn accept(&self) -> UnixStream {
        loop {
            match self.listener.accept().await {
                Ok((stream, _)) => return stream,
                // Usually a temporary lack of file descriptors.
                Err(_) => sleep(Duration::from_millis(100)).await,
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
        // Agents and pending writes still need to finish. The next server waits
        // for this process to exit.
        std::mem::forget(self.lock.take());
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
    let data = naive_store::data_dir()?;
    naive_store::private_dir(&data)?;
    let paths = Paths::new(&data, source)?;
    let deadline = Instant::now() + START;
    let mut server: Option<(Child, u64)> = None;
    loop {
        if let Ok(stream) = UnixStream::connect(&paths.socket).await
            && let Some(farewell) = crate::attach::attach(stream).await?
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
    let data = naive_store::data_dir()?;
    if !data.exists() {
        return Ok(NOTHING);
    }
    let paths = Paths::new(&data, source)?;
    let running = if let Ok(mut stream) = UnixStream::connect(&paths.socket).await {
        protocol::send(&mut stream, &Request::Stop { force }).await?;
        if let Some(Reply::Control(Control::Refused(reason))) =
            timeout(Duration::from_secs(5), protocol::reply(&mut stream)).await??
        {
            return Err(io::Error::other(reason));
        }
        if !force {
            return Ok("Naive stopped");
        }
        true
    } else {
        false
    };
    // A crashed workspace, or one that skipped an unresponsive host, may
    // leave processes behind. Never race the next workspace to their sockets.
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
    async fn one_server_owns_each_configuration_and_replaces_a_stale_socket() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let first = lock(&data, &Source::Bundled).await.unwrap().unwrap();
        let socket = first.socket.clone();
        let other = Source::Explicit(tmp.path().join("init.lua"));
        assert_ne!(lock(&data, &other).await.unwrap().unwrap().socket, socket);

        // A crash leaves the file behind. Only the lock proves it is unused.
        private_run_dir(socket.parent().unwrap()).unwrap();
        drop(UnixListener::bind(&socket).unwrap());
        // Other tests start processes. Between fork and exec they hold a copy.
        let closed = async {
            while UnixStream::connect(&socket).await.is_ok() {
                sleep(RETRY).await;
            }
        };
        timeout(START, closed).await.unwrap();
        let listener = first.listen().unwrap();
        let (client, _) = tokio::join!(UnixStream::connect(&socket), listener.accept());
        client.unwrap();

        // A late rival waits instead of taking the socket away.
        let rival = lock(&data, &Source::Bundled);
        assert!(timeout(Duration::from_millis(100), rival).await.is_err());
        drop(listener);
        assert!(!socket.exists());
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
