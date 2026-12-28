use super::*;
use std::collections::HashSet;

#[derive(sqlx::FromRow)]
struct Key {
    native_turn_id: Option<String>,
    prompt: String,
    status: String,
}

impl Key {
    fn matches(&self, turn: &HistoricalTurn) -> bool {
        if let (Some(id), Some(other)) = (&self.native_turn_id, &turn.native_turn_id) {
            return id == other;
        }
        let status = match turn.outcome {
            Outcome::Completed => "completed",
            Outcome::Interrupted => "interrupted",
            Outcome::Failed(_) => "failed",
        };
        self.status == status && self.prompt == turn.text()
    }
}

pub struct SyncTail {
    uuid: Uuid,
    conversation: ConversationRef,
    keys: Vec<Key>,
    complete: bool,
    version: i64,
}

impl SyncTail {
    pub fn conversation(&self) -> &ConversationRef {
        &self.conversation
    }

    pub fn reached(&self, page: &[HistoricalTurn]) -> bool {
        self.keys
            .last()
            .and_then(|k| k.native_turn_id.as_ref())
            .is_some_and(|id| page.iter().any(|t| t.native_turn_id.as_ref() == Some(id)))
    }

    fn overlap(&self, turns: &[HistoricalTurn]) -> Result<usize> {
        let mismatch =
            || Error::Protocol("Cannot safely match the stored conversation tail".into());
        let mut unique = HashSet::new();
        if turns
            .iter()
            .filter_map(|t| t.native_turn_id.as_ref())
            .any(|id| !unique.insert(id))
        {
            return Err(mismatch());
        }
        if self.keys.is_empty() {
            return Ok(0);
        }
        let mut pos = 0;
        let mut start = 0;
        for (index, key) in self.keys.iter().enumerate().rev() {
            if let Some(id) = &key.native_turn_id
                && let Some(i) = turns
                    .iter()
                    .rposition(|t| t.native_turn_id.as_ref() == Some(id))
            {
                pos = i + 1;
                start = index + 1;
                break;
            }
        }
        if start == 0 && !self.complete {
            let Some((index, first)) = self
                .keys
                .iter()
                .enumerate()
                .find(|(_, k)| k.status == "completed")
            else {
                return Err(mismatch());
            };
            let mut matches = turns.iter().enumerate().filter(|(_, t)| first.matches(t));
            pos = matches.next().ok_or_else(mismatch)?.0;
            if matches.next().is_some() {
                return Err(mismatch());
            }
            start = index;
        }
        for key in &self.keys[start..] {
            if turns.get(pos).is_some_and(|t| key.matches(t)) {
                pos += 1
            } else if key.status == "completed" {
                return Err(mismatch());
            }
        }
        if pos == 0 {
            return Err(mismatch());
        }
        let ids: HashSet<_> = self
            .keys
            .iter()
            .filter_map(|k| k.native_turn_id.as_ref())
            .collect();
        if turns[pos..]
            .iter()
            .filter_map(|t| t.native_turn_id.as_ref())
            .any(|id| ids.contains(id))
        {
            return Err(mismatch());
        }
        Ok(pos)
    }
}

impl Store {
    pub async fn next_backfill(
        &mut self,
        skip: &HashSet<Uuid>,
        offline: &HashSet<String>,
    ) -> Result<Option<(Uuid, String, Backfill)>> {
        let excluded: Vec<_> = skip.iter().map(|uuid| uuid.simple().to_string()).collect();
        let row = sqlx::query_as::<_, (Uuid, String, i64, i64)>(
            "SELECT s.uuid,s.backfill_cursor,s.id,s.backfill_next_seq FROM sessions s
             LEFT JOIN conversation_segments p ON p.session_id=s.id
               AND p.position=json_extract(s.backfill_cursor,'$.segment')
             JOIN conversations c ON c.id=coalesce(p.conversation_id,s.active_conversation_id)
             WHERE NOT s.deleted AND NOT s.history_complete AND s.active_conversation_id IS NOT NULL
             AND s.backfill_cursor IS NOT NULL AND NOT EXISTS (
                SELECT 1 FROM turns WHERE session_id=s.id AND superseded_at IS NULL AND status='running')
             AND lower(hex(s.uuid)) NOT IN (SELECT value FROM json_each(?))
             AND c.provider NOT IN (SELECT value FROM json_each(?))
             ORDER BY c.provider='claude' DESC,s.updated_at DESC,s.id LIMIT 1",
        )
        .bind(serde_json::to_string(&excluded).map_err(encode)?)
        .bind(serde_json::to_string(offline).map_err(encode)?)
        .fetch_optional(&mut self.connection)
        .await?;
        let Some((uuid, raw, id, next)) = row else {
            return Ok(None);
        };
        let cursor = serde_json::from_str(&raw).map_err(decode)?;
        let native = Self::native_counts(&mut self.connection, id).await?;
        Ok(Some((
            uuid,
            raw,
            Backfill {
                cursor,
                next,
                native,
            },
        )))
    }

    pub async fn sync_tail(
        &mut self,
        uuid: Uuid,
        conversation: ConversationRef,
    ) -> Result<SyncTail> {
        if !self.locks.owned(uuid) || self.locks.reserved(uuid) {
            return Err(Error::Protocol(
                "Session is read-only in this window".into(),
            ));
        }
        let mut tx = self.connection.begin().await?;
        let (cid, complete, version, busy): (i64, bool, i64, bool) = sqlx::query_as(
            "SELECT c.id,s.history_complete,(SELECT coalesce(max(id),0) FROM turns WHERE session_id=s.id),
             EXISTS(SELECT 1 FROM turns WHERE session_id=s.id AND superseded_at IS NULL AND status='running')
             FROM sessions s JOIN conversations c ON c.id=s.active_conversation_id
             WHERE s.uuid=? AND NOT s.deleted AND c.provider=? AND c.native_id=?",
        )
        .bind(uuid)
        .bind(&conversation.provider)
        .bind(&conversation.native_id)
        .fetch_one(&mut *tx)
        .await?;
        if busy {
            return Err(Error::Protocol("Session is busy".into()));
        }
        let keys = sqlx::query_as(
            "SELECT native_turn_id,prompt,status FROM turns
             WHERE conversation_id=? AND superseded_at IS NULL ORDER BY seq",
        )
        .bind(cid)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(SyncTail {
            uuid,
            conversation,
            keys,
            complete,
            version,
        })
    }

    pub async fn append_history(
        &mut self,
        session: SessionId,
        tail: SyncTail,
        history: Vec<HistoricalTurn>,
    ) -> Result<(Vec<Turn>, usize, i64)> {
        let offset = tail.overlap(&history)?;
        let SyncTail {
            uuid,
            conversation,
            keys,
            complete,
            version,
        } = tail;
        let initial = keys.is_empty() && !complete;
        if offset == history.len() && !initial {
            return Ok((vec![], 0, 0));
        }
        let turns: Vec<_> = history
            .into_iter()
            .skip(offset)
            .map(|h| {
                let mut t = Turn::historical(RunId::session(session), h);
                t.origin = None;
                t
            })
            .collect();
        let _guard = blobs::guard(&self.blobs, false).await?;
        let changes = turns
            .iter()
            .map(|t| Boundary::imported(uuid, conversation.clone(), t.clone()))
            .collect();
        let changes = prepare(&self.blobs, self.media, changes).await?;
        let mut tx = self.connection.begin_with("BEGIN IMMEDIATE").await?;
        let (sid, cid, seq): (i64, i64, i64) = sqlx::query_as(
            "SELECT s.id,c.id,(SELECT coalesce(max(seq),0) FROM turns WHERE session_id=s.id AND superseded_at IS NULL AND seq>0)
             FROM sessions s JOIN conversations c ON c.id=s.active_conversation_id
             WHERE s.uuid=? AND NOT s.deleted AND c.provider=? AND c.native_id=?
             AND (SELECT coalesce(max(id),0) FROM turns WHERE session_id=s.id)=?
             AND NOT EXISTS(SELECT 1 FROM turns WHERE session_id=s.id AND superseded_at IS NULL AND status='running')",
        )
        .bind(uuid)
        .bind(&conversation.provider)
        .bind(&conversation.native_id)
        .bind(version)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::Protocol("History changed during sync, try again".into()))?;
        for (i, change) in changes.into_iter().enumerate() {
            change
                .insert(
                    &mut tx,
                    sid,
                    cid,
                    seq + 1 + i as i64,
                    Some(r#"{"source":"sync"}"#),
                )
                .await?;
        }
        if initial {
            sqlx::query(
                "UPDATE sessions SET history_complete=1,backfill_cursor=NULL WHERE id=? AND NOT EXISTS
                 (SELECT 1 FROM conversation_segments WHERE session_id=sessions.id)",
            )
            .bind(sid)
            .execute(&mut *tx)
            .await?;
        }
        let at = now() * 1000;
        let activity: i64 = if turns.is_empty() {
            0
        } else {
            sqlx::query_scalar(
                "UPDATE sessions SET activity=activity+?1,updated_at=?2,completed_at=?2,
                 last_result=(SELECT status FROM turns WHERE session_id=?3 AND superseded_at IS NULL ORDER BY seq DESC LIMIT 1)
                 WHERE id=?3 RETURNING activity",
            )
            .bind(turns.len() as i64)
            .bind(at)
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?
        };
        tx.commit().await?;
        Ok((turns, activity as usize, at))
    }
}
