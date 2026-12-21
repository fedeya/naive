//! Local session metadata. SQLite belongs to a single writer outside the UI loop.
use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use sqlx::{
    ConnectOptions, Connection, SqliteConnection, migrate::Migrator, sqlite::SqliteConnectOptions,
};

mod sessions;
#[cfg(test)]
mod tests;

static MIGRATOR: Migrator = sqlx::migrate!();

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
    // An OS lock across transactions prevents two independent clients from
    // replacing each other's drafts. The OS releases it even on a crash.
    _lock: File,
}

impl Store {
    pub async fn open(dir: &Path) -> io::Result<Self> {
        let mut options = fs::DirBuilder::new();
        options.recursive(true);
        let mut file = OpenOptions::new();
        file.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            options.mode(0o700);
            file.mode(0o600);
        }
        options.create(dir)?;
        let lock = file.open(dir.join("naive.lock"))?;
        lock.try_lock().map_err(|err| match err {
            fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "Another instance of Naive is using this database",
            ),
            fs::TryLockError::Error(e) => e,
        })?;
        let path = dir.join("naive.db");
        file.open(&path)?;
        let mut connection = SqliteConnectOptions::new()
            .filename(path)
            .foreign_keys(true)
            .connect()
            .await
            .map_err(io::Error::other)?;
        migrate(&mut connection).await.map_err(io::Error::other)?;
        Ok(Self {
            connection,
            _lock: lock,
        })
    }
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
    tx.commit().await
}
