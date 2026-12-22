use std::path::{Path, PathBuf};

use naive_client::{Anchor, ConversationRef, SavedSession, SavedState, SessionLocks, Stage};
use sqlx::{Connection, SqliteConnection};

use super::Store;

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: i64,
    directory: Vec<u8>,
    project: Option<Vec<u8>>,
    pending: bool,
    title: Option<String>,
    draft: String,
    anchor_turn: Option<i64>,
    anchor_item: Option<i64>,
    anchor_offset: Option<i64>,
    anchor_item_id: Option<String>,
    active_conversation_id: Option<i64>,
    provider: Option<String>,
    native_id: Option<String>,
    activity: i64,
    updated_at: i64,
    options: String,
    backend: Option<String>,
    stage: Option<String>,
    staged_at: i64,
    deleted: bool,
}

impl SessionRow {
    fn into_session(self) -> sqlx::Result<SavedSession> {
        let anchor = match (self.anchor_turn, self.anchor_item, self.anchor_offset) {
            (None, None, None) => None,
            (Some(turn), Some(item), Some(offset)) => Some(Anchor {
                turn: index(turn)?,
                item: index(item)?,
                offset: index(offset)?,
            }),
            _ => return Err(sqlx::Error::Decode("Incomplete reading anchor".into())),
        };
        let conversation = match (self.active_conversation_id, self.provider, self.native_id) {
            (None, None, None) => None,
            (Some(_), Some(provider), Some(native_id)) => Some(ConversationRef {
                provider,
                native_id,
            }),
            _ => return Err(sqlx::Error::Decode("Missing active conversation".into())),
        };
        Ok(SavedSession {
            directory: decode_path(self.directory)?,
            project: self.project.map(decode_path).transpose()?,
            pending: self.pending,
            title: self.title,
            draft: self.draft,
            anchor,
            anchor_item_id: self.anchor_item_id,
            conversation,
            activity: index(self.activity)?,
            updated_at: self.updated_at,
            options: serde_json::from_str(&self.options)
                .map_err(|e| sqlx::Error::Decode(e.into()))?,
            backend: self.backend,
            stage: self.stage.map(|name| Stage {
                name,
                since: self.staged_at,
            }),
            deleted: self.deleted,
        })
    }
}

impl Store {
    pub async fn load(&mut self) -> sqlx::Result<SavedState> {
        self.data_version = self.version().await?;
        let (keys, sessions): (Vec<_>, _) = self.sessions().await?.into_iter().unzip();
        let (active, previous): (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT active, previous FROM navigation WHERE singleton = 1")
                .fetch_one(&mut self.connection)
                .await?;
        // A client that started later may have added the active session.
        let index = |key: Option<i64>| keys.iter().position(|k| Some(*k) == key);
        let state = SavedState {
            active: index(active),
            previous: index(previous),
            sessions,
        };
        self.locks.reset(keys.into_iter().map(Some).collect());
        Ok(state)
    }

    /// Read every session again if another client has committed since the last call.
    pub async fn poll(&mut self) -> sqlx::Result<Option<Vec<(i64, SavedSession)>>> {
        let version = self.version().await?;
        if version == self.data_version {
            return Ok(None);
        }
        self.data_version = version;
        self.sessions().await.map(Some)
    }

    async fn version(&mut self) -> sqlx::Result<i64> {
        sqlx::query_scalar("PRAGMA data_version")
            .fetch_one(&mut self.connection)
            .await
    }

    async fn sessions(&mut self) -> sqlx::Result<Vec<(i64, SavedSession)>> {
        sqlx::query_as::<_, SessionRow>(
            "SELECT s.id, s.directory, s.project, s.pending, s.draft, s.anchor_turn, s.anchor_item, s.anchor_offset, s.anchor_item_id,
                    s.active_conversation_id, c.provider, c.native_id, s.title, s.activity, s.updated_at, s.options, s.backend,
                    s.stage, s.staged_at, s.deleted
             FROM sessions s LEFT JOIN conversations c
               ON c.session_id = s.id AND c.id = s.active_conversation_id ORDER BY s.id",
        )
        .fetch_all(&mut self.connection)
        .await?
        .into_iter()
        .map(|row| Ok((row.id, row.into_session()?)))
        .collect()
    }

    /// Write what this client changed between two snapshots. Other clients own
    /// the rest of the database, including sessions this client only displays.
    pub async fn save(&mut self, before: &SavedState, state: &SavedState) -> sqlx::Result<()> {
        // Take the write lock first. Upgrading a read can fail without waiting.
        let mut tx = self.connection.begin_with("BEGIN IMMEDIATE").await?;
        let mut keys = Vec::with_capacity(state.sessions.len());
        let mut created = Vec::new();
        for (index, record) in state.sessions.iter().enumerate() {
            let old = before.sessions.get(index);
            if record.deleted {
                let key = self.locks.key(index);
                if let Some(id) = key
                    && self.locks.owned(index)
                    && old.is_none_or(|o| !o.deleted)
                {
                    delete(&mut tx, id).await?;
                }
                keys.push(key);
                continue;
            }
            let id = match self.locks.key(index) {
                Some(id) => id,
                None => {
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO sessions (id, directory, project, draft)
                         SELECT COALESCE(MAX(id) + 1, 0), ?1, ?2, '' FROM sessions RETURNING id",
                    )
                    .bind(encode_path(&record.directory)?)
                    .bind(record.project.as_deref().map(encode_path).transpose()?)
                    .fetch_one(&mut *tx)
                    .await?;
                    // Lock the row before another client can see it.
                    if !self.locks.acquire_key(id).map_err(sqlx::Error::Io)? {
                        return Err(sqlx::Error::Protocol(
                            "New session is already locked".into(),
                        ));
                    }
                    created.push((index, id));
                    id
                }
            };
            keys.push(Some(id));
            if old == Some(record) {
                continue;
            }
            let new = created.last().is_some_and(|(i, _)| *i == index);
            if self.locks.owned(index) {
                // The first save already has the directory of most sessions.
                let place = |s: &SavedSession| (s.directory.clone(), s.project.clone(), s.pending);
                if old.map_or(record.pending, |o| place(o) != place(record)) {
                    sqlx::query(
                        "UPDATE sessions SET directory=?2, project=?3, pending=?4 WHERE id=?1",
                    )
                    .bind(id)
                    .bind(encode_path(&record.directory)?)
                    .bind(record.project.as_deref().map(encode_path).transpose()?)
                    .bind(record.pending)
                    .execute(&mut *tx)
                    .await?;
                }
                if old.is_none_or(|o| {
                    o.updated_at != record.updated_at
                        || o.activity != record.activity
                        || o.draft != record.draft
                        || o.title != record.title
                        || o.options != record.options
                        || o.backend != record.backend
                        || o.stage != record.stage
                }) {
                    let options = serde_json::to_string(&record.options)
                        .map_err(|e| sqlx::Error::Encode(e.into()))?;
                    sqlx::query(
                        "UPDATE sessions SET draft=?2, title=?3, activity=?4, options=?5, backend=?6, updated_at=?7,
                           stage=?8, staged_at=?9 WHERE id=?1",
                    )
                        .bind(id)
                        .bind(&record.draft)
                        .bind(&record.title)
                        .bind(integer(record.activity)?)
                        .bind(options)
                        .bind(&record.backend)
                        .bind(record.updated_at)
                        .bind(record.stage.as_ref().map(|s| &s.name))
                        .bind(record.stage.as_ref().map_or(0, |s| s.since))
                        .execute(&mut *tx)
                        .await?;
                }
                let reference = record.conversation.as_ref();
                if old.and_then(|s| s.conversation.as_ref()) != reference {
                    set_conversation(&mut tx, id, reference).await?;
                }
            } else if record.title.is_some() {
                // Loading old history can fill in a missing title without owning it.
                sqlx::query(
                    "UPDATE sessions SET title=?2 WHERE id=?1 AND title IS NULL AND NOT deleted",
                )
                .bind(id)
                .bind(&record.title)
                .execute(&mut *tx)
                .await?;
            }
            // Reading does not take ownership. The last window to scroll wins.
            if new
                || old.is_some_and(|o| {
                    (o.anchor, &o.anchor_item_id) != (record.anchor, &record.anchor_item_id)
                })
            {
                sqlx::query(
                    "UPDATE sessions SET anchor_turn=?2, anchor_item=?3, anchor_offset=?4,
                       anchor_item_id=?5 WHERE id=?1",
                )
                .bind(id)
                .bind(record.anchor.map(|a| integer(a.turn)).transpose()?)
                .bind(record.anchor.map(|a| integer(a.item)).transpose()?)
                .bind(record.anchor.map(|a| integer(a.offset)).transpose()?)
                .bind(&record.anchor_item_id)
                .execute(&mut *tx)
                .await?;
            }
        }
        if (before.active, before.previous) != (state.active, state.previous) {
            sqlx::query("UPDATE navigation SET active=?1, previous=?2 WHERE singleton=1")
                .bind(state.active.and_then(|i| keys[i]))
                .bind(state.previous.and_then(|i| keys[i]))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        for (index, id) in created {
            self.locks.bind(index, id);
        }
        Ok(())
    }
}

/// Leave an empty row, so that no other session takes this ID.
async fn delete(connection: &mut SqliteConnection, id: i64) -> sqlx::Result<()> {
    for statement in [
        "UPDATE navigation SET active = NULLIF(active, ?1), previous = NULLIF(previous, ?1)",
        "UPDATE sessions SET deleted=1, directory=x'', project=NULL, pending=0, title=NULL,
           draft='', active_conversation_id=NULL, anchor_turn=NULL, anchor_item=NULL,
           anchor_offset=NULL, anchor_item_id=NULL, activity=0, updated_at=0, options='{}',
           backend=NULL, stage=NULL, staged_at=0 WHERE id=?1",
        "DELETE FROM conversations WHERE session_id=?1",
    ] {
        sqlx::query(statement)
            .bind(id)
            .execute(&mut *connection)
            .await?;
    }
    Ok(())
}

async fn set_conversation(
    connection: &mut SqliteConnection,
    id: i64,
    reference: Option<&ConversationRef>,
) -> sqlx::Result<()> {
    if let Some(reference) = reference {
        sqlx::query(
            "INSERT INTO conversations(session_id, provider, native_id) VALUES (?1,?2,?3)
             ON CONFLICT(provider, native_id) DO NOTHING",
        )
        .bind(id)
        .bind(&reference.provider)
        .bind(&reference.native_id)
        .execute(&mut *connection)
        .await?;
    }
    // A missing reference clears the link. The composite FK rejects a link
    // owned by another session.
    sqlx::query(
        "UPDATE sessions SET active_conversation_id =
         (SELECT id FROM conversations WHERE provider=?2 AND native_id=?3) WHERE id=?1",
    )
    .bind(id)
    .bind(reference.map(|r| &r.provider))
    .bind(reference.map(|r| &r.native_id))
    .execute(connection)
    .await?;
    Ok(())
}

fn index(value: i64) -> sqlx::Result<usize> {
    usize::try_from(value).map_err(|e| sqlx::Error::Decode(e.into()))
}

fn integer(value: usize) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|e| sqlx::Error::Encode(e.into()))
}

// On Unix, a project can be opened even if its path contains non-UTF-8 bytes.
fn encode_path(path: &Path) -> sqlx::Result<&[u8]> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    path.to_str()
        .map(str::as_bytes)
        .ok_or_else(|| sqlx::Error::InvalidArgument("Project path is not UTF-8".into()))
}

fn decode_path(bytes: Vec<u8>) -> sqlx::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        Ok(OsString::from_vec(bytes).into())
    }
    #[cfg(not(unix))]
    String::from_utf8(bytes)
        .map(PathBuf::from)
        .map_err(|e| sqlx::Error::Decode(e.into()))
}
