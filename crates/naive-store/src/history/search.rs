use super::Store;
use naive_client::{SearchHit, SearchPage, TurnSearch, Uuid};

const CAP: usize = 64 << 10;

pub(super) fn prefix(text: &str) -> &str {
    &text[..text.floor_char_boundary(CAP)]
}

pub(super) fn append(body: &mut String, text: &str) {
    if text.is_empty() || body.len() == CAP {
        return;
    }
    if !body.is_empty() {
        body.push('\n');
    }
    body.push_str(&text[..text.floor_char_boundary(CAP - body.len())]);
}

impl Store {
    pub async fn search_turns(&mut self, search: TurnSearch) -> sqlx::Result<SearchPage> {
        let expression = search
            .query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .take(64)
            .map(|word| format!("\"{word}\"*"))
            .collect::<Vec<_>>()
            .join(" AND ");
        if expression.is_empty() || search.sessions.as_ref().is_some_and(Vec::is_empty) {
            return Ok(SearchPage::default());
        }
        let limit = search.limit.clamp(1, 100);
        let scope = search
            .sessions
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(super::encode)?;
        let rows = sqlx::query_as::<_, (Uuid, Uuid, i64, i64, String, bool, bool)>(
            "WITH hits AS MATERIALIZED (
                SELECT turns_fts.rowid AS id,s.uuid,t.uuid AS turn_uuid,t.seq,t.session_id,s.history_complete,
                  length(highlight(turns_fts,0,'[',']')) > length(turns_fts.prompt) AS in_prompt,
                  snippet(turns_fts,0,'','','',24) AS question,
                  snippet(turns_fts,1,'','','',24) AS answer
                FROM turns_fts JOIN turns t ON t.id=turns_fts.rowid
                JOIN sessions s ON s.id=t.session_id
                WHERE turns_fts MATCH ?1 AND NOT s.deleted
                AND t.status!='running' AND t.superseded_at IS NULL
                AND (?2 IS NULL OR s.uuid IN (SELECT unhex(value,'-') FROM json_each(?2)))
                ORDER BY turns_fts.rowid DESC LIMIT ?3 OFFSET ?4
            )
            SELECT uuid,turn_uuid,seq,
              (SELECT count(*) FROM turns newer WHERE newer.session_id=hits.session_id
               AND newer.superseded_at IS NULL AND newer.seq>hits.seq),
              substr(iif(in_prompt,question,answer),1,1024),in_prompt,history_complete FROM hits ORDER BY id DESC",
        )
        .bind(expression)
        .bind(scope)
        .bind(limit as i64 + 1)
        .bind(search.offset)
        .fetch_all(&mut self.connection)
        .await?;
        let has_more = rows.len() > limit;
        let matches = rows
            .into_iter()
            .take(limit)
            .map(
                |(uuid, turn_uuid, seq, offset, snippet, prompt, history_complete)| SearchHit {
                    uuid,
                    turn_uuid,
                    seq,
                    offset,
                    snippet,
                    match_in: if prompt { "prompt" } else { "body" }.into(),
                    history_complete,
                },
            )
            .collect();
        Ok(SearchPage { matches, has_more })
    }
}
