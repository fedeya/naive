//! Local session metadata and conversation history. One workspace owns each
//! data directory exclusively while read-only snapshots can still inspect it.
use std::{
    collections::HashMap,
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use naive_client::Uuid;
use sqlx::{
    ConnectOptions, Connection, SqliteConnection, migrate::Migrator, sqlite::SqliteConnectOptions,
};

use tokio::time::{Duration, Instant, sleep};

mod blobs;
mod history;
pub use history::*;
mod locks;
mod sessions;
pub use locks::{Locks, TurnReservation, reserve_turn};
#[cfg(test)]
mod tests;

pub use sessions::read_sessions;

static MIGRATOR: Migrator = sqlx::migrate!();
const LOCK_TIMEOUT: Duration = Duration::from_millis(500);

pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("NAIVE_DATA_DIR").filter(|p| !p.is_empty()) {
        return Ok(path.into());
    }
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/share")))
        .map(|root| root.join("naive"))
        .ok_or_else(|| io::Error::other("Set NAIVE_DATA_DIR to save sessions"))
}

pub struct Store {
    connection: SqliteConnection,
    search: SearchReader,
    blobs: PathBuf,
    media: Option<Media>,
    locks: Locks,
    keys: HashMap<Uuid, i64>,
    _lock: File,
}

/// Create a directory that only this user can read.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    let mut options = fs::DirBuilder::new();
    options.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
    options.create(dir)
}

/// Open or create a file that only this user can read.
pub fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Return false when another process holds a conflicting lock.
fn granted(result: Result<(), TryLockError>) -> io::Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

impl Store {
    pub async fn open(dir: &Path) -> io::Result<Self> {
        private_dir(dir)?;
        let lock = private_file(&dir.join("naive.lock"))?;
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            if granted(lock.try_lock())? {
                break;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Another Naive workspace is using this data directory · run `naive stop` or set NAIVE_DATA_DIR",
                ));
            }
            sleep(Duration::from_millis(25)).await;
        }
        let path = dir.join("naive.db");
        private_file(&path)?;
        let mut connection = connect(&path).await?;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
            .fetch_one(&mut connection)
            .await
            .map_err(io::Error::other)?;
        if mode != "wal" {
            return Err(io::Error::other("SQLite could not enable WAL mode"));
        }
        migrate(&mut connection).await.map_err(io::Error::other)?;
        Ok(Self {
            connection,
            search: SearchReader::new(&path),
            locks: Locks::new(dir)?,
            keys: HashMap::new(),
            blobs: dir.join("blobs"),
            media: None,
            _lock: lock,
        })
    }

    pub fn locks(&self) -> Locks {
        self.locks.clone()
    }
}

async fn connect(path: &Path) -> io::Result<SqliteConnection> {
    use sqlx::sqlite::SqliteSynchronous;
    SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .connect()
        .await
        .map_err(io::Error::other)
}

async fn migrate(connection: &mut SqliteConnection) -> sqlx::Result<()> {
    let mut tx = connection.begin().await?;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *tx)
        .await?;
    if version != 0 && !MIGRATOR.version_exists(version) {
        return Err(sqlx::Error::InvalidArgument(format!(
            "Unsupported database version · {version}"
        )));
    }

    if matches!(version, 1 | 2) {
        let tracked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='_sqlx_migrations')",
        )
        .fetch_one(&mut *tx)
        .await?;
        if !tracked {
            MIGRATOR.skip(&mut *tx, Some(version)).await?;
        }
    }
    MIGRATOR.run(&mut *tx).await?;
    if version < 13 {
        let ids: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM sessions WHERE uuid IS NULL ORDER BY id")
                .fetch_all(&mut *tx)
                .await?;
        for id in ids {
            sqlx::query("UPDATE sessions SET uuid=?1 WHERE id=?2")
                .bind(naive_client::Uuid::now_v7())
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("ALTER TABLE sessions ALTER COLUMN uuid SET NOT NULL")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}
