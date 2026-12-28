use super::Store;
use naive_client::{SearchHit, SearchPage, TurnSearch, Uuid};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const CAP: usize = 64 << 10;

pub(super) fn prefix(text: &str) -> String {
    let mut prompt = String::new();
    append(&mut prompt, text);
    prompt
}

pub(super) fn append(body: &mut String, text: &str) {
    if text.is_empty() || body.len() == CAP {
        return;
    }
    if !body.is_empty() {
        body.push('\n');
    }
    let remaining = CAP - body.len();
    let prefix = &text[..text.floor_char_boundary(remaining)];
    if prefix.is_ascii() {
        body.push_str(prefix);
        return;
    }
    for c in prefix.nfc() {
        if body.len() + c.len_utf8() > CAP {
            break;
        }
        body.push(c);
    }
}

#[derive(Clone)]
pub struct SearchReader(pub(super) sqlx::SqlitePool);

impl Store {
    pub fn search_reader(&self) -> SearchReader {
        self.search.clone()
    }

    pub async fn search_turns(&self, search: TurnSearch) -> sqlx::Result<SearchPage> {
        self.search.search_turns(search).await
    }
}

fn separator(c: char) -> bool {
    !c.is_alphanumeric() && !is_combining_mark(c)
}

fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn location(text: &str, words: &[String]) -> Option<usize> {
    let mut end = 0;
    for token in text.split_inclusive(separator) {
        end += token.len();
        let token = token.trim_start_matches(is_combining_mark);
        if token.starts_with(char::is_alphanumeric) {
            let matches = if token.is_ascii() {
                words.iter().any(|word| {
                    token
                        .get(..word.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(word))
                })
            } else {
                let normalized = fold(token);
                words.iter().any(|word| normalized.starts_with(word))
            };
            if matches {
                return Some(end - token.len());
            }
        }
    }
    None
}

fn excerpt(text: &str, pos: usize) -> String {
    let start = text[..pos]
        .char_indices()
        .rev()
        .nth(69)
        .map_or(0, |(i, _)| i);
    text[start..].chars().take(240).collect()
}

#[derive(sqlx::FromRow)]
struct Match {
    uuid: Uuid,
    turn_uuid: Uuid,
    seq: i64,
    offset: i64,
    prompt: String,
    body: String,
    history_complete: bool,
}

impl SearchReader {
    pub(crate) fn new(path: &std::path::Path) -> Self {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .pragma("query_only", "ON");
        Self(
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_lazy_with(options),
        )
    }

    pub async fn search_turns(&self, search: TurnSearch) -> sqlx::Result<SearchPage> {
        let normalized = search.query.nfc().collect::<String>();
        let words = normalized
            .split(separator)
            .map(|word| word.trim_start_matches(is_combining_mark))
            .filter(|w| w.starts_with(char::is_alphanumeric))
            .take(64)
            .collect::<Vec<_>>();
        if words.is_empty() || search.sessions.as_ref().is_some_and(Vec::is_empty) {
            return Ok(SearchPage::default());
        }
        let expression = words
            .iter()
            .map(|word| format!("\"{word}\"*"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let words = words.into_iter().map(fold).collect::<Vec<_>>();
        let limit = search.limit.clamp(1, 100);
        let scope = search
            .sessions
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(super::encode)?;
        let rows = sqlx::query_as::<_, Match>(
            "WITH hits AS MATERIALIZED (
                SELECT t.id,s.uuid,t.uuid AS turn_uuid,t.seq,t.session_id,s.history_complete,s.updated_at
                FROM turns_fts JOIN turns t ON t.id=turns_fts.rowid
                JOIN sessions s ON s.id=t.session_id
                WHERE turns_fts MATCH ?1 AND NOT s.deleted
                AND t.status!='running' AND t.superseded_at IS NULL
                AND (?2 IS NULL OR s.uuid IN (SELECT unhex(value,'-') FROM json_each(?2)))
                ORDER BY s.updated_at DESC,t.seq DESC,t.id DESC LIMIT ?3 OFFSET ?4
            )
            SELECT uuid,turn_uuid,seq,
              (SELECT count(*) FROM turns newer WHERE newer.session_id=hits.session_id
               AND newer.superseded_at IS NULL AND newer.seq>hits.seq) AS offset,
              prompt,body,history_complete
            FROM hits CROSS JOIN turns_fts ON turns_fts.rowid=hits.id
            ORDER BY updated_at DESC,seq DESC,id DESC",
        )
        .bind(expression)
        .bind(scope)
        .bind(limit as i64 + 1)
        .bind(search.offset)
        .fetch_all(&self.0)
        .await?;
        tokio::task::spawn_blocking(move || {
            let has_more = rows.len() > limit;
            let matches = rows
                .into_iter()
                .take(limit)
                .map(|row| {
                    let (match_in, snippet) = if let Some(pos) = location(&row.prompt, &words) {
                        ("prompt", excerpt(&row.prompt, pos))
                    } else {
                        (
                            "body",
                            excerpt(&row.body, location(&row.body, &words).unwrap_or(0)),
                        )
                    };
                    SearchHit {
                        uuid: row.uuid,
                        turn_uuid: row.turn_uuid,
                        seq: row.seq,
                        offset: row.offset,
                        snippet,
                        match_in: match_in.into(),
                        history_complete: row.history_complete,
                    }
                })
                .collect();
            SearchPage { matches, has_more }
        })
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))
    }
}

#[tokio::test]
async fn search_snapshot_is_read_only_and_does_not_hold_up_saves() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut snapshot = db.search_reader().0.begin().await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>("PRAGMA query_only")
            .fetch_one(&mut *snapshot)
            .await
            .unwrap()
    );
    let count = "SELECT count(*) FROM sessions";
    assert_eq!(
        sqlx::query_scalar::<_, i64>(count)
            .fetch_one(&mut *snapshot)
            .await
            .unwrap(),
        0
    );
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(0,x'61','',randomblob(16))")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(count)
            .fetch_one(&mut db.connection)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(count)
            .fetch_one(&mut *snapshot)
            .await
            .unwrap(),
        0
    );
}
