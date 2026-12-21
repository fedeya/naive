//! Local session metadata. SQLite belongs to a single writer outside the UI loop.
use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use naive_client::{Anchor, ConversationRef, SavedSession, SavedState};
use rusqlite::{Connection, params};

const MIGRATIONS: &[&str] = &[include_str!("001.sql"), include_str!("002.sql")];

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
    connection: Connection,
    // An OS lock across transactions prevents two independent clients from
    // replacing each other's drafts. The OS releases it even on a crash.
    _lock: File,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Self> {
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
        let mut connection = Connection::open(path).map_err(io::Error::other)?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(io::Error::other)?;
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(io::Error::other)?;
        let Some(pending) = MIGRATIONS.get(version as usize..) else {
            return Err(io::Error::other(format!(
                "Unsupported database version · {version}"
            )));
        };
        if !pending.is_empty() {
            let tx = connection.transaction().map_err(io::Error::other)?;
            for sql in pending {
                tx.execute_batch(sql).map_err(io::Error::other)?;
            }
            tx.commit().map_err(io::Error::other)?;
        }
        Ok(Self {
            connection,
            _lock: lock,
        })
    }

    pub fn load(&self) -> rusqlite::Result<SavedState> {
        let mut stmt = self.connection.prepare(
            "SELECT s.id, s.directory, s.draft, s.anchor_turn, s.anchor_item, s.anchor_offset,
                    s.active_conversation_id, c.provider, c.native_id, s.title
             FROM sessions s LEFT JOIN conversations c
               ON c.session_id = s.id AND c.id = s.active_conversation_id ORDER BY s.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut sessions = Vec::new();
        while let Some(row) = rows.next()? {
            // Never silently renumber a session or detach a missing conversation.
            if row.get::<_, usize>(0)? != sessions.len() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let anchor = match row.get(3)? {
                Some(turn) => Some(Anchor {
                    turn,
                    item: row.get(4)?,
                    offset: row.get(5)?,
                }),
                None => None,
            };
            let conversation = match row.get::<_, Option<i64>>(6)? {
                Some(_) => Some(ConversationRef {
                    provider: row.get(7)?,
                    native_id: row.get(8)?,
                }),
                None => None,
            };
            sessions.push(SavedSession {
                directory: decode_path(row.get(1)?)?,
                title: row.get(9)?,
                draft: row.get(2)?,
                anchor,
                conversation,
            });
        }
        self.connection.query_row(
            "SELECT active, previous FROM navigation WHERE singleton = 1",
            [],
            |row| {
                Ok(SavedState {
                    sessions,
                    active: row.get(0)?,
                    previous: row.get(1)?,
                })
            },
        )
    }

    pub fn save(&mut self, before: &SavedState, state: &SavedState) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        for (id, record) in state.sessions.iter().enumerate() {
            if before.sessions.get(id) == Some(record) {
                continue;
            }
            tx.execute(
                "INSERT INTO sessions (id, directory, draft, anchor_turn, anchor_item, anchor_offset, title)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(id) DO UPDATE SET draft=excluded.draft, title=excluded.title,
                   anchor_turn=excluded.anchor_turn, anchor_item=excluded.anchor_item,
                   anchor_offset=excluded.anchor_offset",
                params![
                    id,
                    encode_path(&record.directory)?,
                    record.draft,
                    record.anchor.map(|a| a.turn),
                    record.anchor.map(|a| a.item),
                    record.anchor.map(|a| a.offset),
                    record.title,
                ],
            )?;
            if before
                .sessions
                .get(id)
                .and_then(|s| s.conversation.as_ref())
                == record.conversation.as_ref()
            {
                continue;
            }
            if let Some(reference) = &record.conversation {
                tx.execute(
                    "INSERT INTO conversations(session_id,provider,native_id) VALUES (?1,?2,?3)
                     ON CONFLICT(provider,native_id) DO NOTHING",
                    params![id, reference.provider, reference.native_id],
                )?;
                // The composite FK rejects a reference owned by another session.
                tx.execute(
                    "UPDATE sessions SET active_conversation_id =
                     (SELECT id FROM conversations WHERE provider=?2 AND native_id=?3) WHERE id=?1",
                    params![id, reference.provider, reference.native_id],
                )?;
            } else {
                tx.execute(
                    "UPDATE sessions SET active_conversation_id=NULL WHERE id=?1",
                    [id],
                )?;
            }
        }
        tx.execute(
            "UPDATE navigation SET active=?1,previous=?2 WHERE singleton=1",
            params![state.active, state.previous],
        )?;
        tx.commit()
    }
}

// On Unix, a project can be opened even if its path contains non-UTF-8 bytes.
fn encode_path(path: &Path) -> rusqlite::Result<&[u8]> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    path.to_str()
        .map(str::as_bytes)
        .ok_or(rusqlite::Error::InvalidPath(path.into()))
}
fn decode_path(bytes: Vec<u8>) -> rusqlite::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        Ok(OsString::from_vec(bytes).into())
    }
    #[cfg(not(unix))]
    String::from_utf8(bytes)
        .map(PathBuf::from)
        .map_err(|_| rusqlite::Error::InvalidQuery)
}

#[cfg(test)]
mod tests;
