use std::{
    num::TryFromIntError,
    path::{Path, PathBuf},
};

use naive_core::{
    Anchor, ContextWindow, ConversationRef, HistoryCursor, LastResult, Navigation, SavedSession,
    SavedState, Segment, SessionEdit, SessionLocks, SessionMeta, Summary, Uuid,
};
use sqlx::{Connection, QueryBuilder, Sqlite, SqliteConnection};

use super::Store;

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: i64,
    uuid: Uuid,
    parent_uuid: Option<Uuid>,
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
    previous: String,
    provider_options: String,
    provider: Option<String>,
    native_id: Option<String>,
    activity: i64,
    last_result: Option<String>,
    completed_at: i64,
    read_at: i64,
    anchor_window: Option<i64>,
    updated_at: i64,
    options: String,
    backend: Option<String>,
    stage: Option<String>,
    links: String,
    context_used: Option<i64>,
    context_limit: Option<i64>,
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
            uuid: self.uuid,
            parent_uuid: self.parent_uuid,
            directory: decode_path(self.directory)?,
            meta: SessionMeta {
                project: self.project.map(decode_path).transpose()?,
                title: self.title,
                stage: self.stage,
                links: serde_json::from_str(&self.links)
                    .map_err(|e| sqlx::Error::Decode(e.into()))?,
                backend: self.backend,
                options: serde_json::from_str(&self.options)
                    .map_err(|e| sqlx::Error::Decode(e.into()))?,
                conversation,
            },
            pending: self.pending,
            draft: self.draft,
            anchor,
            anchor_item_id: self.anchor_item_id,
            provider_options: serde_json::from_str(&self.provider_options)
                .map_err(|e| sqlx::Error::Decode(e.into()))?,
            previous_conversations: serde_json::from_str::<Vec<(String, String, usize)>>(
                &self.previous,
            )
            .map_err(|e| sqlx::Error::Decode(e.into()))?
            .into_iter()
            .map(|(provider, native_id, end)| Segment {
                conversation: ConversationRef {
                    provider,
                    native_id,
                },
                end,
            })
            .collect(),
            activity: index(self.activity)?,
            summary: Summary {
                result: self
                    .last_result
                    .as_deref()
                    .map(|v| {
                        LastResult::parse(v)
                            .ok_or_else(|| sqlx::Error::Decode("Unknown session result".into()))
                    })
                    .transpose()?,
                completed_at: self.completed_at,
                read_at: self.read_at,
            },
            anchor_window: self.anchor_window.map(index).transpose()?,
            updated_at: self.updated_at,
            context: match (self.context_used, self.context_limit) {
                (None, None) => None,
                (Some(used), Some(limit)) => Some(ContextWindow {
                    used: used.try_into().map_err(decode)?,
                    limit: limit.try_into().map_err(decode)?,
                }),
                _ => return Err(sqlx::Error::Decode("Incomplete context use".into())),
            },
            deleted: self.deleted,
        })
    }
}

/// Inspect a workspace without acquiring session locks, running migrations or
/// creating a database. One SELECT captures the metadata at a single revision.
pub async fn read_sessions(dir: &Path) -> sqlx::Result<Vec<SavedSession>> {
    use sqlx::ConnectOptions;
    let mut connection = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(dir.join("naive.db"))
        .read_only(true)
        .connect()
        .await?;
    Ok(sessions(&mut connection)
        .await?
        .into_iter()
        .map(|(_, session)| session)
        .collect())
}

async fn sessions(connection: &mut SqliteConnection) -> sqlx::Result<Vec<(i64, SavedSession)>> {
    sqlx::query_as::<_, SessionRow>(
        "SELECT s.id, s.uuid, s.parent_uuid, s.directory, s.project, s.pending, s.draft, s.anchor_turn, s.anchor_item, s.anchor_offset, s.anchor_item_id,
                s.provider_options,
                (SELECT json_group_array(json_array(t.provider, t.native_id, p.end_activity) ORDER BY p.position)
                   FROM conversation_segments p JOIN conversations t ON p.conversation_id=t.id
                   WHERE p.session_id=s.id) AS previous,
                s.active_conversation_id, c.provider, c.native_id, s.title, s.activity, s.updated_at, s.options, s.backend,
                s.stage, s.links, s.context_used, s.context_limit, s.deleted, s.last_result, s.completed_at, s.read_at, s.anchor_window
         FROM sessions s LEFT JOIN conversations c
           ON c.session_id = s.id AND c.id = s.active_conversation_id ORDER BY s.id",
    )
    .fetch_all(connection)
    .await?
    .into_iter()
    .map(|row| Ok((row.id, row.into_session()?)))
    .collect()
}

impl Store {
    pub async fn load(&mut self) -> sqlx::Result<SavedState> {
        let (keys, sessions): (Vec<_>, _) = self.sessions().await?.into_iter().unzip();
        let (active, previous): (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT active, previous FROM navigation WHERE singleton = 1")
                .fetch_one(&mut self.connection)
                .await?;
        let index = |key: Option<i64>| keys.iter().position(|k| Some(*k) == key);
        let state = SavedState {
            active: index(active),
            previous: index(previous),
            sessions,
        };
        self.keys = state.sessions.iter().map(|s| s.uuid).zip(keys).collect();
        Ok(state)
    }

    async fn sessions(&mut self) -> sqlx::Result<Vec<(i64, SavedSession)>> {
        sessions(&mut self.connection).await
    }

    /// Write what changed between two snapshots. Sessions still reserved by an
    /// un-adopted agent host keep their saved conversation state untouched.
    pub async fn save(&mut self, before: &SavedState, state: &SavedState) -> sqlx::Result<()> {
        self.save_history(before, state, Vec::new()).await
    }

    pub async fn save_history(
        &mut self,
        before: &SavedState,
        state: &SavedState,
        changes: Vec<super::Boundary>,
    ) -> sqlx::Result<()> {
        let previous: std::collections::HashMap<_, _> =
            before.sessions.iter().map(|s| (s.uuid, s)).collect();
        let rows = state
            .sessions
            .iter()
            .filter_map(|record| {
                let old = previous.get(&record.uuid).copied();
                (old != Some(record)).then_some((old, record))
            })
            .collect();
        let navigation = |state: &SavedState| {
            let uuid = |i: usize| state.sessions[i].uuid;
            Navigation {
                active: state.active.map(uuid),
                previous: state.previous.map(uuid),
            }
        };
        let nav = navigation(state);
        self.write_edits(
            rows,
            &[],
            (navigation(before) != nav).then_some(nav),
            changes,
        )
        .await
    }

    pub async fn save_edits(
        &mut self,
        previous: &mut std::collections::HashMap<Uuid, SavedSession>,
        mut edits: Vec<(Uuid, SessionEdit)>,
        navigation: Option<Navigation>,
        changes: Vec<super::Boundary>,
    ) -> sqlx::Result<()> {
        edits.retain_mut(|(uuid, edit)| {
            if edit.record.is_none()
                && let Some(old) = previous.get(uuid)
            {
                if edit.draft.as_ref() == Some(&old.draft) {
                    edit.draft = None;
                }
                if edit.position.as_ref().is_some_and(|p| {
                    (p.anchor, &p.item_id, p.window)
                        == (old.anchor, &old.anchor_item_id, old.anchor_window)
                }) {
                    edit.position = None;
                }
            }
            edit.record.is_some() || edit.position.is_some() || edit.draft.is_some()
        });
        for (_, edit) in &mut edits {
            if let Some(mut full) = edit.record.take() {
                std::mem::take(edit).apply(&mut full);
                edit.record = Some(full);
            }
        }
        let rows = edits
            .iter()
            .filter_map(|(uuid, edit)| {
                let record = edit.record.as_deref()?;
                let old = previous.get(uuid);
                (old != Some(record)).then_some((old, record))
            })
            .collect();
        self.write_edits(rows, &edits, navigation, changes).await?;
        for (uuid, mut edit) in edits {
            if let Some(record) = edit.record.take() {
                previous.insert(uuid, *record);
            } else if let Some(record) = previous.get_mut(&uuid) {
                edit.apply(record);
            }
        }
        Ok(())
    }

    async fn write_edits(
        &mut self,
        rows: Vec<(Option<&SavedSession>, &SavedSession)>,
        edits: &[(Uuid, SessionEdit)],
        navigation: Option<Navigation>,
        changes: Vec<super::Boundary>,
    ) -> sqlx::Result<()> {
        if rows.is_empty()
            && edits.iter().all(|(_, e)| e.record.is_some())
            && navigation.is_none()
            && changes.is_empty()
        {
            return Ok(());
        }
        let deleting = rows
            .iter()
            .any(|(old, s)| s.deleted && old.is_none_or(|o| !o.deleted));
        let guard = if deleting || !changes.is_empty() {
            Some(super::blobs::guard(&self.blobs, deleting).await?)
        } else {
            None
        };
        let mut candidates = Vec::new();
        let changes = super::history::prepare(&self.blobs, self.media, changes).await?;
        let mut tx = self.connection.begin_with("BEGIN IMMEDIATE").await?;

        let mut created = Vec::new();
        for (old, record) in rows {
            if record.deleted {
                let key = self.keys.get(&record.uuid).copied();
                if let Some(id) = key
                    && !self.locks.reserved(record.uuid)
                    && old.is_none_or(|o| !o.deleted)
                {
                    candidates.extend(sqlx::query_scalar::<_,String>(
                        "SELECT DISTINCT hash FROM turn_blobs JOIN turns ON turns.id=turn_id WHERE session_id=?"
                    ).bind(id).fetch_all(&mut *tx).await?);
                    delete(&mut tx, id).await?;
                }

                continue;
            }
            let id = match self.keys.get(&record.uuid).copied() {
                Some(id) => id,
                None => {
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO sessions (id, directory, project, uuid, parent_uuid, draft)
                         SELECT COALESCE(MAX(id) + 1, 0), ?1, ?2, ?3,
                            (SELECT uuid FROM sessions WHERE uuid=?4 AND NOT deleted), '' FROM sessions RETURNING id",
                    )
                    .bind(encode_path(&record.directory)?)
                    .bind(record.project.as_deref().map(encode_path).transpose()?)
                    .bind(record.uuid)
                    .bind(record.parent_uuid)
                    .fetch_one(&mut *tx)
                    .await?;
                    created.push((record.uuid, id));
                    id
                }
            };
            let new = created.last().is_some_and(|(i, _)| *i == record.uuid);
            let result = record.summary.result.map(LastResult::as_str);
            let writable = !self.locks.reserved(record.uuid);
            let reference = record.conversation.as_ref();
            let conversation_changed =
                writable && old.and_then(|s| s.conversation.as_ref()) != reference;
            if writable {
                let prior = old.map_or(&[][..], |s| s.previous_conversations.as_slice());
                let segments = &record.previous_conversations;
                if prior != segments {
                    let retained = prior
                        .iter()
                        .zip(segments)
                        .take_while(|(a, b)| a == b)
                        .count();
                    sqlx::query(
                        "DELETE FROM conversation_segments WHERE session_id=?1 AND position>=?2",
                    )
                    .bind(id)
                    .bind(integer(retained)?)
                    .execute(&mut *tx)
                    .await?;
                    for (i, segment) in segments.iter().enumerate().skip(retained) {
                        let thread = &segment.conversation;
                        ensure_conversation(&mut tx, id, thread).await?;
                        sqlx::query("INSERT INTO conversation_segments(session_id, position, conversation_id, end_activity)
                            SELECT ?1,?2,id,?5 FROM conversations WHERE session_id=?1 AND provider=?3 AND native_id=?4")
                            .bind(id).bind(integer(i)?).bind(&thread.provider).bind(&thread.native_id)
                            .bind(integer(segment.end)?).execute(&mut *tx).await?;
                    }
                }
                if conversation_changed && let Some(reference) = reference {
                    ensure_conversation(&mut tx, id, reference).await?;
                }
            }

            let mut query = QueryBuilder::<Sqlite>::new("UPDATE sessions SET ");
            let mut dirty = false;
            macro_rules! assign {
                ($prefix:expr) => {{
                    if dirty {
                        query.push(", ");
                    }
                    dirty = true;
                    query.push($prefix);
                }};
            }

            if new {
                let native = changes.iter().any(|change| change.uuid() == record.uuid);
                let complete = record.conversation.is_none() || native;
                let cursor = (!complete)
                    .then(|| {
                        serde_json::to_string(&HistoryCursor::initial(
                            record.previous_conversations.len(),
                            record.activity,
                        ))
                    })
                    .transpose()
                    .map_err(|e| sqlx::Error::Encode(e.into()))?;
                assign!("history_complete = ");
                query.push_bind(complete);
                assign!("backfill_cursor = ");
                query.push_bind(cursor);
            }
            if writable {
                if old.is_some_and(|o| o.parent_uuid.is_some()) && record.parent_uuid.is_none() {
                    assign!("parent_uuid = NULL");
                }
                let place_changed = old.map_or(record.pending, |o| {
                    (&o.directory, &o.project, o.pending)
                        != (&record.directory, &record.project, record.pending)
                });
                if place_changed {
                    assign!("directory = ");
                    query.push_bind(encode_path(&record.directory)?);
                    assign!("project = ");
                    query.push_bind(record.project.as_deref().map(encode_path).transpose()?);
                    assign!("pending = ");
                    query.push_bind(record.pending);
                }
                if old.is_none_or(|o| o.draft != record.draft) {
                    assign!("draft = ");
                    query.push_bind(&record.draft);
                }
                if old.is_none_or(|o| o.title != record.title) {
                    assign!("title = ");
                    query.push_bind(&record.title);
                }
                if old.is_none_or(|o| o.backend != record.backend) {
                    assign!("backend = ");
                    query.push_bind(&record.backend);
                }
                if old.is_none_or(|o| o.stage != record.stage) {
                    assign!("stage = ");
                    query.push_bind(&record.stage);
                }
                if old.is_none_or(|o| o.options != record.options) {
                    let options = serde_json::to_string(&record.options)
                        .map_err(|e| sqlx::Error::Encode(e.into()))?;
                    assign!("options = ");
                    query.push_bind(options);
                }
                if old.is_none_or(|o| o.updated_at != record.updated_at) {
                    assign!("updated_at = max(updated_at, ");
                    query.push_bind(record.updated_at).push(")");
                }
                if old.is_none_or(|o| {
                    o.activity != record.activity
                        || o.summary.result != record.summary.result
                        || o.summary.completed_at != record.summary.completed_at
                }) {
                    let activity = integer(record.activity)?;
                    assign!("activity = max(activity, ");
                    query.push_bind(activity).push(")");
                    assign!("last_result = CASE WHEN activity <= ");
                    query
                        .push_bind(activity)
                        .push(" THEN ")
                        .push_bind(result)
                        .push(" ELSE last_result END");
                    assign!("completed_at = CASE WHEN activity <= ");
                    query
                        .push_bind(activity)
                        .push(" THEN ")
                        .push_bind(record.summary.completed_at)
                        .push(" ELSE completed_at END");
                }
                if old.is_none_or(|o| o.links != record.links) {
                    let links = serde_json::to_string(&record.links)
                        .map_err(|e| sqlx::Error::Encode(e.into()))?;
                    assign!("links = ");
                    query.push_bind(links);
                }
                if old.and_then(|o| o.context) != record.context {
                    let tokens = |value: u64| {
                        i64::try_from(value).map_err(|e| sqlx::Error::Encode(e.into()))
                    };
                    assign!("context_used = ");
                    query.push_bind(record.context.map(|c| tokens(c.used)).transpose()?);
                    assign!("context_limit = ");
                    query.push_bind(record.context.map(|c| tokens(c.limit)).transpose()?);
                }
                if old.map(|s| &s.provider_options) != Some(&record.provider_options) {
                    let options = serde_json::to_string(&record.provider_options)
                        .map_err(|e| sqlx::Error::Encode(e.into()))?;
                    assign!("provider_options = ");
                    query.push_bind(options);
                }
                if conversation_changed {
                    if let Some(reference) = reference {
                        assign!(
                            "active_conversation_id = (SELECT id FROM conversations WHERE session_id = "
                        );
                        query
                            .push_bind(id)
                            .push(" AND provider = ")
                            .push_bind(&reference.provider)
                            .push(" AND native_id = ")
                            .push_bind(&reference.native_id)
                            .push(")");
                    } else {
                        assign!("active_conversation_id = NULL");
                    }
                }
            } else {
                if record.title.is_some() {
                    assign!("title = COALESCE(title, ");
                    query.push_bind(&record.title).push(")");
                }
                if result.is_some() && record.summary.completed_at == 0 {
                    assign!("last_result = CASE WHEN last_result IS NULL AND activity = ");
                    query
                        .push_bind(integer(record.activity)?)
                        .push(" THEN ")
                        .push_bind(result)
                        .push(" ELSE last_result END");
                }
            }
            if record.summary.read_at > old.map_or(0, |s| s.summary.read_at) {
                assign!("read_at = MAX(read_at, ");
                query.push_bind(record.summary.read_at).push(")");
            }
            if new
                || old.is_some_and(|o| {
                    (o.anchor, &o.anchor_item_id, o.anchor_window)
                        != (record.anchor, &record.anchor_item_id, record.anchor_window)
                })
            {
                assign!("anchor_turn = ");
                query.push_bind(record.anchor.map(|a| integer(a.turn)).transpose()?);
                assign!("anchor_item = ");
                query.push_bind(record.anchor.map(|a| integer(a.item)).transpose()?);
                assign!("anchor_offset = ");
                query.push_bind(record.anchor.map(|a| integer(a.offset)).transpose()?);
                assign!("anchor_item_id = ");
                query.push_bind(&record.anchor_item_id);
                assign!("anchor_window = ");
                query.push_bind(record.anchor_window.map(integer).transpose()?);
            }
            if dirty {
                query
                    .push(" WHERE id = ")
                    .push_bind(id)
                    .push(" AND NOT deleted");
                query.build().execute(&mut *tx).await?;
            }
        }
        for (uuid, edit) in edits {
            if edit.record.is_some() {
                continue;
            }
            let id = self
                .keys
                .get(uuid)
                .copied()
                .ok_or(sqlx::Error::RowNotFound)?;
            if let Some(draft) = &edit.draft
                && !self.locks.reserved(*uuid)
            {
                sqlx::query("UPDATE sessions SET draft=? WHERE id=? AND NOT deleted")
                    .bind(draft)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            if let Some(pos) = &edit.position {
                sqlx::query("UPDATE sessions SET anchor_turn=?, anchor_item=?, anchor_offset=?, anchor_item_id=?, anchor_window=? WHERE id=? AND NOT deleted")
 .bind(pos.anchor.map(|a|integer(a.turn)).transpose()?)
 .bind(pos.anchor.map(|a|integer(a.item)).transpose()?)
 .bind(pos.anchor.map(|a|integer(a.offset)).transpose()?)
 .bind(&pos.item_id).bind(pos.window.map(integer).transpose()?).bind(id).execute(&mut *tx).await?;
            }
        }
        if let Some(nav) = navigation {
            sqlx::query("UPDATE navigation SET active=(SELECT id FROM sessions WHERE uuid=?1 AND NOT deleted), previous=(SELECT id FROM sessions WHERE uuid=?2 AND NOT deleted) WHERE singleton=1")
 .bind(nav.active).bind(nav.previous).execute(&mut *tx).await?;
        }
        for change in changes {
            if !self.locks.reserved(change.uuid()) {
                change.write(&mut tx).await?;
            }
        }
        let mut orphaned = vec![];
        for hash in candidates {
            if sqlx::query("DELETE FROM blobs WHERE hash=?1 AND NOT EXISTS (SELECT 1 FROM turn_blobs WHERE hash=?1)")
                .bind(&hash).execute(&mut *tx).await?.rows_affected() != 0 {
                orphaned.push(hash);
            }
        }
        tx.commit().await?;
        for (uuid, id) in created {
            self.keys.insert(uuid, id);
        }
        if let Some(guard) = guard
            && !orphaned.is_empty()
        {
            super::blobs::remove(&self.blobs, orphaned, guard).await;
        }
        Ok(())
    }
}

/// Leave an empty row, so that no other session takes this ID.
async fn delete(connection: &mut SqliteConnection, id: i64) -> sqlx::Result<()> {
    for statement in [
        "UPDATE navigation SET active = NULLIF(active, ?1), previous = NULLIF(previous, ?1)",
        "UPDATE sessions SET parent_uuid=NULL WHERE parent_uuid=(SELECT uuid FROM sessions WHERE id=?1)",
        "UPDATE sessions SET deleted=1, backfill_cursor=NULL, parent_uuid=NULL, directory=x'', project=NULL, pending=0, title=NULL,
           draft='', active_conversation_id=NULL, anchor_turn=NULL, anchor_item=NULL,
           anchor_offset=NULL, anchor_item_id=NULL, activity=0, updated_at=0, options='{}',
           backend=NULL, provider_options='{}', stage=NULL, links='{}', context_used=NULL, context_limit=NULL, last_result=NULL, completed_at=0, read_at=0, anchor_window=NULL WHERE id=?1",
        "DELETE FROM turns_fts WHERE rowid IN (SELECT id FROM turns WHERE session_id=?1)",
        "DELETE FROM turns WHERE session_id=?1",
        "DELETE FROM conversation_segments WHERE session_id=?1",
        "DELETE FROM conversations WHERE session_id=?1",
    ] {
        sqlx::query(statement)
            .bind(id)
            .execute(&mut *connection)
            .await?;
    }
    Ok(())
}

async fn ensure_conversation(
    connection: &mut SqliteConnection,
    id: i64,
    reference: &ConversationRef,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO conversations(session_id, provider, native_id) VALUES (?1,?2,?3)
             ON CONFLICT(provider, native_id) DO NOTHING",
    )
    .bind(id)
    .bind(&reference.provider)
    .bind(&reference.native_id)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

fn index<T: TryFrom<i64, Error = TryFromIntError>>(value: i64) -> sqlx::Result<T> {
    T::try_from(value).map_err(decode)
}

fn decode(error: TryFromIntError) -> sqlx::Error {
    sqlx::Error::Decode(error.into())
}

fn integer(value: impl TryInto<i64, Error = TryFromIntError>) -> sqlx::Result<i64> {
    value.try_into().map_err(|e| sqlx::Error::Encode(e.into()))
}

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
