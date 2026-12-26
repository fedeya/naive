//! Local session metadata. Each client writes through one connection outside the
//! UI loop, and several clients can share the database.
use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use sqlx::{
    ConnectOptions, Connection, SqliteConnection, migrate::Migrator, sqlite::SqliteConnectOptions,
};

use tokio::time::{Duration, Instant, sleep};

mod locks;
mod sessions;
pub use locks::{Locks, reserve_turn};
#[cfg(test)]
mod tests;

pub use sessions::read_sessions;

static MIGRATOR: Migrator = sqlx::migrate!();
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);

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
    locks: Locks,
    // SQLite changes this number after another connection commits.
    data_version: i64,
    // Every client shares this lock. A migration needs it exclusively, so the
    // schema never changes under a running client.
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
        let path = dir.join("naive.db");
        private_file(&path)?;
        let latest = MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0);
        let deadline = Instant::now() + LOCK_TIMEOUT;
        let connection = loop {
            if granted(lock.try_lock_shared())? {
                let mut connection = connect(&path).await?;
                // Switching to WAL needs an exclusive SQLite lock. Two readers
                // attempting that upgrade on first open can both block it.
                let (version, mode): (i64, String) = sqlx::query_as(
                    "SELECT user_version, journal_mode FROM pragma_user_version, pragma_journal_mode",
                )
                    .fetch_one(&mut connection)
                    .await
                    .map_err(io::Error::other)?;
                if version >= latest && mode == "wal" {
                    // Nothing to apply. This verifies the version and checksums.
                    migrate(&mut connection).await.map_err(io::Error::other)?;
                    break connection;
                }
                connection.close().await.map_err(io::Error::other)?;
                lock.unlock()?;
            }
            if granted(lock.try_lock())? {
                let mut connection = connect(&path).await?;
                let mode: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
                    .fetch_one(&mut connection)
                    .await
                    .map_err(io::Error::other)?;
                if mode != "wal" {
                    return Err(io::Error::other("SQLite could not enable WAL mode"));
                }
                migrate(&mut connection).await.map_err(io::Error::other)?;
                connection.close().await.map_err(io::Error::other)?;
                lock.unlock()?;
                continue;
            }
            // Another client may be migrating a new database right now.
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "A different version of Naive is using this database. Close it and try again",
                ));
            }
            sleep(Duration::from_millis(25)).await;
        };
        Ok(Self {
            connection,
            locks: Locks::new(dir)?,
            data_version: 0,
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

    // Older releases tracked only user_version. Adopt their schema once, without
    // replaying DDL or filling gaps in an existing SQLx migration history.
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
