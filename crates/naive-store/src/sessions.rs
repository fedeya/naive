use std::path::{Path, PathBuf};

use naive_client::{Anchor, ConversationRef, SavedSession, SavedState};
use sqlx::{Connection, SqliteConnection};

use super::Store;

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: i64,
    directory: Vec<u8>,
    title: Option<String>,
    draft: String,
    anchor_turn: Option<i64>,
    anchor_item: Option<i64>,
    anchor_offset: Option<i64>,
    active_conversation_id: Option<i64>,
    provider: Option<String>,
    native_id: Option<String>,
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
            title: self.title,
            draft: self.draft,
            anchor,
            conversation,
        })
    }
}

impl Store {
    pub async fn load(&mut self) -> sqlx::Result<SavedState> {
        let rows = sqlx::query_as::<_, SessionRow>(
            "SELECT s.id, s.directory, s.draft, s.anchor_turn, s.anchor_item, s.anchor_offset,
                    s.active_conversation_id, c.provider, c.native_id, s.title
             FROM sessions s LEFT JOIN conversations c
               ON c.session_id = s.id AND c.id = s.active_conversation_id ORDER BY s.id",
        )
        .fetch_all(&mut self.connection)
        .await?;
        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            // Session IDs are durable indices. Never renumber them on restore.
            if index(row.id)? != sessions.len() {
                return Err(sqlx::Error::Decode("Non-contiguous session IDs".into()));
            }
            sessions.push(row.into_session()?);
        }
        let (active, previous): (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT active, previous FROM navigation WHERE singleton = 1")
                .fetch_one(&mut self.connection)
                .await?;
        Ok(SavedState {
            sessions,
            active: active.map(index).transpose()?,
            previous: previous.map(index).transpose()?,
        })
    }

    pub async fn save(&mut self, before: &SavedState, state: &SavedState) -> sqlx::Result<()> {
        let mut tx = self.connection.begin().await?;
        for (id, record) in state.sessions.iter().enumerate() {
            let old = before.sessions.get(id);
            if old == Some(record) {
                continue;
            }
            let id = integer(id)?;
            sqlx::query(
                "INSERT INTO sessions (id, directory, draft, anchor_turn, anchor_item, anchor_offset, title)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(id) DO UPDATE SET draft=excluded.draft, title=excluded.title,
                   anchor_turn=excluded.anchor_turn, anchor_item=excluded.anchor_item,
                   anchor_offset=excluded.anchor_offset",
            )
            .bind(id)
            .bind(encode_path(&record.directory)?)
            .bind(&record.draft)
            .bind(record.anchor.map(|a| integer(a.turn)).transpose()?)
            .bind(record.anchor.map(|a| integer(a.item)).transpose()?)
            .bind(record.anchor.map(|a| integer(a.offset)).transpose()?)
            .bind(&record.title)
            .execute(&mut *tx)
            .await?;
            let reference = record.conversation.as_ref();
            if old.and_then(|s| s.conversation.as_ref()) != reference {
                set_conversation(&mut tx, id, reference).await?;
            }
        }
        sqlx::query("UPDATE navigation SET active=?1, previous=?2 WHERE singleton=1")
            .bind(state.active.map(integer).transpose()?)
            .bind(state.previous.map(integer).transpose()?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }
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
