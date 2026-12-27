use super::{Store, blobs};
use naive_client::{
    ConversationRef, HistoricalTurn, HistoryCursor, ItemInfo, ItemSnapshot, ItemStatus, Origin,
    Outcome, RunId, Session, SessionId, SessionLocks, Status, StoredPage, Turn, Uuid,
};
use sqlx::{Connection, Error, Result, SqliteConnection};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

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
    adopted: bool,
}

impl Boundary {
    pub fn capture(session: &Session, adopted: bool) -> Option<Self> {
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
            adopted,
        })
    }
}

pub(crate) struct Prepared {
    change: Boundary,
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
                let mut links = Vec::new();
                let mut keys = std::collections::BTreeSet::new();
                if matches!(change.turn.status, Status::Finished(_)) {
                    for mut item in std::mem::take(&mut change.turn.items) {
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
        let running = matches!(self.change.turn.status, Status::Running);
        if !running || self.change.adopted {
            let existing: Option<i64> = sqlx::query_scalar(
                "SELECT id
                 FROM turns
                 WHERE session_id=? AND conversation_id=? AND status='running'
                 AND superseded_at IS NULL AND prompt=?
                 ORDER BY seq DESC LIMIT 1",
            )
            .bind(session)
            .bind(conversation)
            .bind(&self.change.turn.prompt)
            .fetch_optional(&mut *db)
            .await?;
            if let Some(id) = existing {
                if running {
                    return Ok(());
                }
                return self.finish(db, id).await;
            }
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
        self.insert(db, session, conversation, seq).await
    }

    async fn insert(
        self,
        db: &mut SqliteConnection,
        session: i64,
        conversation: i64,
        seq: i64,
    ) -> Result<()> {
        let turn = &self.change.turn;
        let id = sqlx::query_scalar(
            "INSERT INTO turns(uuid,session_id,seq,conversation_id,
                 prompt,origin_json,status,started_at)
                 VALUES(?,?,?,?,?,?,'running',?)
                 RETURNING id",
        )
        .bind(Uuid::now_v7())
        .bind(session)
        .bind(seq)
        .bind(conversation)
        .bind(&turn.prompt)
        .bind(turn.origin.as_ref().map(|o| o.0.to_string()))
        .bind(self.change.at)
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
            "UPDATE turns SET status=?,error=?,notice=?,finished_at=?,duration_ms=? WHERE id=?",
        )
        .bind(status)
        .bind(error)
        .bind(turn.notice)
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
    origin_json: Option<String>,
    notice: Option<String>,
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
            serde_json::from_slice(&blobs::payload(dir, &hash, 64 << 20)?).map_err(decode)?
        } else {
            self.data_json
                .map(|s| s.parse())
                .transpose()
                .map_err(decode)?
                .unwrap_or_default()
        };
        let text = match self.text_blob {
            Some(hash) => Some(blobs::read(dir, &hash)?),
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

pub struct Backfill {
    pub writable: bool,
    pub cursor: HistoryCursor,
    pub next: i64,
    pub native: Vec<(String, String, i64)>,
}

impl Store {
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
                 t.origin_json,t.notice,t.status,t.error,t.duration_ms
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
            let native = sqlx::query_as(
                "SELECT c.provider,c.native_id,count(*)
                 FROM turns t
                 JOIN conversations c ON c.id=t.conversation_id
                 WHERE t.session_id=? AND t.seq>0 AND t.superseded_at IS NULL
                 AND t.status!='running'
                 GROUP BY c.id",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
            Some(Backfill {
                cursor,
                next,
                native,
                writable: self.locks.acquire(uuid),
            })
        } else {
            None
        };
        let mut data = Vec::new();
        let mut graphics = std::collections::BTreeSet::new();
        for row in rows.into_iter().rev() {
            let items = sqlx::query_as::<_, StoredItem>(
                "SELECT item_id,kind,status,title,data_json,data_blob,text,text_blob,text_bytes,truncated
                 FROM turn_items
                 WHERE turn_id=?
                 ORDER BY ordinal",
            )
            .bind(row.id)
            .fetch_all(&mut *tx)
            .await?;
            if self.media.is_some() && items.iter().any(|i| i.data_blob.is_some()) {
                graphics.extend(sqlx::query_scalar::<_,String>("SELECT hash FROM turn_blobs JOIN blobs USING(hash) WHERE turn_id=? AND kind='image'").bind(row.id).fetch_all(&mut *tx).await?);
            }
            data.push((row, items));
        }
        tx.commit().await?;
        let dir = self.blobs.clone();
        let media = self.media;
        let turns = tokio::task::spawn_blocking(move || {
            if let Some(media) = media {
                for hash in graphics {
                    (media.restore)(&blobs::payload(&dir, &hash, 64 << 20)?)?;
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
                    notice: row.notice,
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
    ) -> Result<()> {
        if !self.locks.acquire(uuid) {
            return Ok(());
        }
        let changes = turns
            .into_iter()
            .map(|turn| Boundary {
                uuid,
                conversation: conversation.clone(),
                turn,
                at: None,
                adopted: false,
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
                 RETURNING id",
        )
        .bind(next - changes.len() as i64)
        .bind(&cursor)
        .bind(cursor.is_none())
        .bind(uuid)
        .bind(next)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = id {
            let cid = sqlx::query_scalar(
                "SELECT id FROM conversations WHERE session_id=? AND provider=? AND native_id=?",
            )
            .bind(id)
            .bind(conversation.provider)
            .bind(conversation.native_id)
            .fetch_one(&mut *tx)
            .await?;
            for (i, change) in changes.into_iter().rev().enumerate() {
                change.insert(&mut tx, id, cid, next - i as i64).await?;
            }
        }
        tx.commit().await
    }
}
