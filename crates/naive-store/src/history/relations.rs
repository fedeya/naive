use super::{SearchReader, Store, decode, encode, now_millis};
use naive_core::{NewRelation, RelationDirection, RelationQuery, TurnRelation, Uuid};
use sqlx::{Error, Result};

macro_rules! relations {
    ($with:literal, $filter:literal) => {
        concat!(
            $with,
            "SELECT f.uuid AS from_turn,fs.uuid AS from_session,
             t.uuid AS to_turn,ts.uuid AS to_session,r.kind,r.data_json,r.created_at
             FROM turn_relations r
             JOIN turns f ON f.id=r.from_turn_id JOIN sessions fs ON fs.id=f.session_id
             JOIN turns t ON t.id=r.to_turn_id JOIN sessions ts ON ts.id=t.session_id
             WHERE ",
            $filter
        )
    };
}

pub(crate) const FIND: &str = relations!(
    "WITH anchors AS MATERIALIZED (
         SELECT id FROM turns WHERE uuid IN (SELECT unhex(value,'-') FROM json_each(?1))
         UNION
         SELECT id FROM turns WHERE session_id IN (
             SELECT id FROM sessions WHERE uuid IN (SELECT unhex(value,'-') FROM json_each(?2)))
     ),
     page AS MATERIALIZED (
         SELECT r.id FROM turn_relations r
         JOIN turns f ON f.id=r.from_turn_id JOIN sessions fs ON fs.id=f.session_id
         JOIN turns t ON t.id=r.to_turn_id JOIN sessions ts ON ts.id=t.session_id
         WHERE r.id IN (
             SELECT p.id FROM anchors CROSS JOIN turn_relations p ON p.from_turn_id=anchors.id
             WHERE ?3 AND (?5 IS NULL OR p.kind=?5)
             UNION
             SELECT p.id FROM anchors CROSS JOIN turn_relations p ON p.to_turn_id=anchors.id
             WHERE ?4 AND (?5 IS NULL OR p.kind=?5)
         )
         AND f.superseded_at IS NULL AND t.superseded_at IS NULL
         AND NOT fs.deleted AND NOT ts.deleted
         ORDER BY r.created_at,r.id LIMIT ?6 OFFSET ?7
     ) ",
    "r.id IN (SELECT id FROM page) ORDER BY r.created_at,r.id"
);

#[derive(sqlx::FromRow)]
struct Row {
    from_turn: Uuid,
    from_session: Uuid,
    to_turn: Uuid,
    to_session: Uuid,
    kind: String,
    data_json: Option<String>,
    created_at: i64,
}

impl Row {
    fn relation(self) -> Result<TurnRelation> {
        Ok(TurnRelation {
            from_turn: self.from_turn,
            from_session: self.from_session,
            to_turn: self.to_turn,
            to_session: self.to_session,
            kind: self.kind,
            data: self
                .data_json
                .map(|s| s.parse())
                .transpose()
                .map_err(decode)?,
            created_at: self.created_at,
        })
    }
}

impl Store {
    /// Return `None` unless both turns are stored. Saving the same pair and
    /// kind again keeps the first time and replaces the data only when given.
    /// Data that could not be read back is an error before anything is written.
    /// The sessions can belong to other clients, since no turn changes.
    pub async fn relate_turns(&mut self, relation: NewRelation) -> Result<Option<TurnRelation>> {
        let data = relation
            .data_json()
            .map_err(|reason| Error::Encode(reason.into()))?;
        let id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO turn_relations(from_turn_id,to_turn_id,kind,data_json,created_at)
             SELECT f.id,t.id,?3,?4,?5
             FROM turns f JOIN sessions fs ON fs.id=f.session_id,
             turns t JOIN sessions ts ON ts.id=t.session_id
             WHERE f.uuid=?1 AND t.uuid=?2
             AND f.superseded_at IS NULL AND t.superseded_at IS NULL
             AND NOT fs.deleted AND NOT ts.deleted
             ON CONFLICT(from_turn_id,to_turn_id,kind)
             DO UPDATE SET data_json=coalesce(excluded.data_json,data_json)
             RETURNING id",
        )
        .bind(relation.from)
        .bind(relation.to)
        .bind(relation.kind)
        .bind(data)
        .bind(now_millis())
        .fetch_optional(&mut self.connection)
        .await?;
        let Some(id) = id else {
            return Ok(None);
        };
        sqlx::query_as::<_, Row>(relations!("", "r.id=?"))
            .bind(id)
            .fetch_optional(&mut self.connection)
            .await?
            .map(Row::relation)
            .transpose()
    }

    pub async fn turn_relations(&self, query: RelationQuery) -> Result<Vec<TurnRelation>> {
        self.search.turn_relations(query).await
    }
}

impl SearchReader {
    /// One page, oldest first, with the relations of any of these turns or sessions.
    pub async fn turn_relations(&self, query: RelationQuery) -> Result<Vec<TurnRelation>> {
        if query.turns.is_empty() && query.sessions.is_empty() {
            return Ok(vec![]);
        }
        let direction = query.direction;
        let limit = query.limit.clamp(1, RelationQuery::MAX_LIMIT);
        let rows = sqlx::query_as::<_, Row>(FIND)
            .bind(serde_json::to_string(&query.turns).map_err(encode)?)
            .bind(serde_json::to_string(&query.sessions).map_err(encode)?)
            .bind(direction != RelationDirection::Incoming)
            .bind(direction != RelationDirection::Outgoing)
            .bind(query.kind)
            .bind(limit as i64)
            .bind(query.offset)
            .fetch_all(&self.0)
            .await?;
        tokio::task::spawn_blocking(move || rows.into_iter().map(Row::relation).collect())
            .await
            .map_err(|e| Error::Protocol(e.to_string()))?
    }
}
