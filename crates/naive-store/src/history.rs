mod relations;
#[cfg(test)]
pub(crate) use relations::FIND;
mod search;
pub use search::SearchReader;
mod sync;
use super::{Store, blobs};
use naive_core::{
    ConversationRef, HistoricalTurn, HistoryCursor, ItemInfo, ItemSnapshot, ItemStatus, Origin,
    Outcome, RunId, Session, SessionId, SessionLocks, Status, StoredPage, Turn, Uuid,
};
use sqlx::{Connection, Error, Result, SqliteConnection};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
pub use sync::*;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone, Copy)]
pub struct Media {
    pub export: fn(&str) -> std::io::Result<Option<Vec<u8>>>,
    pub restore: fn(&[u8]) -> std::io::Result<()>,
}

struct Link {
    hash: String,
    bytes: i64,
    kind: &'static str,
}

fn collect_media(value: &serde_json::Value, keys: &mut std::collections::BTreeSet<String>) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(key) = map.get("graphic").and_then(|v| v.as_str()) {
                keys.insert(key.to_owned());
            }
            let mut found = map.contains_key("rgba") || map.contains_key("base64");
            for child in map.values() {
                found |= collect_media(child, keys);
            }
            found
        }
        serde_json::Value::Array(values) => {
            let mut found = false;
            for child in values {
                found |= collect_media(child, keys);
            }
            found
        }
        serde_json::Value::String(s) => s.starts_with("data:image/"),
        _ => false,
    }
}

pub struct Boundary {
    uuid: Uuid,
    conversation: ConversationRef,
    turn: Turn,
    at: Option<i64>,
}

impl Boundary {
    pub fn imported(uuid: Uuid, conversation: ConversationRef, turn: Turn) -> Self {
        Self {
            uuid,
            conversation,
            turn,
            at: None,
        }
    }

    pub fn timestamp_micros(&self) -> i64 {
        self.at.unwrap_or_else(now) * 1000
    }

    pub fn capture(session: &Session) -> Option<Self> {
        if session.host.is_some() {
            return None;
        }
        let turn = session.latest()?;
        if !matches!(turn.status, Status::Running | Status::Finished(_)) {
            return None;
        }
        Some(Self {
            uuid: session.uuid,
            conversation: session.conversation.clone()?,
            turn: turn.clone(),
            at: Some(now()),
        })
    }
}

pub(crate) struct Prepared {
    change: Boundary,
    body: String,
    items: Vec<StoredItem>,
    links: Vec<Link>,
}

#[derive(sqlx::FromRow)]
struct StoredItem {
    item_id: String,
    kind: String,
    status: String,
    title: String,
    data_json: Option<String>,
    data_blob: Option<String>,
    text: Option<String>,
    text_blob: Option<String>,
    text_bytes: i64,
    truncated: bool,
}

#[derive(sqlx::FromRow)]
struct StoredItemRow {
    turn_id: i64,
    #[sqlx(flatten)]
    item: StoredItem,
}

fn encode(e: serde_json::Error) -> Error {
    Error::Encode(e.into())
}
fn decode(e: serde_json::Error) -> Error {
    Error::Decode(e.into())
}

pub(crate) async fn prepare(
    dir: &Path,
    media: Option<Media>,
    changes: Vec<Boundary>,
) -> Result<Vec<Prepared>> {
    if changes.is_empty() {
        return Ok(vec![]);
    }
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        changes
            .into_iter()
            .map(|mut change| {
                let mut items = Vec::new();
                let mut body = String::new();
                let mut links = Vec::new();
                let mut keys = std::collections::BTreeSet::new();
                if matches!(change.turn.status, Status::Finished(_)) {
                    for mut item in std::mem::take(&mut change.turn.items) {
                        if item.info.kind == "message"
                            || (item.info.kind == "prompt"
                                && item.info.status == ItemStatus::Completed)
                        {
                            search::append(&mut body, &item.text);
                        }
                        let truncated = item.text.len() > blobs::MAX;
                        item.text
                            .truncate(item.text.floor_char_boundary(blobs::MAX));
                        let text_blob = blobs::spill(&dir, &item.text)?;
                        if let Some(hash) = &text_blob {
                            links.push(Link {
                                hash: hash.clone(),
                                bytes: item.text.len() as i64,
                                kind: "text",
                            });
                        }
                        let mut data_json = (!item.info.data.is_null())
                            .then(|| serde_json::to_string(&item.info.data))
                            .transpose()
                            .map_err(encode)?;
                        let mut data_blob = None;
                        if collect_media(&item.info.data, &mut keys)
                            && let Some(json) = data_json.take()
                        {
                            let hash = blobs::write(&dir, json.as_bytes())?;
                            links.push(Link {
                                hash: hash.clone(),
                                bytes: json.len() as i64,
                                kind: "data",
                            });
                            data_blob = Some(hash);
                        }
                        items.push(StoredItem {
                            data_blob,
                            item_id: item.id,
                            kind: item.info.kind,
                            status: match item.info.status {
                                ItemStatus::Completed => "completed",
                                ItemStatus::Running => "running",
                                ItemStatus::Interrupted => "interrupted",
                                ItemStatus::Failed => "failed",
                                ItemStatus::Declined => "declined",
                            }
                            .into(),
                            title: item.info.title,
                            data_json,
                            text_bytes: item.text.len() as i64,
                            text: text_blob.is_none().then_some(item.text),
                            text_blob,
                            truncated,
                        });
                    }
                }
                if let Some(media) = media {
                    for key in keys {
                        if let Some(bytes) = (media.export)(&key)? {
                            links.push(Link {
                                hash: blobs::write(&dir, &bytes)?,
                                bytes: bytes.len() as i64,
                                kind: "image",
                            });
                        }
                    }
                }
                Ok(Prepared {
                    change,
                    body,
                    items,
                    links,
                })
            })
            .collect()
    })
    .await
    .map_err(|e| Error::Protocol(e.to_string()))?
}

impl Prepared {
    pub(crate) fn uuid(&self) -> Uuid {
        self.change.uuid
    }

    pub(crate) async fn write(self, db: &mut SqliteConnection) -> Result<()> {
        let Some((session, conversation)) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT s.id,c.id
                 FROM sessions s
                 JOIN conversations c ON c.session_id=s.id
                 WHERE s.uuid=?
                 AND NOT s.deleted AND c.provider=? AND c.native_id=?",
        )
        .bind(self.uuid())
        .bind(&self.change.conversation.provider)
        .bind(&self.change.conversation.native_id)
        .fetch_optional(&mut *db)
        .await?
        else {
            return Ok(());
        };
        let previous = sqlx::query_as::<_, (i64, bool)>(
            "SELECT id,status='running' AND superseded_at IS NULL
             FROM turns WHERE session_id=? AND uuid=?",
        )
        .bind(session)
        .bind(self.change.turn.uuid)
        .fetch_optional(&mut *db)
        .await?;
        if let Some((id, running)) = previous {
            if running {
                return self.finish(db, id).await;
            }
            return Ok(());
        }
        let seq: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(seq),0)+1
                 FROM turns
                 WHERE session_id=? AND seq>0
                 AND superseded_at IS NULL",
        )
        .bind(session)
        .fetch_one(&mut *db)
        .await?;
        self.insert(db, session, conversation, seq, None).await
    }

    async fn insert(
        self,
        db: &mut SqliteConnection,
        session: i64,
        conversation: i64,
        seq: i64,
        meta: Option<&str>,
    ) -> Result<()> {
        let turn = &self.change.turn;
        let id = sqlx::query_scalar(
            "INSERT INTO turns(uuid,session_id,seq,conversation_id,
                 native_turn_id,prompt,handoff_context,origin_json,status,started_at,meta_json)
                 VALUES(?,?,?,?,?,?,?,?,'running',?,?)
                 RETURNING id",
        )
        .bind(turn.uuid)
        .bind(session)
        .bind(seq)
        .bind(conversation)
        .bind(&turn.native_turn_id)
        .bind(&turn.prompt)
        .bind(&turn.handoff_context)
        .bind(turn.origin.as_ref().map(|o| o.0.to_string()))
        .bind(turn.started_at.or(self.change.at))
        .bind(meta)
        .fetch_one(&mut *db)
        .await?;
        self.finish(db, id).await
    }

    async fn finish(self, db: &mut SqliteConnection, id: i64) -> Result<()> {
        let turn = self.change.turn;
        let Status::Finished(outcome) = turn.status else {
            return Ok(());
        };
        let (status, error) = match outcome {
            Outcome::Completed => ("completed", None),
            Outcome::Interrupted => ("interrupted", None),
            Outcome::Failed(e) => ("failed", Some(e)),
        };
        sqlx::query(
            "UPDATE turns SET status=?,error=?,native_turn_id=coalesce(?,native_turn_id),finished_at=?,duration_ms=? WHERE id=?",
        )
        .bind(status)
        .bind(error)
        .bind(turn.native_turn_id)
        .bind(self.change.at)
        .bind(
            turn.duration_ms
                .map(i64::try_from)
                .transpose()
                .map_err(|e| Error::Encode(e.into()))?,
        )
        .bind(id)
        .execute(&mut *db)
        .await?;
        sqlx::query("INSERT INTO turns_fts(rowid,prompt,body) SELECT id,?,? FROM turns WHERE id=? AND superseded_at IS NULL")
            .bind(search::prefix(&turn.prompt))
            .bind(self.body)
            .bind(id)
            .execute(&mut *db).await?;
        for Link { hash, bytes, kind } in self.links {
            sqlx::query(
                "INSERT INTO blobs(hash,kind,bytes,created_at)
                 VALUES(?,?,?,?)
                 ON CONFLICT(hash) DO NOTHING",
            )
            .bind(&hash)
            .bind(kind)
            .bind(bytes)
            .bind(now())
            .execute(&mut *db)
            .await?;
            sqlx::query("INSERT INTO turn_blobs(turn_id,hash) VALUES(?,?) ON CONFLICT DO NOTHING")
                .bind(id)
                .bind(hash)
                .execute(&mut *db)
                .await?;
        }
        for (ordinal, item) in self.items.into_iter().enumerate() {
            sqlx::query(
                "INSERT INTO turn_items(turn_id,ordinal,item_id,kind,status,title,
                 data_json,data_blob,text,text_blob,text_bytes,truncated,created_at)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )
            .bind(id)
            .bind(ordinal as i64)
            .bind(item.item_id)
            .bind(item.kind)
            .bind(item.status)
            .bind(item.title)
            .bind(item.data_json)
            .bind(item.data_blob)
            .bind(item.text)
            .bind(item.text_blob)
            .bind(item.text_bytes)
            .bind(item.truncated)
            .bind(self.change.at)
            .execute(&mut *db)
            .await?;
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    seq: i64,
    conversation_id: i64,
    provider: String,
    prompt: String,
    handoff_context: Option<String>,
    origin_json: Option<String>,
    uuid: Uuid,
    native_turn_id: Option<String>,
    status: String,
    error: Option<String>,
    duration_ms: Option<i64>,
}

impl StoredItem {
    fn restore(self, dir: &Path) -> Result<ItemSnapshot> {
        let status = match self.status.as_str() {
            "completed" => ItemStatus::Completed,
            "running" => ItemStatus::Running,
            "interrupted" => ItemStatus::Interrupted,
            "failed" => ItemStatus::Failed,
            "declined" => ItemStatus::Declined,
            _ => return Err(Error::Decode("Unknown item status".into())),
        };
        let data = if let Some(hash) = self.data_blob {
            match blobs::payload(dir, &hash, 64 << 20) {
                Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
                    .map(Into::into)
                    .map_err(decode)?,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Default::default(),
                Err(err) => return Err(Error::Decode(err.into())),
            }
        } else {
            self.data_json
                .map(|s| s.parse())
                .transpose()
                .map_err(decode)?
                .unwrap_or_default()
        };
        let text =
            match self.text_blob {
                Some(hash) => Some(blobs::read(dir, &hash).unwrap_or_else(|_| {
                    "[Text unavailable: missing or corrupt history blob]".into()
                })),
                None => self.text,
            };
        Ok(ItemSnapshot {
            id: self.item_id,
            info: ItemInfo {
                kind: self.kind,
                title: self.title,
                status,
                data,
            },
            text,
        })
    }
}

#[derive(PartialEq, Eq)]
pub enum HistoryAlignment {
    Aligned,
    Running,
    Ambiguous,
}

pub struct Backfill {
    pub cursor: HistoryCursor,
    pub next: i64,
    pub native: Vec<(String, String, i64)>,
}

impl Store {
    async fn native_counts(
        db: &mut SqliteConnection,
        id: i64,
    ) -> Result<Vec<(String, String, i64)>> {
        sqlx::query_as(
            "SELECT c.provider,c.native_id,count(*)
                 FROM turns t
                 JOIN conversations c ON c.id=t.conversation_id
                 WHERE t.session_id=? AND t.seq>0 AND t.superseded_at IS NULL
                 AND t.status!='running'
                 GROUP BY c.id",
        )
        .bind(id)
        .fetch_all(db)
        .await
    }
    pub fn set_media(&mut self, media: Media) {
        self.media = Some(media);
    }

    pub async fn history(
        &mut self,
        uuid: Uuid,
        session: SessionId,
        before: i64,
        limit: usize,
    ) -> Result<(StoredPage, Option<Backfill>)> {
        let mut tx = self.connection.begin().await?;
        let (id, complete, next, cursor): (i64, bool, i64, Option<String>) = sqlx::query_as(
            "SELECT id,history_complete,backfill_next_seq,backfill_cursor
                 FROM sessions
                 WHERE uuid=? AND NOT deleted",
        )
        .bind(uuid)
        .fetch_one(&mut *tx)
        .await?;
        let sql_limit = if limit == 0 {
            -1
        } else {
            i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)
        };
        let mut rows = sqlx::query_as::<_, Row>(
            "SELECT t.id,t.seq,t.conversation_id,c.provider,t.prompt,
                 t.handoff_context,t.origin_json,t.uuid,t.native_turn_id,t.status,t.error,t.duration_ms
                 FROM turns t
                 JOIN conversations c ON c.id=t.conversation_id
                 WHERE t.session_id=? AND t.superseded_at IS NULL
                 AND t.status!='running' AND t.seq<?
                 ORDER BY t.seq DESC LIMIT ?",
        )
        .bind(id)
        .bind(before)
        .bind(sql_limit)
        .fetch_all(&mut *tx)
        .await?;
        let more = limit != 0 && rows.len() > limit;
        let mut previous = if more {
            rows.pop().map(|r| (r.conversation_id, r.provider))
        } else {
            None
        };
        if previous.is_none() && !complete && !rows.is_empty() {
            previous = sqlx::query_as(
                "SELECT c.id,c.provider FROM sessions s
                LEFT JOIN conversation_segments p ON p.session_id=s.id
                  AND p.position=json_extract(s.backfill_cursor,'$.segment')
                JOIN conversations c ON c.id=coalesce(p.conversation_id,s.active_conversation_id)
                WHERE s.id=?",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        }
        let before = (!complete || more).then(|| rows.last().map_or(before, |r| r.seq));
        let backfill = if !complete && (limit == 0 || rows.len() < limit) {
            let cursor =
                serde_json::from_str(&cursor.ok_or(Error::RowNotFound)?).map_err(decode)?;
            let native = Self::native_counts(&mut tx, id).await?;
            Some(Backfill {
                cursor,
                next,
                native,
            })
        } else {
            None
        };
        rows.reverse();
        let mut graphics = std::collections::BTreeSet::new();
        let data = if rows.is_empty() {
            Vec::new()
        } else {
            let turn_ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
            let turn_ids_json = serde_json::to_string(&turn_ids).map_err(encode)?;
            let all_items = sqlx::query_as::<_, StoredItemRow>(
                "SELECT turn_id,item_id,kind,status,title,data_json,data_blob,text,text_blob,text_bytes,truncated
                 FROM turn_items
                 WHERE turn_id IN (SELECT value FROM json_each(?1))
                 ORDER BY turn_id, ordinal",
            )
            .bind(turn_ids_json)
            .fetch_all(&mut *tx)
            .await?;
            let mut items_by_turn: std::collections::HashMap<i64, Vec<StoredItem>> =
                std::collections::HashMap::with_capacity(rows.len());
            let mut media_turns = Vec::new();
            for row in all_items {
                let turn_id = row.turn_id;
                let has_data_blob = row.item.data_blob.is_some();
                if self.media.is_some() && has_data_blob && media_turns.last() != Some(&turn_id) {
                    media_turns.push(turn_id);
                }
                items_by_turn.entry(turn_id).or_default().push(row.item);
            }
            if self.media.is_some() && !media_turns.is_empty() {
                let media_ids_json = serde_json::to_string(&media_turns).map_err(encode)?;
                let hashes = sqlx::query_scalar::<_, String>(
                    "SELECT DISTINCT hash FROM turn_blobs JOIN blobs USING(hash)
                     WHERE turn_id IN (SELECT value FROM json_each(?1)) AND kind='image'",
                )
                .bind(media_ids_json)
                .fetch_all(&mut *tx)
                .await?;
                graphics.extend(hashes);
            }
            rows.into_iter()
                .map(|row| {
                    let items = items_by_turn.remove(&row.id).unwrap_or_default();
                    (row, items)
                })
                .collect()
        };
        tx.commit().await?;
        let dir = self.blobs.clone();
        let media = self.media;
        let turns = tokio::task::spawn_blocking(move || {
            if let Some(media) = media {
                for hash in graphics {
                    if let Ok(bytes) = blobs::payload(&dir, &hash, 64 << 20) {
                        let _ = (media.restore)(&bytes);
                    }
                }
            }
            let mut turns = Vec::new();
            for (row, items) in data {
                let outcome = match row.status.as_str() {
                    "completed" => Outcome::Completed,
                    "interrupted" => Outcome::Interrupted,
                    _ => Outcome::Failed(row.error.unwrap_or_default()),
                };
                let origin = row
                    .origin_json
                    .map(|s| serde_json::from_str(&s).map(Origin))
                    .transpose()
                    .map_err(decode)?;
                let items = items
                    .into_iter()
                    .map(|i| i.restore(&dir))
                    .collect::<Result<_>>()?;
                let source = HistoricalTurn {
                    provider_change: None,
                    native_turn_id: row.native_turn_id,
                    prompt: row.prompt,
                    outcome,
                    items,
                    duration_ms: row.duration_ms.map(|n| n as u64),
                };
                let mut turn = Turn::stored(
                    RunId {
                        session,
                        index: turns.len(),
                    },
                    source,
                    origin,
                );
                turn.uuid = row.uuid;
                turn.handoff_context = row.handoff_context;
                if let Some((id, provider)) = previous
                    && id != row.conversation_id
                {
                    turn.provider_change = Some((provider, row.provider.clone()));
                }
                previous = Some((row.conversation_id, row.provider));
                turns.push(turn);
            }
            Ok::<_, Error>(turns)
        })
        .await
        .map_err(|e| Error::Protocol(e.to_string()))??;
        Ok((
            StoredPage {
                join_index: None,
                recovered: None,
                session,
                turns,
                before,
                failed: None,
            },
            backfill,
        ))
    }

    pub async fn backfill(
        &mut self,
        uuid: Uuid,
        conversation: ConversationRef,
        next: i64,
        cursor: Option<HistoryCursor>,
        turns: Vec<Turn>,
    ) -> Result<bool> {
        self.backfill_if_idle(uuid, conversation, next, cursor, turns, None)
            .await
    }

    pub async fn backfill_if_idle(
        &mut self,
        uuid: Uuid,
        conversation: ConversationRef,
        next: i64,
        cursor: Option<HistoryCursor>,
        turns: Vec<Turn>,
        expected: Option<&str>,
    ) -> Result<bool> {
        let _guard = blobs::guard(&self.blobs, false).await?;
        let changes = turns
            .into_iter()
            .map(|turn| Boundary {
                uuid,
                conversation: conversation.clone(),
                turn,
                at: None,
            })
            .collect();
        let changes = prepare(&self.blobs, self.media, changes).await?;
        let mut tx = self.connection.begin_with("BEGIN IMMEDIATE").await?;
        let cursor = cursor
            .map(|c| serde_json::to_string(&c))
            .transpose()
            .map_err(encode)?;
        let id: Option<i64> = sqlx::query_scalar(
            "UPDATE sessions SET backfill_next_seq=?,backfill_cursor=?,history_complete=?
                 WHERE uuid=? AND NOT deleted AND NOT history_complete AND backfill_next_seq=?
                 AND (?6 IS NULL OR backfill_cursor=?6)
                 AND ((?6 IS NULL AND backfill_next_seq<0) OR NOT EXISTS (
                     SELECT 1 FROM turns WHERE session_id=sessions.id
                     AND superseded_at IS NULL AND status='running'
                 ))
                 RETURNING id",
        )
        .bind(next - changes.len() as i64)
        .bind(&cursor)
        .bind(cursor.is_none())
        .bind(uuid)
        .bind(next)
        .bind(expected)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = id {
            let Some(cid) = sqlx::query_scalar(
                "SELECT id FROM conversations WHERE session_id=? AND provider=? AND native_id=?",
            )
            .bind(id)
            .bind(conversation.provider)
            .bind(conversation.native_id)
            .fetch_optional(&mut *tx)
            .await?
            else {
                tx.rollback().await?;
                return Ok(false);
            };
            for (i, change) in changes.into_iter().rev().enumerate() {
                change
                    .insert(&mut tx, id, cid, next - i as i64, None)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(id.is_some() || expected.is_none())
    }
}

pub struct Orphan {
    pub conversation: ConversationRef,
    pub turn: Turn,
    earlier: Earlier,
}

/// The stored turns that the provider can still show in place of an orphan.
/// They follow the last completed turn with a different prompt, because the
/// provider certainly recorded that one.
#[derive(sqlx::FromRow)]
struct Earlier {
    anchor: Option<String>,
    turns: i64,
    copies: i64,
    /// Copies of the prompt that completed or left output. Others may never
    /// have reached the provider, which can also report a different outcome.
    answered: i64,
}

fn answered(turn: &HistoricalTurn) -> bool {
    turn.outcome == Outcome::Completed || turn.items.iter().any(|i| i.info.kind != "prompt")
}

impl Orphan {
    /// Enough recent turns to tell a new copy of the prompt from a stored one.
    pub fn limit(&self) -> usize {
        self.earlier.turns as usize + 1
    }

    fn find(&self, history: &[HistoricalTurn]) -> Option<usize> {
        if let Some(id) = &self.turn.native_turn_id
            && let Some(index) = history
                .iter()
                .rposition(|h| h.native_turn_id.as_ref() == Some(id))
        {
            return Some(index);
        }
        let last = history.len().checked_sub(1)?;
        if !self.turn.matches_history(&history[last]) {
            return None;
        }
        let only_answered = answered(&history[last]);
        let stored = if only_answered {
            self.earlier.answered
        } else {
            self.earlier.copies
        } as usize;
        let recent = &history[history.len().saturating_sub(self.limit())..];
        let copies = recent
            .iter()
            .rev()
            .take_while(|turn| Some(turn.text()) != self.earlier.anchor)
            .filter(|turn| turn.text() == self.turn.prompt && (!only_answered || answered(turn)))
            .count();
        (copies > stored).then_some(last)
    }

    pub fn reconcile(mut self, uuid: Uuid, mut history: Vec<HistoricalTurn>) -> Boundary {
        if let Some(index) = self.find(&history) {
            let restored = Turn::historical(self.turn.id, history.swap_remove(index));
            self.turn.items = restored.items;
            self.turn.status = restored.status;
            self.turn.duration_ms = restored.duration_ms;
            self.turn.native_turn_id = restored.native_turn_id.or(self.turn.native_turn_id);
        }
        Boundary {
            uuid,
            conversation: self.conversation,
            turn: self.turn,
            at: Some(now()),
        }
    }
}

impl Store {
    pub async fn committed(&mut self) -> Result<std::collections::HashMap<Uuid, Uuid>> {
        let tails = sqlx::query_as(
            "SELECT s.uuid,t.uuid FROM sessions s JOIN turns t ON t.id=(
                 SELECT id FROM turns WHERE session_id=s.id AND superseded_at IS NULL
                 AND seq>0 ORDER BY seq DESC LIMIT 1
             ) WHERE NOT s.deleted AND t.status!='running'",
        )
        .fetch_all(&mut self.connection)
        .await?;
        Ok(tails.into_iter().collect())
    }

    pub async fn orphan(&mut self, uuid: Uuid, session: SessionId) -> Result<Option<Orphan>> {
        let row = sqlx::query_as::<_, (i64, Uuid, Option<String>, String, Option<String>, String, String)>(
            "SELECT t.id,t.uuid,t.native_turn_id,t.prompt,t.origin_json,c.provider,c.native_id
             FROM sessions s JOIN turns t ON t.id=(
                 SELECT id FROM turns WHERE session_id=s.id AND superseded_at IS NULL AND seq>0 ORDER BY seq DESC LIMIT 1
             ) JOIN conversations c ON c.id=t.conversation_id
             WHERE s.uuid=? AND NOT s.deleted AND t.status='running'",
        )
        .bind(uuid)
        .fetch_optional(&mut self.connection)
        .await?;
        let Some((id, key, native_turn_id, prompt, origin, provider, native_id)) = row else {
            return Ok(None);
        };
        if self.locks.reserved(uuid) {
            return Ok(None);
        }
        let earlier = sqlx::query_as(
            "WITH earlier AS (
                 SELECT e.seq,e.prompt,e.status,e.prompt=t.prompt AS copy,
                 EXISTS (SELECT 1 FROM turn_items WHERE turn_id=e.id AND kind!='prompt') AS output
                 FROM turns t JOIN turns e ON e.session_id=t.session_id
                 AND e.conversation_id=t.conversation_id AND e.seq<t.seq
                 WHERE t.id=? AND e.superseded_at IS NULL
             ), anchor AS (
                 SELECT seq,prompt FROM earlier
                 WHERE NOT copy AND status='completed' ORDER BY seq DESC LIMIT 1
             )
             SELECT (SELECT prompt FROM anchor) AS anchor,
             count(*) AS turns,
             coalesce(sum(copy),0) AS copies,
             coalesce(sum(copy AND (status='completed' OR output)),0) AS answered
             FROM earlier
             WHERE NOT EXISTS (SELECT 1 FROM anchor WHERE anchor.seq>=earlier.seq)",
        )
        .bind(id)
        .fetch_one(&mut self.connection)
        .await?;
        let mut turn = Turn::stored(
            RunId::session(session),
            HistoricalTurn {
                native_turn_id,
                prompt,
                provider_change: None,
                duration_ms: None,
                outcome: Outcome::Interrupted,
                items: vec![],
            },
            origin
                .map(|raw| serde_json::from_str(&raw).map(Origin))
                .transpose()
                .map_err(decode)?,
        );
        turn.uuid = key;
        Ok(Some(Orphan {
            conversation: ConversationRef {
                provider,
                native_id,
            },
            turn,
            earlier,
        }))
    }

    pub async fn recover(&mut self, change: Boundary) -> Result<Option<(usize, i64)>> {
        let uuid = change.uuid;
        let key = change.turn.uuid;
        let at = change.timestamp_micros();
        let _guard = blobs::guard(&self.blobs, false).await?;
        let mut prepared = prepare(&self.blobs, self.media, vec![change]).await?;
        let mut tx = self.connection.begin_with("BEGIN IMMEDIATE").await?;
        if self.locks.reserved(uuid) {
            return Ok(None);
        }
        let Some(id) = sqlx::query_scalar(
            "SELECT id FROM turns WHERE uuid=? AND status='running' AND superseded_at IS NULL",
        )
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        if let Some(change) = prepared.pop() {
            change.finish(&mut tx, id).await?;
        }
        let activity: i64 = sqlx::query_scalar(
            "UPDATE sessions SET activity=activity+1,updated_at=?1,completed_at=?1,
             last_result=(SELECT status FROM turns WHERE id=?2) WHERE uuid=?3 RETURNING activity",
        )
        .bind(at)
        .bind(id)
        .bind(uuid)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some((activity as usize, at)))
    }

    pub async fn trim_native(
        &mut self,
        uuid: Uuid,
        head: Option<&ConversationRef>,
        page: &mut Vec<HistoricalTurn>,
    ) -> Result<bool> {
        match self.align_native(uuid, head, page).await? {
            HistoryAlignment::Aligned => Ok(false),
            HistoryAlignment::Running => Ok(true),
            HistoryAlignment::Ambiguous => Err(Error::Protocol("Ambiguous history overlap".into())),
        }
    }

    /// Only an aligned page may be archived. Other pages are for display alone.
    pub async fn align_native(
        &mut self,
        uuid: Uuid,
        head: Option<&ConversationRef>,
        page: &mut Vec<HistoricalTurn>,
    ) -> Result<HistoryAlignment> {
        let mut tx = self.connection.begin().await?;
        let (running, incomplete): (bool, bool) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM turns t WHERE t.session_id=s.id
             AND t.superseded_at IS NULL AND t.status='running'),NOT s.history_complete
             FROM sessions s WHERE s.uuid=?",
        )
        .bind(uuid)
        .fetch_one(&mut *tx)
        .await?;
        let mut alignment = if running {
            HistoryAlignment::Running
        } else {
            HistoryAlignment::Aligned
        };
        let Some(conversation) = head else {
            tx.commit().await?;
            return Ok(alignment);
        };
        let keys = sqlx::query_as::<_, (Option<String>, String, Option<String>, bool)>(
            "SELECT t.native_turn_id,t.prompt,t.origin_json,t.status='running' FROM turns t
             JOIN sessions s ON s.id=t.session_id JOIN conversations c ON c.id=t.conversation_id
             WHERE s.uuid=? AND c.provider=? AND c.native_id=? AND t.seq>0
             AND t.superseded_at IS NULL ORDER BY t.seq DESC",
        )
        .bind(uuid)
        .bind(&conversation.provider)
        .bind(&conversation.native_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut live = None;
        let mut aligned = false;
        let has_native = !keys.is_empty();
        for (native, prompt, origin, active) in keys {
            if page.is_empty() {
                break;
            }
            let origin = origin
                .map(|raw| serde_json::from_str(&raw).map(Origin))
                .transpose()
                .map_err(decode)?;
            let matched = page
                .last()
                .is_some_and(|h| h.matches_prompt(native.as_deref(), &prompt, origin.as_ref()));
            if active {
                if matched {
                    live = page.pop();
                }
            } else if matched {
                if incomplete
                    && !aligned
                    && native.is_none()
                    && page[..page.len() - 1]
                        .iter()
                        .any(|h| h.matches_prompt(None, &prompt, origin.as_ref()))
                {
                    alignment = HistoryAlignment::Ambiguous;
                }
                page.pop();
                aligned = true;
            } else {
                let mut matches =
                    page.iter().enumerate().rev().filter(|(_, h)| {
                        h.matches_prompt(native.as_deref(), &prompt, origin.as_ref())
                    });
                if let Some((i, _)) = matches.next() {
                    if aligned && native.is_none() {
                        if incomplete {
                            return Err(Error::Protocol("Noncontiguous history overlap".into()));
                        }
                        break;
                    }
                    if matches.next().is_some() {
                        alignment = HistoryAlignment::Ambiguous;
                    }
                    page.truncate(i);
                    aligned = true;
                }
            }
        }
        if incomplete && has_native && !running && !aligned && !page.is_empty() {
            return Err(Error::Protocol(
                "Cannot safely align provider history".into(),
            ));
        }
        page.extend(live);
        Ok(alignment)
    }
}
