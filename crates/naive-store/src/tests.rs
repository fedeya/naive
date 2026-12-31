use super::*;
use naive_core::{
    AgentEvent, Anchor, Change, ContextWindow, ConversationRef, HistoricalTurn, ItemInfo,
    ItemSnapshot, ItemStatus, LastResult, NewRelation, Origin, Outcome, Record, RelationDirection,
    RelationQuery, RunId, SavedSession, SavedState, Segment, SessionMeta, Status, Summary, Turn,
    TurnSearch, Uuid, Workspace,
};

fn reference(provider: &str, native_id: &str) -> ConversationRef {
    ConversationRef {
        provider: provider.into(),
        native_id: native_id.into(),
    }
}

fn two_projects() -> SavedState {
    SavedState {
        sessions: vec![
            SavedSession {
                directory: "/work/app-1".into(),
                meta: SessionMeta {
                    project: Some("/work/app".into()),
                    title: Some("Review the API".into()),
                    conversation: Some(reference("codex", "a")),
                    options: [("model".to_owned(), "small".to_owned())].into(),
                    backend: None,
                    stage: Some("settled".into()),
                    links: [("issue:42".into(), "done".into())].into(),
                },
                pending: false,
                draft: "café 🍊".into(),
                previous_conversations: vec![],
                provider_options: Default::default(),
                anchor_item_id: Some("reply".into()),
                anchor: Some(Anchor {
                    turn: 2,
                    item: 1,
                    offset: 35,
                }),
                activity: 3,
                summary: Default::default(),
                anchor_window: None,
                updated_at: 123456789,
                uuid: Uuid::now_v7(),
                parent_uuid: None,
                context: Some(ContextWindow {
                    used: 84_000,
                    limit: 200_000,
                }),
                deleted: false,
            },
            SavedSession {
                directory: "/home/app".into(),
                meta: SessionMeta {
                    project: None,
                    title: None,
                    conversation: None,
                    options: [("model".to_owned(), "small".to_owned())].into(),
                    backend: Some("other".into()),
                    stage: None,
                    links: Default::default(),
                },
                pending: true,
                draft: "draft b".into(),
                previous_conversations: vec![],
                provider_options: Default::default(),
                anchor_item_id: None,
                anchor: None,
                activity: 0,
                summary: Default::default(),
                anchor_window: None,
                updated_at: 0,
                uuid: Uuid::now_v7(),
                parent_uuid: None,
                context: None,
                deleted: false,
            },
        ],
        active: Some(1),
        previous: Some(0),
    }
}

fn restore_workspace(state: &SavedState) -> Workspace {
    let mut ws = Workspace::default();
    for s in &state.sessions {
        ws.restore(
            s.directory.clone(),
            Record {
                uuid: Some(s.uuid),
                meta: s.meta.clone(),
                pending: s.pending,
                draft: s.draft.clone(),
                previous_conversations: s.previous_conversations.clone(),
                provider_options: s.provider_options.clone(),
                activity: s.activity,
                summary: s.summary,
                updated_at: s.updated_at,
                parent: None,
                context: s.context,
                deleted: s.deleted,
            },
        );
    }
    ws
}

fn save_workspace(ws: &Workspace) -> SavedState {
    SavedState {
        sessions: ws
            .sessions()
            .iter()
            .map(|s| SavedSession {
                uuid: s.uuid,
                parent_uuid: None,
                directory: s.directory.clone(),
                meta: s.meta.clone(),
                pending: s.setup.is_some(),
                draft: s.draft_for_save(),
                previous_conversations: s.previous_conversations.clone(),
                provider_options: s.provider_options.clone(),
                anchor: None,
                anchor_item_id: None,
                activity: s.activity,
                summary: s.summary,
                anchor_window: None,
                updated_at: s.updated_at,
                context: s.context,
                deleted: s.deleted,
            })
            .collect(),
        active: None,
        previous: None,
    }
}

async fn connect(dir: &Path) -> SqliteConnection {
    SqliteConnectOptions::new()
        .filename(dir.join("naive.db"))
        .create_if_missing(true)
        .connect()
        .await
        .unwrap()
}

async fn legacy_database(dir: &Path, version: i64) {
    let mut legacy = connect(dir).await;
    sqlx::raw_sql(include_str!("../migrations/001_sessions.sql"))
        .execute(&mut legacy)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO sessions(id, directory, draft, anchor_turn, anchor_item, anchor_offset)
         VALUES(0, CAST('/work/app' AS BLOB), 'next draft', 1, 2, 3);
         INSERT INTO conversations(id, session_id, provider, native_id)
         VALUES(42, 0, 'codex', 'original');
         UPDATE sessions SET active_conversation_id=42 WHERE id=0;
         UPDATE navigation SET active=0;",
    )
    .execute(&mut legacy)
    .await
    .unwrap();
    if version == 2 {
        sqlx::raw_sql(include_str!("../migrations/002_titles.sql"))
            .execute(&mut legacy)
            .await
            .unwrap();
        sqlx::query("UPDATE sessions SET title='Existing title'")
            .execute(&mut legacy)
            .await
            .unwrap();
    }
    legacy.close().await.unwrap();
}

#[tokio::test]
async fn version_two_adopts_migration_history_without_replaying_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 2).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = db.load().await.unwrap();
    assert_eq!(state.sessions[0].uuid.get_version_num(), 7);
    assert_eq!(state.sessions[0].parent_uuid, None);
    assert!(
        sqlx::query("UPDATE sessions SET uuid=NULL WHERE id=0")
            .execute(&mut db.connection)
            .await
            .is_err()
    );
    assert_eq!(state.sessions[0].title.as_deref(), Some("Existing title"));
    assert_eq!(state.sessions[0].draft, "next draft");
    assert_eq!(
        state.sessions[0].conversation,
        Some(reference("codex", "original"))
    );
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&mut db.connection)
            .await
            .unwrap();
    assert_eq!(
        applied,
        MIGRATOR.iter().map(|m| m.version).collect::<Vec<_>>()
    );
    drop(db);
    assert_eq!(
        Store::open(dir.path()).await.unwrap().load().await.unwrap(),
        state
    );
}

#[tokio::test]
async fn version_one_migrates_in_place_and_can_save_a_title_without_changing_the_thread() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 1).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    let before = db.load().await.unwrap();
    assert_eq!(before.active, Some(0));
    assert_eq!(before.sessions[0].title, None);
    assert_eq!(before.sessions[0].updated_at, 0);
    assert_eq!(before.sessions[0].draft, "next draft");
    assert_eq!(before.sessions[0].anchor.unwrap().offset, 3);
    assert_eq!(
        before.sessions[0].conversation,
        Some(reference("codex", "original"))
    );
    let mut after = db.load().await.unwrap();
    after.sessions[0].title = Some("Inspect the schema".into());
    db.save(&before, &after).await.unwrap();
    drop(db);
    assert_eq!(
        Store::open(dir.path()).await.unwrap().load().await.unwrap(),
        after
    );
}

#[tokio::test]
async fn claude_permissions_keep_their_meaning_under_the_shared_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut connection = connect(dir.path()).await;
    for migration in MIGRATOR.iter().filter(|m| m.version < 10) {
        sqlx::raw_sql(migration.sql.clone())
            .execute(&mut connection)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        r#"INSERT INTO sessions(id, directory, draft, backend, options) VALUES
         (0, x'2f', '', 'claude', '{"model":"opus","permissions":"manual"}'),
         (1, x'2f', '', NULL, '{"permissions":"acceptEdits"}'),
         (2, x'2f', '', NULL, '{"permissions":"bypassPermissions"}'),
         (3, x'2f', '', 'claude', '{"permissions":"plan"}'),
         (4, x'2f', '', 'other', '{"permissions":"manual"}'),
         (5, x'2f', '', 'claude', '{"model":"opus"}');
         INSERT INTO conversations(id, session_id, provider, native_id)
         VALUES(1, 1, 'claude', 'a'), (2, 2, 'other', 'b');
         UPDATE sessions SET active_conversation_id=id WHERE id IN (1, 2);"#,
    )
    .execute(&mut connection)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/010_claude_permissions.sql"))
        .execute(&mut connection)
        .await
        .unwrap();
    let options: Vec<String> = sqlx::query_scalar("SELECT options FROM sessions ORDER BY id")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    assert_eq!(
        options,
        [
            r#"{"model":"opus","permissions":"read-only"}"#,
            r#"{"permissions":"workspace"}"#,
            r#"{"permissions":"bypassPermissions"}"#,
            r#"{"permissions":"plan"}"#,
            r#"{"permissions":"manual"}"#,
            r#"{"model":"opus"}"#,
        ]
    );
}

#[tokio::test]
async fn migration_020_moves_antigravity_modes_to_permissions_without_overwriting_explicit_choices()
{
    let dir = tempfile::tempdir().unwrap();
    let mut connection = connect(dir.path()).await;
    for migration in MIGRATOR.iter().filter(|m| m.version < 20) {
        sqlx::raw_sql(migration.sql.clone())
            .execute(&mut connection)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        r#"INSERT INTO sessions(id, directory, draft, backend, options, provider_options) VALUES
         (0, x'2f', '', 'antigravity', '{"mode":"plan","permissions":"default"}', '{}'),
         (1, x'2f', '', NULL, '{"mode":"accept-edits","permissions":"default"}', '{}'),
         (2, x'2f', '', 'antigravity', '{"mode":"auto"}', '{}'),
         (3, x'2f', '', 'antigravity', '{"mode":"plan","permissions":"full"}', '{}'),
         (4, x'2f', '', 'antigravity', '{"mode":"default","model":"gemini-4-neon"}', '{}'),
         (5, x'2f', '', 'opencode', '{"mode":"plan","permissions":"default"}', '{}'),
         (6, x'2f', '', 'codex', '{"permissions":"workspace"}', '{"antigravity":{"mode":"plan","permissions":"default"}}'),
         (7, x'2f', '', 'codex', '{"permissions":"workspace"}', '{"antigravity":{"mode":"accept-edits","permissions":"full"}}'),
         (8, x'2f', '', NULL, '{"mode":"accept-edits"}', '{}'),
         (9, x'2f', '', NULL, '{"mode":"plan"}', '{}');
         INSERT INTO conversations(id, session_id, provider, native_id)
         VALUES(1, 1, 'antigravity', 'a');
         UPDATE sessions SET active_conversation_id=1 WHERE id=1;"#,
    )
    .execute(&mut connection)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/020_antigravity_permissions.sql"
    ))
    .execute(&mut connection)
    .await
    .unwrap();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT options, provider_options FROM sessions ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            (r#"{"permissions":"plan"}"#.into(), "{}".into()),
            (r#"{"permissions":"workspace"}"#.into(), "{}".into()),
            (r#"{"permissions":"auto"}"#.into(), "{}".into()),
            (r#"{"permissions":"full"}"#.into(), "{}".into()),
            (r#"{"model":"gemini-4-neon"}"#.into(), "{}".into()),
            (
                r#"{"mode":"plan","permissions":"default"}"#.into(),
                "{}".into()
            ),
            (
                r#"{"permissions":"workspace"}"#.into(),
                r#"{"antigravity":{"permissions":"plan"}}"#.into()
            ),
            (
                r#"{"permissions":"workspace"}"#.into(),
                r#"{"antigravity":{"permissions":"full"}}"#.into()
            ),
            (r#"{"permissions":"workspace"}"#.into(), "{}".into()),
            (r#"{"mode":"plan"}"#.into(), "{}".into()),
        ]
    );
}

#[tokio::test]
async fn failed_upgrade_rolls_back_the_legacy_import() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 1).await;
    let mut connection = connect(dir.path()).await;
    sqlx::query("ALTER TABLE sessions ADD COLUMN title TEXT")
        .execute(&mut connection)
        .await
        .unwrap();
    assert!(migrate(&mut connection).await.is_err());
    let tracked: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_schema WHERE name='_sqlx_migrations'")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert_eq!(tracked, 0);
    sqlx::query("ALTER TABLE sessions DROP COLUMN title")
        .execute(&mut connection)
        .await
        .unwrap();
    migrate(&mut connection).await.unwrap();
    let draft: String = sqlx::query_scalar("SELECT draft FROM sessions WHERE id=0")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(draft, "next draft");
}

#[tokio::test]
async fn switching_references_keeps_old_links_and_never_moves_a_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let first = two_projects();
    db.save(&SavedState::default(), &first).await.unwrap();
    let mut switched = db.load().await.unwrap();
    switched.sessions[0].previous_conversations.push(Segment {
        conversation: reference("codex", "a"),
        end: 3,
    });
    switched.sessions[0].conversation = Some(reference("another", "a"));
    db.save(&first, &switched).await.unwrap();
    assert_eq!(db.load().await.unwrap(), switched);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE session_id=0")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(count, 2);
    let mut collision = db.load().await.unwrap();
    collision.sessions[0].draft.clear();
    collision.sessions[1].conversation = Some(reference("codex", "a"));
    db.save(&switched, &collision).await.unwrap();
    collision.sessions[1].conversation = None;
    assert_eq!(db.load().await.unwrap(), collision);
    let switched = collision;
    let mut detached = db.load().await.unwrap();
    detached.sessions[0].previous_conversations.clear();
    detached.sessions[0].conversation = None;
    db.save(&switched, &detached).await.unwrap();
    assert_eq!(db.load().await.unwrap(), detached);
    db.save(&detached, &first).await.unwrap();
    assert_eq!(db.load().await.unwrap(), first);
}

#[tokio::test]
async fn newer_formats_fail_without_resetting_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    sqlx::query("PRAGMA user_version = 2147483647")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert!(Store::open(dir.path()).await.is_err());
    drop(db);
    assert!(Store::open(dir.path()).await.is_err());
    let mut c = connect(dir.path()).await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut c)
        .await
        .unwrap();
    assert_eq!(version, i64::from(i32::MAX));
}

#[tokio::test(start_paused = true)]
async fn open_requires_an_exclusive_lock_and_migrates_once_released() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 2).await;
    let other = private_file(&dir.path().join("naive.lock")).unwrap();
    let blocked = async || {
        let start = Instant::now();
        let err = Store::open(dir.path()).await.err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(err.to_string().contains("naive stop"));
        assert!(start.elapsed() >= LOCK_TIMEOUT);
    };
    other.try_lock_shared().unwrap();
    blocked().await;
    other.unlock().unwrap();
    other.try_lock().unwrap();
    blocked().await;
    other.unlock().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    assert_eq!(db.load().await.unwrap().sessions[0].draft, "next draft");
    let snapshot = read_sessions(dir.path()).await.unwrap();
    assert_eq!(snapshot[0].draft, "next draft");
}

#[tokio::test(start_paused = true)]
async fn changing_journal_mode_requires_the_exclusive_lock_even_on_the_current_schema() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).await.unwrap();
    db.connection.close().await.unwrap();
    drop(db._lock);

    let mut other = connect(dir.path()).await;
    sqlx::query("PRAGMA journal_mode = DELETE")
        .execute(&mut other)
        .await
        .unwrap();
    other.close().await.unwrap();

    let lock = private_file(&dir.path().join("naive.lock")).unwrap();
    lock.try_lock_shared().unwrap();
    assert!(
        matches!(Store::open(dir.path()).await, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    );
    lock.unlock().unwrap();

    let mut db = Store::open(dir.path()).await.unwrap();
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(mode, "wal");
}

#[tokio::test(start_paused = true)]
async fn only_one_workspace_can_open_a_data_directory_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Store::open(dir.path()).await.unwrap();
    first
        .save(&SavedState::default(), &two_projects())
        .await
        .unwrap();
    let err = Store::open(dir.path()).await.err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(err.to_string().contains("NAIVE_DATA_DIR"));
    assert_eq!(read_sessions(dir.path()).await.unwrap().len(), 2);
    drop(first);
    let mut second = Store::open(dir.path()).await.unwrap();
    assert_eq!(second.load().await.unwrap().sessions.len(), 2);
}

#[tokio::test]
async fn a_deleted_session_leaves_an_empty_row_and_its_id_is_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let initial = two_projects();
    db.save(&SavedState::default(), &initial).await.unwrap();
    let before = db.load().await.unwrap();
    let mut after = db.load().await.unwrap();
    after.sessions[1].deleted = true;
    let mut unsaved = two_projects().sessions.pop().unwrap();
    unsaved.directory = "/c".into();
    unsaved.draft = "never saved".into();
    unsaved.deleted = true;
    after.sessions.push(unsaved);
    db.save(&before, &after).await.unwrap();

    let before = db.load().await.unwrap();
    let mut after = db.load().await.unwrap();
    let mut added = two_projects().sessions.pop().unwrap();
    added.directory = "/new".into();
    added.draft = "new".into();
    after.sessions.push(added);
    after.active = Some(after.sessions.len() - 1);
    db.save(&before, &after).await.unwrap();

    let before = db.load().await.unwrap();
    let mut after = db.load().await.unwrap();
    after.sessions[0].deleted = true;
    db.save(&before, &after).await.unwrap();

    let rows: Vec<(i64, Vec<u8>, String, Option<String>)> = sqlx::query_as(
        "SELECT id, directory, draft, title FROM sessions WHERE deleted ORDER BY id",
    )
    .fetch_all(&mut db.connection)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [(0, vec![], "".into(), None), (1, vec![], "".into(), None)]
    );
    let conversations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(conversations, 0);
    drop(db);
    let loaded = Store::open(dir.path()).await.unwrap().load().await.unwrap();
    assert_eq!(loaded.sessions[loaded.active.unwrap()].draft, "new");
}

/// Text keeps the number of its byte, as in the databases from before rows
/// without text had a position of their own.
#[tokio::test]
async fn positions_in_a_long_text_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let initial = SavedState {
        sessions: vec![two_projects().sessions.pop().unwrap()],
        active: Some(0),
        previous: None,
    };
    db.save(&SavedState::default(), &initial).await.unwrap();
    drop(db);
    let bytes = [1, 8192, 8193, 8194, (1 << 20) + 1, (1 << 20) + 2];
    let mut offsets = vec![0];
    for byte in bytes {
        offsets.extend([0, 1, 999].map(|row| 0x2000_0000_0000_0000 | (byte as u64) << 16 | row));
        offsets.push(byte as u64);
    }
    offsets.push(i64::MAX as u64);
    for offset in offsets {
        let anchor = Anchor {
            turn: 0,
            item: 1,
            offset,
        };
        let mut store = Store::open(dir.path()).await.unwrap();
        let before = store.load().await.unwrap();
        let mut state = store.load().await.unwrap();
        state.sessions[0].anchor = Some(anchor);
        store.save(&before, &state).await.unwrap();
        drop(store);
        let mut conn = connect(dir.path()).await;
        let saved: i64 = sqlx::query_scalar("SELECT anchor_offset FROM sessions")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(saved, i64::try_from(offset).unwrap());
        conn.close().await.unwrap();
        let state = Store::open(dir.path()).await.unwrap().load().await.unwrap();
        assert_eq!(state.sessions[0].anchor, Some(anchor));
    }
}

#[tokio::test]
async fn existing_migration_checksums_are_verified_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET checksum=x'00' WHERE version=1")
        .execute(&mut db.connection)
        .await
        .unwrap();
    drop(db);
    assert!(Store::open(dir.path()).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn private_files_and_non_utf8_paths_round_trip() {
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("new");
    let mut db = Store::open(&root).await.unwrap();
    for path in [root.clone(), root.join("naive.db"), root.join("naive.lock")] {
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
    let mut state = two_projects();
    state.sessions[1].directory = std::ffi::OsStr::from_bytes(b"/home/\xff").into();
    db.save(&SavedState::default(), &state).await.unwrap();
    assert_eq!(db.load().await.unwrap(), state);
}

#[tokio::test]
async fn history_migrates_v16_and_separates_imports_from_new_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = connect(dir.path()).await;
    for m in MIGRATOR.iter().take_while(|m| m.version <= 16) {
        sqlx::raw_sql(m.sql.clone())
            .execute(&mut conn)
            .await
            .unwrap();
    }
    MIGRATOR.skip(&mut conn, Some(16)).await.unwrap();
    sqlx::query("ALTER TABLE sessions ALTER COLUMN uuid SET NOT NULL")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(0,x'61','legacy',?)")
        .bind(Uuid::now_v7())
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(1,x'62','existing',?)")
        .bind(Uuid::now_v7())
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO conversations(id,session_id,provider,native_id) VALUES(41,1,'codex','legacy');
        UPDATE sessions SET active_conversation_id=41 WHERE id=1;",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut db.connection)
            .await
            .unwrap(),
        20
    );
    let before = db.load().await.unwrap();
    let mut after = db.load().await.unwrap();
    after.sessions.extend(two_projects().sessions);
    db.save(&before, &after).await.unwrap();
    let flags: Vec<(bool, i64, bool)> = sqlx::query_as(
        "SELECT history_complete,backfill_next_seq,backfill_cursor IS NULL
                 FROM sessions
                 ORDER BY id",
    )
    .fetch_all(&mut db.connection)
    .await
    .unwrap();
    assert_eq!(
        flags,
        [
            (true, 0, true),
            (false, 0, false),
            (false, 0, false),
            (true, 0, true)
        ]
    );
    assert_eq!(db.load().await.unwrap().sessions[0].draft, "legacy");
    let columns = sqlx::query_scalar::<_, String>("SELECT name FROM pragma_index_list('turns')")
        .fetch_all(&mut db.connection)
        .await
        .unwrap();
    for indexed in ["session", "conversation", "parent"] {
        assert!(columns.contains(&format!("idx_turns_{indexed}")));
    }
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM pragma_foreign_key_list('turn_items') WHERE [from]='text_blob' AND [table]='blobs'").fetch_one(&mut db.connection).await.unwrap(),1);
}

#[tokio::test]
async fn history_blobs_and_active_sequences_survive_reopen_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut ws = Workspace::default();
    let session = ws.open("/work".into());
    let uuid = ws.get(session).unwrap().uuid;
    let origin = Origin(serde_json::json!({"kind":"plugin"}));
    let submit = ws
        .follow_up(session, "hello".into(), Some(origin.clone()))
        .unwrap();
    let run = submit.run;
    ws.apply(AgentEvent::turn(
        run,
        Change::Started(reference("codex", "a")),
    ));
    let started = save_workspace(&ws);
    db.save_history(
        &SavedState::default(),
        &started,
        vec![Boundary::capture(ws.get(session).unwrap()).unwrap()],
    )
    .await
    .unwrap();
    let (id, version, prompt, status, at): (i64, Uuid, String, String, i64) =
        sqlx::query_as("SELECT id,uuid,prompt,status,started_at FROM turns WHERE seq=1")
            .fetch_one(&mut db.connection)
            .await
            .unwrap();
    assert!(
        db.search_turns(search("hello"))
            .await
            .unwrap()
            .matches
            .is_empty()
    );
    assert_eq!(version.get_version_num(), 7);
    assert_eq!((prompt.as_str(), status.as_str()), ("hello", "running"));
    assert!(at > 0);
    db.save_history(
        &started,
        &started,
        vec![Boundary::capture(ws.get(session).unwrap()).unwrap()],
    )
    .await
    .unwrap();
    let identities: Vec<(Uuid, i64)> = sqlx::query_as("SELECT uuid,seq FROM turns")
        .fetch_all(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(identities, [(version, 1)]);
    let inline = "z".repeat(65536);
    let large = format!("{inline}é");
    let prefix = "x".repeat((4 << 20) - 1);
    for (i, text) in [
        inline.clone(),
        large.clone(),
        large.clone(),
        format!("{prefix}🍊"),
    ]
    .into_iter()
    .enumerate()
    {
        ws.apply(AgentEvent::turn(
            run,
            Change::Item(ItemSnapshot {
                id: i.to_string(),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some(text),
            }),
        ));
    }
    ws.apply(AgentEvent::Turn {
        run,
        change: Change::Finished(Outcome::Failed("oops".into())),
        joined_uuid: None,
        native_turn_id: None,
        duration_ms: Some(52),
    });
    db.save_history(
        &started,
        &save_workspace(&ws),
        vec![Boundary::capture(ws.get(session).unwrap()).unwrap()],
    )
    .await
    .unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).await.unwrap();
    let before = db.load().await.unwrap();
    let (page, missing) = db.history(uuid, session, i64::MAX, 10).await.unwrap();
    assert!(missing.is_none());
    let [turn] = page.turns.as_slice() else {
        panic!()
    };
    assert_eq!(
        db.search_turns(search("hello")).await.unwrap().matches[0].turn_uuid,
        version
    );
    assert_eq!(turn.duration_ms, Some(52));
    assert_eq!(turn.origin.as_ref(), Some(&origin));
    assert_eq!(
        turn.status,
        Status::Finished(Outcome::Failed("oops".into()))
    );
    assert_eq!(turn.items[0].text, inline);
    assert_eq!(turn.items[1].text, large);
    assert_eq!(turn.items[3].text, prefix);
    let hash = blake3::hash(large.as_bytes()).to_hex().to_string();
    let path = dir.path().join("blobs").join(&hash);
    let compressed = fs::read(&path).unwrap();
    assert_eq!(
        zstd::bulk::decompress(&compressed, large.len()).unwrap(),
        large.as_bytes()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            path.parent()
                .unwrap()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let items: Vec<(bool, bool, i64, bool)> = sqlx::query_as(
        "SELECT text IS NULL,text_blob IS NULL,text_bytes,truncated
                 FROM turn_items
                 WHERE data_json IS NULL AND created_at IS NOT NULL
                 ORDER BY ordinal",
    )
    .fetch_all(&mut db.connection)
    .await
    .unwrap();
    assert_eq!(
        items,
        [
            (false, true, 65536, false),
            (true, false, 65538, false),
            (true, false, 65538, false),
            (true, false, 4194303, true)
        ]
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM blobs JOIN turn_blobs USING(hash) WHERE kind='text'"
        )
        .fetch_one(&mut db.connection)
        .await
        .unwrap(),
        2
    );
    for missing in [false, true] {
        if missing {
            fs::remove_file(&path).unwrap();
        } else {
            fs::write(&path, b"corrupt").unwrap();
        }
        let (page, _) = db.history(uuid, session, i64::MAX, 10).await.unwrap();
        assert_eq!(page.turns[0].items[0].text, inline);
        assert!(page.turns[0].items[1].text.contains("unavailable"));
        assert_eq!(blobs::write(&db.blobs, large.as_bytes()).unwrap(), hash);
        assert_eq!(blobs::read(&db.blobs, &hash).unwrap(), large);
    }
    let insert = "INSERT INTO turns(uuid,session_id,seq,prompt,status,parent_turn_id) VALUES(?,0,1,'replacement','running',?)";
    assert!(
        sqlx::query(insert)
            .bind(Uuid::now_v7())
            .bind(id)
            .execute(&mut db.connection)
            .await
            .is_err()
    );
    sqlx::query("UPDATE turns SET superseded_at=1")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM turns_fts")
            .fetch_one(&mut db.connection)
            .await
            .unwrap(),
        0
    );
    sqlx::query(insert)
        .bind(Uuid::now_v7())
        .bind(id)
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert!(
        db.history(uuid, session, i64::MAX, 10)
            .await
            .unwrap()
            .0
            .turns
            .is_empty()
    );
    let blocked = db
        .blobs
        .join(blake3::hash(prefix.as_bytes()).to_hex().as_str());
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    let mut deleted = db.load().await.unwrap();
    deleted.sessions[0].deleted = true;
    let new_session = two_projects().sessions.pop().unwrap();
    let new_uuid = new_session.uuid;
    deleted.sessions.push(new_session);
    db.save(&before, &deleted).await.unwrap();
    assert!(db.keys.contains_key(&new_uuid));
    assert!(blocked.is_dir());
    assert!(!path.exists());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM blobs")
            .fetch_one(&mut db.connection)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT (SELECT count(*)
                 FROM turns),(SELECT count(*)
                 FROM turn_items),(SELECT count(*)
                 FROM turn_blobs)",
        )
        .fetch_one(&mut db.connection)
        .await
        .unwrap(),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn imported_media_is_tracked_and_backfill_sequences_decrease() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[0];
    let media = serde_json::json!({"thumbnail":{"graphic":"sample","rgba":"AAAA"}});
    db.set_media(Media {
        export: |key| {
            assert_eq!(key, "sample");
            Ok(Some(vec![1, 2, 3]))
        },
        restore: |payload| {
            assert_eq!(payload, [1, 2, 3]);
            Ok(())
        },
    });
    for next in [0, -1] {
        let mut info = ItemInfo::message(ItemStatus::Completed);
        info.data = media.clone().into();
        let turn = Turn::stored(
            RunId::session(s.id),
            HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                prompt: next.to_string(),
                duration_ms: None,
                outcome: Outcome::Completed,
                items: vec![ItemSnapshot {
                    id: "image".into(),
                    info,
                    text: None,
                }],
            },
            None,
        );
        db.backfill(
            s.uuid,
            reference("codex", "a"),
            next,
            (next == 0).then_some(Default::default()),
            vec![turn],
        )
        .await
        .unwrap();
    }
    let (page, missing) = db.history(s.uuid, s.id, i64::MAX, 5).await.unwrap();
    assert!(missing.is_none());
    assert_eq!(page.turns[0].items[0].info.data, media);
    for kind in ["image", "data"] {
        let hash: String = sqlx::query_scalar("SELECT hash FROM blobs WHERE kind=?")
            .bind(kind)
            .fetch_one(&mut db.connection)
            .await
            .unwrap();
        fs::remove_file(db.blobs.join(hash)).unwrap();
        let (restored, _) = db.history(s.uuid, s.id, i64::MAX, 5).await.unwrap();
        assert_eq!(restored.turns.len(), 2);
        assert_eq!(
            restored.turns[0].items[0].info.data.is_null(),
            kind == "data"
        );
    }
    let rows: Vec<(i64, String, bool, i64)> = sqlx::query_as(
        "SELECT t.seq,t.prompt,i.data_json IS NULL,count(b.hash)
         FROM turns t JOIN turn_items i ON i.turn_id=t.id JOIN turn_blobs b ON b.turn_id=t.id
         GROUP BY t.id ORDER BY t.seq",
    )
    .fetch_all(&mut db.connection)
    .await
    .unwrap();
    assert_eq!(rows, [(-1, "-1".into(), true, 2), (0, "0".into(), true, 2)]);
    assert_eq!(
        sqlx::query_as::<_, (bool, i64)>(
            "SELECT history_complete,backfill_next_seq FROM sessions WHERE id=0"
        )
        .fetch_one(&mut db.connection)
        .await
        .unwrap(),
        (true, -2)
    );
}

#[tokio::test]
async fn repeated_backfills_keep_shared_blobs_until_all_sessions_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    state.sessions[1].conversation = Some(reference("codex", "b"));
    first.save(&SavedState::default(), &state).await.unwrap();
    drop(first);
    let mut store = Store::open(dir.path()).await.unwrap();
    let ws = restore_workspace(&store.load().await.unwrap());
    let body = format!("shared {}🍊 tail", "é".repeat(32764));
    let hash = blake3::hash(body.as_bytes()).to_hex().to_string();
    for s in ws.sessions() {
        let thread = s.meta.conversation.as_ref().unwrap();
        let (_, pending) = store.history(s.uuid, s.id, i64::MAX, 1).await.unwrap();
        assert_eq!(pending.unwrap().next, 0);
        store
            .backfill(s.uuid, reference("codex", "removed"), 0, None, vec![])
            .await
            .unwrap();
        let make = || {
            Turn::stored(
                RunId::session(s.id),
                HistoricalTurn {
                    prompt: "entry".into(),
                    provider_change: None,
                    native_turn_id: Some("source".into()),
                    duration_ms: None,
                    outcome: Outcome::Completed,
                    items: vec![ItemSnapshot {
                        id: "item".into(),
                        info: ItemInfo::message(ItemStatus::Completed),
                        text: Some(body.clone()),
                    }],
                },
                None,
            )
        };
        store
            .backfill(
                s.uuid,
                thread.clone(),
                0,
                Some(Default::default()),
                vec![make()],
            )
            .await
            .unwrap();
        store
            .backfill(s.uuid, thread.clone(), 0, None, vec![make()])
            .await
            .unwrap();
        let (page, pending) = store.history(s.uuid, s.id, i64::MAX, 5).await.unwrap();
        assert_eq!(pending.unwrap().next, -1);
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.turns[0].native_turn_id.as_deref(), Some("source"));
    }
    let hits = store.search_turns(search("shared")).await.unwrap();
    assert_eq!(hits.matches.len(), 2);
    assert!(
        hits.matches
            .iter()
            .all(|h| !h.history_complete && h.match_in == "body")
    );
    assert!(
        store
            .search_turns(search("tail"))
            .await
            .unwrap()
            .matches
            .is_empty()
    );
    for i in 0..2 {
        let before = store.load().await.unwrap();
        state.sessions[i].deleted = true;
        store.save(&before, &state).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM turns_fts")
                .fetch_one(&mut store.connection)
                .await
                .unwrap(),
            1 - i as i64
        );
        assert_eq!(store.blobs.join(&hash).exists(), i == 0);
        if i == 0 {
            assert_eq!(blobs::read(&store.blobs, &hash).unwrap(), body);
        }
    }
}

fn external(prompt: &str, id: Option<&str>) -> HistoricalTurn {
    HistoricalTurn {
        prompt: prompt.into(),
        native_turn_id: id.map(str::to_owned),
        outcome: Outcome::Completed,
        provider_change: None,
        duration_ms: Some(77),
        items: vec![],
    }
}

#[tokio::test]
async fn sync_preserves_native_metadata_and_counts_repeated_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[0];
    let thread = s.meta.conversation.clone().unwrap();
    let make = |h| Turn::historical(RunId::session(s.id), h);
    let mut original = make(external("same", None));
    original.origin = Some(Origin(serde_json::json!({"kind":"test"})));
    original.handoff_context = Some("prior".into());
    let key = original.uuid;
    let failed = make(HistoricalTurn {
        outcome: Outcome::Failed("missing".into()),
        ..external("same", None)
    });
    let changes = [original, failed, make(external("same", None))]
        .into_iter()
        .map(|t| Boundary::imported(s.uuid, thread.clone(), t))
        .collect();
    db.save_history(&SavedState::default(), &state, changes)
        .await
        .unwrap();
    let mut history = vec![external("same", None); 2];
    for _ in 0..2 {
        let tail = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
        let (turns, _, _) = db
            .append_history(s.id, tail, history.clone())
            .await
            .unwrap();
        assert!(turns.is_empty());
        history.push(external("same", None));
    }
    history.push(external("after", Some("native")));
    for count in [2, 0] {
        let tail = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
        let (turns, _, _) = db
            .append_history(s.id, tail, history.clone())
            .await
            .unwrap();
        assert_eq!(turns.len(), count);
    }
    assert_eq!(
        db.search_turns(search("after"))
            .await
            .unwrap()
            .matches
            .len(),
        1
    );
    let tail = db.sync_tail(s.uuid, thread).await.unwrap();
    let (added, activity, at) = db
        .append_history(
            s.id,
            tail,
            vec![
                external("rewrite", Some("native")),
                external("last", Some("last")),
            ],
        )
        .await
        .unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(activity, 6);
    let (page, _) = db.history(s.uuid, s.id, i64::MAX, 0).await.unwrap();
    let first = &page.turns[0];
    assert_eq!(first.uuid, key);
    assert_eq!(first.duration_ms, Some(77));
    assert_eq!(first.handoff_context.as_deref(), Some("prior"));
    assert_eq!(first.origin.as_ref().unwrap().0["kind"], "test");
    let rows:Vec<i64>=sqlx::query_scalar("SELECT seq FROM turns WHERE meta_json='{\"source\":\"sync\"}' AND origin_json IS NULL ORDER BY seq").fetch_all(&mut db.connection).await.unwrap();
    assert_eq!(rows, [4, 5, 6]);
    let summary: (i64, i64, String) =
        sqlx::query_as("SELECT updated_at,completed_at,last_result FROM sessions WHERE id=0")
            .fetch_one(&mut db.connection)
            .await
            .unwrap();
    assert_eq!(summary, (at, at, "completed".into()));
}

#[tokio::test]
async fn incomplete_lists_providers_and_checks_running_without_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = two_projects();
    state.sessions[1].conversation = Some(reference("claude", "b"));
    let claude = state.sessions[1].uuid;
    let codex = state.sessions[0].uuid;
    let mut db = Store::open(dir.path()).await.unwrap();
    db.save(&SavedState::default(), &state).await.unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).await.unwrap();
    db.load().await.unwrap();
    let rows = db.incomplete().await.unwrap();
    assert!(rows.contains(&(claude, "claude".into())));
    assert!(rows.contains(&(codex, "codex".into())));
    let uuid = claude;
    let (raw, b) = db.backfill_state(uuid).await.unwrap().unwrap();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[1];
    let thread = s.meta.conversation.clone().unwrap();
    let make = || Turn::historical(RunId::session(s.id), external("one", None));
    assert!(
        db.backfill_if_idle(
            uuid,
            thread.clone(),
            b.next,
            Some(Default::default()),
            vec![make()],
            Some(&raw)
        )
        .await
        .unwrap()
    );
    let (raw, b) = db.backfill_state(uuid).await.unwrap().unwrap();
    assert_eq!(b.next, -1);
    sqlx::query("UPDATE turns SET status='running'")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(
        db.incomplete().await.unwrap(),
        [(codex, "codex".to_string())]
    );
    assert!(db.backfill_state(uuid).await.unwrap().is_none());
    assert!(
        !db.backfill_if_idle(uuid, thread.clone(), b.next, None, vec![make()], Some(&raw))
            .await
            .unwrap()
    );
    assert!(
        db.sync_tail(uuid, thread.clone())
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("busy")
    );
    sqlx::query("UPDATE turns SET status='completed'")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert!(
        db.backfill_if_idle(uuid, thread, b.next, None, vec![make()], Some(&raw))
            .await
            .unwrap()
    );
    let (page, remaining) = db.history(uuid, s.id, i64::MAX, 0).await.unwrap();
    assert_eq!(page.turns.len(), 2);
    assert!(remaining.is_none());
}

#[tokio::test]
async fn initial_sync_completes_an_empty_import_and_rejects_divergence() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[0];
    let thread = s.meta.conversation.as_ref().unwrap();
    let sync = || vec![external("first", None), external("last", None)];
    let initial = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
    let stale = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
    assert_eq!(
        db.append_history(s.id, initial, sync())
            .await
            .unwrap()
            .0
            .len(),
        2
    );
    let activity: i64 = sqlx::query_scalar("SELECT activity FROM sessions WHERE uuid=?")
        .bind(s.uuid)
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(activity as usize, s.activity);
    assert!(db.append_history(s.id, stale, sync()).await.is_err());
    let tail = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
    assert!(
        db.append_history(s.id, tail, vec![external("new", None)])
            .await
            .is_err()
    );
    let (page, remaining) = db.history(s.uuid, s.id, i64::MAX, 0).await.unwrap();
    assert_eq!(page.turns.len(), 2);
    assert!(remaining.is_none());
}

#[tokio::test]
async fn sync_matches_status_changes_and_steers_without_duplicating_them() {
    for (stored, reported, steer) in [
        (Outcome::Failed("lost".into()), Outcome::Completed, false),
        (Outcome::Interrupted, Outcome::Completed, false),
        (Outcome::Completed, Outcome::Interrupted, false),
        (Outcome::Completed, Outcome::Completed, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path()).await.unwrap();
        let state = two_projects();
        let ws = restore_workspace(&state);
        let s = &ws.sessions()[0];
        let thread = s.meta.conversation.clone().unwrap();
        let mut h = external("question", None);
        h.outcome = stored;
        if steer {
            let mut info = ItemInfo::message(ItemStatus::Completed);
            info.kind = "prompt".into();
            h.items.push(ItemSnapshot {
                id: "steer".into(),
                info,
                text: Some("also docs".into()),
            });
        }
        let changes = [external("first", None), h]
            .into_iter()
            .map(|turn| {
                Boundary::imported(
                    s.uuid,
                    thread.clone(),
                    Turn::historical(RunId::session(s.id), turn),
                )
            })
            .collect();
        db.save_history(&SavedState::default(), &state, changes)
            .await
            .unwrap();
        let mut history = vec![external("first", None), external("question", None)];
        history[1].outcome = reported;
        if steer {
            history.push(external("also docs", None));
        }
        let tail = db.sync_tail(s.uuid, thread.clone()).await.unwrap();
        assert!(
            db.append_history(s.id, tail, history.clone())
                .await
                .unwrap()
                .0
                .is_empty()
        );
        let origin = Origin(serde_json::json!({"kind":"legacy"}));
        history.push(external(&origin.attach("outside"), None));
        let tail = db.sync_tail(s.uuid, thread).await.unwrap();
        let (added, _, _) = db.append_history(s.id, tail, history).await.unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].origin, Some(origin));
    }
}

#[tokio::test]
async fn backfill_leaves_the_external_suffix_for_manual_sync() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[0];
    let thread = s.meta.conversation.clone().unwrap();
    db.save(&SavedState::default(), &state).await.unwrap();
    let turn = |prompt| Turn::historical(RunId::session(s.id), external(prompt, None));
    db.save_history(
        &state,
        &state,
        vec![Boundary::imported(s.uuid, thread.clone(), turn("in naive"))],
    )
    .await
    .unwrap();
    let history = vec![
        external("old", None),
        external("in naive", None),
        external("outside", None),
    ];
    for mut page in [
        vec![external("unrelated", None)],
        vec![external("in naive", None); 2],
    ] {
        assert!(
            db.trim_native(s.uuid, Some(&thread), &mut page)
                .await
                .is_err()
        );
    }
    let mut page = history.clone();
    db.trim_native(s.uuid, Some(&thread), &mut page)
        .await
        .unwrap();
    assert_eq!(page, &history[..1]);
    db.backfill(s.uuid, thread.clone(), 0, None, vec![turn("old")])
        .await
        .unwrap();
    let tail = db.sync_tail(s.uuid, thread).await.unwrap();
    let (added, _, _) = db.append_history(s.id, tail, history).await.unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].prompt, "outside");
}

#[tokio::test]
async fn sync_refuses_an_unloaded_reused_conversation_before_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    let s = &mut state.sessions[0];
    let thread = s.conversation.clone().unwrap();
    let uuid = s.uuid;
    s.activity = 5;
    s.previous_conversations = vec![
        Segment {
            conversation: thread.clone(),
            end: 2,
        },
        Segment {
            conversation: reference("claude", "b"),
            end: 4,
        },
    ];
    db.save(&SavedState::default(), &state).await.unwrap();
    assert!(db.sync_tail(uuid, thread).await.is_err());
    assert_eq!(db.load().await.unwrap().sessions[0].activity, 5);
}

#[tokio::test]
async fn corrupt_cursor_only_fails_its_own_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    state.sessions[1].conversation = Some(reference("claude", "expired"));
    db.save(&SavedState::default(), &state).await.unwrap();
    sqlx::query("UPDATE sessions SET backfill_cursor='{' WHERE id=1")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(db.incomplete().await.unwrap().len(), 2);
    assert!(db.backfill_state(state.sessions[1].uuid).await.is_err());
    assert!(
        db.backfill_state(state.sessions[0].uuid)
            .await
            .unwrap()
            .is_some()
    );
}

fn search(query: &str) -> TurnSearch {
    TurnSearch {
        query: query.into(),
        sessions: None,
        limit: 20,
        offset: 0,
    }
}

#[tokio::test]
async fn history_search_migrates_v17_and_quotes_user_input() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = connect(dir.path()).await;
    for m in MIGRATOR.iter().take_while(|m| m.version <= 17) {
        sqlx::raw_sql(m.sql.clone())
            .execute(&mut conn)
            .await
            .unwrap();
    }
    MIGRATOR.skip(&mut conn, Some(17)).await.unwrap();
    let uuid = Uuid::now_v7();
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(0,x'61','',?)")
        .bind(uuid)
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO turns(id,uuid,session_id,seq,prompt,status,superseded_at) VALUES
      (1,randomblob(16),0,-2,'foo-bar src/lib.rs #275','interrupted',NULL),
      (2,randomblob(16),0,1,'foo bar comillas a:b C++ NOT OR AND','completed',NULL),
      (3,randomblob(16),0,2,'foo','running',NULL),
      (4,randomblob(16),0,3,'foo','completed',1);
      INSERT INTO turn_items(turn_id,ordinal,item_id,kind,status,title,text) VALUES
      (1,0,'a','message','completed','','Décision éclairée'),
      (1,1,'b','command','completed','','secret'),
      (1,2,'c','prompt','completed','','continuation');",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT sqlite_compileoption_used('ENABLE_FTS5')")
            .fetch_one(&mut db.connection)
            .await
            .unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM turns_fts")
            .fetch_one(&mut db.connection)
            .await
            .unwrap(),
        2
    );
    for q in [
        "foo-bar",
        "src/lib.rs",
        "#275",
        "\"comillas\"",
        "a:b",
        "C++",
        "NOT",
        "OR",
        "AND",
        "De\u{301}cision",
        "continuation",
    ] {
        assert!(
            !db.search_turns(search(q)).await.unwrap().matches.is_empty(),
            "{q}"
        );
    }
    for q in ["*", "", "  ", "secret", "\0\""] {
        assert!(db.search_turns(search(q)).await.unwrap().matches.is_empty());
    }
    let hit = db
        .search_turns(search("decision Écl"))
        .await
        .unwrap()
        .matches
        .pop()
        .unwrap();
    assert_eq!((hit.uuid, hit.seq, hit.offset), (uuid, -2, 2));
    assert_eq!(hit.match_in, "body");
    assert!(hit.snippet.contains("Décision"));
    for (offset, seq) in [(0, 1), (1, -2)] {
        let mut q = search("foo");
        q.limit = 1;
        q.offset = offset;
        q.sessions = Some(vec![uuid]);
        let page = db.search_turns(q).await.unwrap();
        assert_eq!(page.matches.len(), 1);
        assert_eq!(page.matches[0].seq, seq);
        assert_eq!(page.matches[0].match_in, "prompt");
        assert_eq!(page.has_more, offset == 0);
    }
    for scope in [vec![], vec![Uuid::now_v7()]] {
        let mut q = search("foo");
        q.sessions = Some(scope);
        assert!(db.search_turns(q).await.unwrap().matches.is_empty());
    }
    sqlx::query("DELETE FROM turns WHERE id=1")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT rowid FROM turns_fts")
            .fetch_all(&mut db.connection)
            .await
            .unwrap(),
        [2]
    );
}

#[tokio::test]
async fn search_keeps_recent_matches_ahead_of_late_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let ws = restore_workspace(&db.load().await.unwrap());
    let s = &ws.sessions()[0];
    let thread = s.meta.conversation.clone().unwrap();
    let make = |q| Turn::historical(RunId::session(s.id), external(q, None));
    let latest = make("match today");
    let uuid = latest.uuid;
    db.save_history(
        &state,
        &state,
        vec![Boundary::imported(s.uuid, thread.clone(), latest)],
    )
    .await
    .unwrap();
    db.backfill(
        s.uuid,
        thread,
        0,
        None,
        (0..150).map(|_| make("match before")).collect(),
    )
    .await
    .unwrap();
    let mut query = search("match");
    query.limit = 100;
    let page = db.search_turns(query).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.matches.len(), 100);
    assert_eq!(page.matches[0].turn_uuid, uuid);
    for (offset, hit) in page.matches.iter().enumerate() {
        assert_eq!(hit.offset, offset as i64);
    }
}

#[tokio::test]
async fn search_repetitive_bodies_on_a_full_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    db.save(&SavedState::default(), &two_projects())
        .await
        .unwrap();
    sqlx::raw_sql("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<100)
        INSERT INTO turns(uuid,session_id,seq,prompt,status) SELECT randomblob(16),0,x,'question','completed' FROM n;
        INSERT INTO turns_fts(rowid,prompt,body) SELECT id,prompt,replace(hex(zeroblob(8192)),'0','the ') FROM turns;")
        .execute(&mut db.connection).await.unwrap();
    let mut query = search("the");
    query.limit = 100;
    let start = std::time::Instant::now();
    let page = db.search_turns(query).await.unwrap();
    eprintln!("100 × 64 KiB search: {:?}", start.elapsed());
    assert_eq!(page.matches.len(), 100);
    assert!(
        page.matches
            .iter()
            .all(|hit| hit.match_in == "body" && hit.snippet.contains("the"))
    );
}

#[tokio::test]
async fn search_normalizes_indexed_text_and_skips_leading_variation_selectors() {
    use unicode_normalization::UnicodeNormalization;

    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let ws = restore_workspace(&db.load().await.unwrap());
    let s = &ws.sessions()[0];
    let korean = "한국".nfd().collect::<String>();
    let mut history = external(&format!("⚠️Warning Việt Nam {korean}"), None);
    history.items.push(ItemSnapshot {
        id: "reply".into(),
        info: ItemInfo::message(ItemStatus::Completed),
        text: Some("がんばる".nfd().collect()),
    });
    db.backfill(
        s.uuid,
        s.meta.conversation.clone().unwrap(),
        0,
        None,
        vec![Turn::historical(RunId::session(s.id), history)],
    )
    .await
    .unwrap();
    for query in ["Viet", &korean, "⚠️Warning", "Warning", "がんばる"] {
        let page = db.search_turns(search(query)).await.unwrap();
        assert_eq!(page.matches.len(), 1, "{query}");
        let hit = &page.matches[0];
        if query == "がんばる" {
            assert_eq!(hit.match_in, "body");
            assert_eq!(hit.snippet, "がんばる");
        } else {
            assert_eq!(hit.match_in, "prompt", "{query}");
            assert_eq!(hit.snippet, "⚠️Warning Việt Nam 한국");
        }
    }
}

fn relation(from: Uuid, to: Uuid, kind: &str) -> NewRelation {
    NewRelation {
        from,
        to,
        kind: kind.into(),
        data: None,
    }
}

fn about(sessions: &[Uuid]) -> RelationQuery {
    RelationQuery {
        sessions: sessions.to_vec(),
        ..Default::default()
    }
}

/// Two sessions, with turns 1 and 2 in the first and turn 3 in the second.
async fn related_store(dir: &Path) -> (Store, SavedState, [Uuid; 3]) {
    let mut db = Store::open(dir).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let turns = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    for (id, uuid) in turns.iter().enumerate() {
        sqlx::query(
            "INSERT INTO turns(id,uuid,session_id,seq,prompt,status) VALUES(?1,?2,?3,?1,'p','completed')",
        )
        .bind(id as i64 + 1)
        .bind(uuid)
        .bind(id as i64 / 2)
        .execute(&mut db.connection)
        .await
        .unwrap();
    }
    (db, state, turns)
}

async fn count_relations(db: &mut Store) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM turn_relations")
        .fetch_one(&mut db.connection)
        .await
        .unwrap()
}

#[tokio::test]
async fn turn_relations_migrate_v18_and_keep_saved_turns() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = connect(dir.path()).await;
    for m in MIGRATOR.iter().take_while(|m| m.version <= 18) {
        sqlx::raw_sql(m.sql.clone())
            .execute(&mut conn)
            .await
            .unwrap();
    }
    MIGRATOR.skip(&mut conn, Some(18)).await.unwrap();
    let (session, turn) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(0,x'61','',?)")
        .bind(session)
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO turns(id,uuid,session_id,seq,prompt,status) VALUES(1,?,0,1,'kept','completed')")
        .bind(turn)
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(version, 20);
    assert_eq!(db.turn_relations(about(&[session])).await.unwrap(), []);
    let saved = db.relate_turns(relation(turn, turn, "kept")).await.unwrap();
    assert_eq!(saved.unwrap().from_session, session);
}

#[tokio::test]
async fn turn_relations_round_trip_by_turn_session_direction_and_kind() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, state, [first, second, third]) = related_store(dir.path()).await;
    let [one, two] = [state.sessions[0].uuid, state.sessions[1].uuid];
    let mut made = relation(first, third, "made");
    made.data = Some(serde_json::json!({"n": [1, "é"]}));
    let saved = db.relate_turns(made).await.unwrap().unwrap();
    assert_eq!((saved.from_turn, saved.from_session), (first, one));
    assert_eq!((saved.to_turn, saved.to_session), (third, two));
    assert_eq!(saved.data, Some(serde_json::json!({"n": [1, "é"]})));
    assert!(saved.created_at > 0);
    let again = db.relate_turns(relation(first, third, "made")).await;
    assert_eq!(again.unwrap(), Some(saved.clone()), "keeps data and time");
    let mut replaced = relation(first, third, "made");
    replaced.data = Some(serde_json::json!(2));
    let replaced = db.relate_turns(replaced).await.unwrap().unwrap();
    assert_eq!(replaced.data, Some(serde_json::json!(2)));
    assert_eq!(replaced.created_at, saved.created_at);
    db.relate_turns(relation(third, second, "told"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(count_relations(&mut db).await, 2);

    for unknown in [
        relation(first, Uuid::now_v7(), "made"),
        relation(Uuid::now_v7(), first, "made"),
    ] {
        assert_eq!(db.relate_turns(unknown).await.unwrap(), None);
    }

    use RelationDirection::*;
    for (turns, sessions, direction, kind, expected) in [
        (vec![third], vec![], Both, None, vec!["made", "told"]),
        (vec![third], vec![], Incoming, None, vec!["made"]),
        (vec![third], vec![], Outgoing, None, vec!["told"]),
        (
            vec![first, second],
            vec![],
            Both,
            None,
            vec!["made", "told"],
        ),
        (vec![], vec![one], Outgoing, None, vec!["made"]),
        (vec![first], vec![two], Incoming, None, vec!["made"]),
        (vec![], vec![one, two], Both, Some("told"), vec!["told"]),
        (vec![], vec![one], Both, Some("other"), vec![]),
        (vec![], vec![], Both, None, vec![]),
        (vec![Uuid::now_v7()], vec![], Both, None, vec![]),
    ] {
        let query = RelationQuery {
            turns,
            sessions,
            direction,
            kind: kind.map(Into::into),
            ..Default::default()
        };
        let found = db.turn_relations(query).await.unwrap();
        let kinds = found.iter().map(|r| r.kind.as_str()).collect::<Vec<_>>();
        assert_eq!(kinds, expected);
    }

    sqlx::query("UPDATE turns SET superseded_at=1 WHERE id=3")
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(db.turn_relations(about(&[one])).await.unwrap(), []);
    let hidden = db.relate_turns(relation(first, third, "made")).await;
    assert_eq!(hidden.unwrap(), None);
}

#[tokio::test]
async fn relations_that_could_not_be_read_back_are_refused_before_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _, [first, _, third]) = related_store(dir.path()).await;
    let nested =
        |depth| (0..depth).fold(serde_json::json!(1), |inner, _| serde_json::json!([inner]));
    let text = |bytes| serde_json::json!("x".repeat(bytes - 2));
    for data in [nested(NewRelation::MAX_DEPTH), text(NewRelation::MAX_DATA)] {
        let mut kept = relation(first, third, "kept");
        kept.data = Some(data.clone());
        let saved = db.relate_turns(kept).await.unwrap().unwrap();
        assert_eq!(saved.data, Some(data));
    }
    let query = || RelationQuery {
        turns: vec![first],
        ..Default::default()
    };
    let before = db.turn_relations(query()).await.unwrap();
    for (kind, data) in [
        ("kept", Some(nested(NewRelation::MAX_DEPTH + 1))),
        ("kept", Some(nested(130))),
        ("kept", Some(text(NewRelation::MAX_DATA + 1))),
        ("", None),
        (&*"k".repeat(NewRelation::MAX_KIND + 1), None),
    ] {
        let mut refused = relation(first, third, kind);
        refused.data = data;
        assert!(db.relate_turns(refused).await.is_err());
        assert_eq!(db.turn_relations(query()).await.unwrap(), before);
    }
}

#[tokio::test]
async fn turn_relations_come_in_bounded_pages() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, state, _) = related_store(dir.path()).await;
    let total = RelationQuery::MAX_LIMIT + 1;
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?)
         INSERT INTO turn_relations(from_turn_id,to_turn_id,kind,created_at)
         SELECT 1,3,'k'||x,x/2 FROM n",
    )
    .bind(total as i64)
    .execute(&mut db.connection)
    .await
    .unwrap();
    let page = async |limit, offset| {
        let mut query = about(&[state.sessions[0].uuid]);
        (query.limit, query.offset) = (limit, offset);
        let found = db.turn_relations(query).await.unwrap();
        found.into_iter().map(|r| r.kind).collect::<Vec<_>>()
    };
    let kinds = |from: usize, to: usize| (from..=to).map(|i| format!("k{i}")).collect::<Vec<_>>();
    assert_eq!(page(3, 0).await, kinds(1, 3));
    assert_eq!(page(3, 3).await, kinds(4, 6));
    assert_eq!(page(usize::MAX, 0).await, kinds(1, total - 1));
    assert_eq!(page(500, 500).await, kinds(total, total));
    assert_eq!(page(500, 501).await, kinds(1, 0));
    let default = db.turn_relations(about(&[state.sessions[0].uuid])).await;
    assert_eq!(default.unwrap().len(), 200);
}

#[tokio::test]
async fn deleting_either_session_removes_its_turn_relations() {
    for deleted in [0, 1] {
        let dir = tempfile::tempdir().unwrap();
        let (mut db, state, [first, second, third]) = related_store(dir.path()).await;
        db.relate_turns(relation(first, third, "across"))
            .await
            .unwrap();
        db.relate_turns(relation(first, second, "within"))
            .await
            .unwrap();
        let mut after = two_projects();
        for (new, old) in after.sessions.iter_mut().zip(&state.sessions) {
            new.uuid = old.uuid;
        }
        after.sessions[deleted].deleted = true;
        db.save(&state, &after).await.unwrap();
        assert_eq!(count_relations(&mut db).await, deleted as i64);
        let gone = db.relate_turns(relation(first, third, "across")).await;
        assert_eq!(gone.unwrap(), None);
        let broken = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut db.connection)
            .await
            .unwrap();
        assert!(broken.is_empty());
    }
}

#[tokio::test]
async fn reserved_sessions_still_allow_relating_turns() {
    let dir = tempfile::tempdir().unwrap();
    let (owner, state, [first, _, third]) = related_store(dir.path()).await;
    let _turn = reserve_turn(dir.path(), state.sessions[0].uuid).unwrap();
    drop(owner);
    let mut reopened = Store::open(dir.path()).await.unwrap();
    reopened.load().await.unwrap();
    let saved = reopened.relate_turns(relation(first, third, "seen")).await;
    assert!(saved.unwrap().is_some());
    let query = about(&[state.sessions[1].uuid]);
    assert_eq!(reopened.turn_relations(query).await.unwrap().len(), 1);
    assert_eq!(count_relations(&mut reopened).await, 1);
}

#[tokio::test]
async fn turn_relations_use_indexes_for_lookups_and_cascades() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _, [first, _, _]) = related_store(dir.path()).await;
    sqlx::raw_sql(
        "WITH RECURSIVE n(x) AS (SELECT 10 UNION ALL SELECT x+1 FROM n WHERE x<20009)
         INSERT INTO turns(id,uuid,session_id,seq,prompt,status)
         SELECT x,randomblob(16),x%2,x,'p','completed' FROM n;
         INSERT INTO turn_relations(from_turn_id,to_turn_id,kind,created_at)
         SELECT id,id+1,'next',id FROM turns WHERE id BETWEEN 10 AND 20008;",
    )
    .execute(&mut db.connection)
    .await
    .unwrap();
    for sql in [
        "DELETE FROM turn_relations WHERE from_turn_id=1",
        "DELETE FROM turn_relations WHERE to_turn_id=1",
        crate::history::FIND,
    ] {
        let plan: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
                .fetch_all(&mut db.connection)
                .await
                .unwrap();
        for (.., step) in plan {
            let table = step.strip_prefix("SCAN ").unwrap_or_default();
            assert!(
                !["turn_relations", "r", "p", "turns", "f", "t"]
                    .contains(&table.split(' ').next().unwrap()),
                "{step}"
            );
        }
    }
    db.relate_turns(relation(first, first, "self"))
        .await
        .unwrap();
    let query = RelationQuery {
        turns: vec![first],
        ..Default::default()
    };
    let start = std::time::Instant::now();
    assert_eq!(db.turn_relations(query).await.unwrap().len(), 1);
    eprintln!("lookup among 20,000 relations: {:?}", start.elapsed());
    let start = std::time::Instant::now();
    sqlx::query("DELETE FROM turns WHERE session_id=1")
        .execute(&mut db.connection)
        .await
        .unwrap();
    eprintln!("cascade over 10,000 turns: {:?}", start.elapsed());
    assert_eq!(count_relations(&mut db).await, 1);
}

#[tokio::test]
async fn turn_relations_are_readable_during_an_open_write() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, state, [first, _, third]) = related_store(dir.path()).await;
    db.relate_turns(relation(first, third, "before"))
        .await
        .unwrap();
    let reader = db.search_reader();
    let mut writing = db.connection.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("UPDATE turn_relations SET kind='after'")
        .execute(&mut *writing)
        .await
        .unwrap();
    let query = || about(&[state.sessions[0].uuid]);
    let found = reader.turn_relations(query()).await.unwrap();
    assert_eq!(found[0].kind, "before");
    writing.commit().await.unwrap();
    let found = reader.turn_relations(query()).await.unwrap();
    assert_eq!(found[0].kind, "after");
}

#[tokio::test]
async fn batched_history_loads_multi_turn_items_and_media_in_order_and_surfaces_corrupt_data_blobs()
{
    use std::sync::Mutex;
    static RESTORED: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let ws = restore_workspace(&state);
    let s = &ws.sessions()[0];
    let thread = s.meta.conversation.clone().unwrap();

    RESTORED.lock().unwrap().clear();
    db.set_media(Media {
        export: |key| Ok(Some(format!("img:{key}").into_bytes())),
        restore: |bytes| {
            RESTORED.lock().unwrap().push(bytes.to_vec());
            Ok(())
        },
    });

    let (empty_page, _) = db.history(s.uuid, s.id, i64::MAX, 10).await.unwrap();
    assert!(empty_page.turns.is_empty());

    let backfilled = Turn::stored(
        RunId::session(s.id),
        HistoricalTurn {
            provider_change: None,
            native_turn_id: Some("bf0".into()),
            duration_ms: Some(5),
            prompt: "backfilled".into(),
            items: vec![ItemSnapshot {
                id: "bf-i0".into(),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some("older body".into()),
            }],
            outcome: Outcome::Completed,
        },
        None,
    );
    db.backfill(s.uuid, thread.clone(), 0, None, vec![backfilled])
        .await
        .unwrap();

    let mut turns = Vec::new();
    for t in 0..4 {
        let mut items = Vec::new();
        if t != 1 {
            for o in 0..3 {
                let mut info = ItemInfo::message(ItemStatus::Completed);
                if t == 2 && o == 1 {
                    info.data = serde_json::json!({
                        "thumbnail": { "graphic": "pic-a", "rgba": "AAAA" }
                    })
                    .into();
                }
                items.push(ItemSnapshot {
                    id: format!("t{t}-i{o}"),
                    info,
                    text: Some(format!("turn {t} item {o}")),
                });
            }
        }
        turns.push(Turn::stored(
            RunId::session(s.id),
            HistoricalTurn {
                provider_change: None,
                native_turn_id: Some(format!("n{t}")),
                duration_ms: Some(10 + t as u64),
                prompt: format!("prompt {t}"),
                items,
                outcome: Outcome::Completed,
            },
            None,
        ));
    }
    let changes = turns
        .into_iter()
        .map(|turn| Boundary::imported(s.uuid, thread.clone(), turn))
        .collect();
    db.save_history(&state, &state, changes).await.unwrap();

    let (page, missing) = db.history(s.uuid, s.id, i64::MAX, 10).await.unwrap();
    assert!(missing.is_none());
    assert_eq!(page.turns.len(), 5);
    assert_eq!(page.turns[0].prompt, "backfilled");
    assert_eq!(page.turns[0].items[0].text, "older body");
    for (t, turn) in page.turns[1..].iter().enumerate() {
        assert_eq!(turn.prompt, format!("prompt {t}"));
        let texts: Vec<_> = turn.items.iter().map(|i| i.text.as_str()).collect();
        if t == 1 {
            assert!(texts.is_empty());
        } else {
            assert_eq!(
                texts,
                [
                    format!("turn {t} item 0"),
                    format!("turn {t} item 1"),
                    format!("turn {t} item 2")
                ]
            );
        }
    }
    assert_eq!(
        page.turns[3].items[1].info.data["thumbnail"]["graphic"],
        "pic-a"
    );
    assert_eq!(*RESTORED.lock().unwrap(), vec![b"img:pic-a".to_vec()]);

    let data_hash: String = sqlx::query_scalar("SELECT hash FROM blobs WHERE kind='data'")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    let blob_path = db.blobs.join(&data_hash);
    fs::write(&blob_path, b"corrupt-zstd").unwrap();
    assert!(db.history(s.uuid, s.id, i64::MAX, 10).await.is_err());

    let bad_json = b"not json";
    let bad_hash = blobs::write(&db.blobs, bad_json).unwrap();
    sqlx::query("INSERT INTO blobs(hash,kind,bytes,created_at) VALUES(?,'data',?,1)")
        .bind(&bad_hash)
        .bind(bad_json.len() as i64)
        .execute(&mut db.connection)
        .await
        .unwrap();
    sqlx::query("UPDATE turn_items SET data_blob=? WHERE data_blob=?")
        .bind(&bad_hash)
        .bind(&data_hash)
        .execute(&mut db.connection)
        .await
        .unwrap();
    assert!(db.history(s.uuid, s.id, i64::MAX, 10).await.is_err());

    fs::remove_file(db.blobs.join(&bad_hash)).unwrap();
    let (missing_ok, _) = db.history(s.uuid, s.id, i64::MAX, 10).await.unwrap();
    assert!(missing_ok.turns[3].items[1].info.data.is_null());
}

#[tokio::test]
async fn consolidated_save_updates_writable_and_reserved_sessions_accurately() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    let parent_uuid = state.sessions[0].uuid;
    state.sessions[1].parent_uuid = Some(parent_uuid);
    db.save(&SavedState::default(), &state).await.unwrap();

    let before = db.load().await.unwrap();
    let mut after = db.load().await.unwrap();
    let s = &mut after.sessions[1];
    s.parent_uuid = None;
    s.directory = "/moved/app".into();
    s.project = Some("/moved".into());
    s.pending = false;
    s.draft = "updated draft".into();
    s.title = Some("Consolidated title".into());
    s.activity = 5;
    s.updated_at = 999_999;
    s.stage = Some("active".into());
    s.options.insert("model".into(), "large".into());
    s.backend = Some("claude".into());
    s.links.insert("pr:1".into(), "open".into());
    s.context = Some(ContextWindow {
        used: 1200,
        limit: 8000,
    });
    s.provider_options
        .insert("codex".into(), [("effort".into(), "high".into())].into());
    s.conversation = Some(reference("claude", "conv-1"));
    s.summary = Summary {
        result: Some(LastResult::Completed),
        completed_at: 999_999,
        read_at: 500_000,
    };
    s.anchor = Some(Anchor {
        turn: 4,
        item: 2,
        offset: 10,
    });
    s.anchor_item_id = Some("item-2".into());
    s.anchor_window = Some(6);
    db.save(&before, &after).await.unwrap();
    assert_eq!(db.load().await.unwrap(), after);

    let reserved_uuid = after.sessions[0].uuid;
    let _turn = reserve_turn(dir.path(), reserved_uuid).unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).await.unwrap();
    let before = db.load().await.unwrap();
    let mut attempt = db.load().await.unwrap();
    attempt.sessions[0].draft = "blocked".into();
    attempt.sessions[0].title = Some("blocked title".into());
    attempt.sessions[0].summary.read_at = 777;
    attempt.sessions[0].summary.result = Some(LastResult::Completed);
    attempt.sessions[0].anchor = Some(Anchor {
        turn: 1,
        item: 0,
        offset: 0,
    });
    db.save(&before, &attempt).await.unwrap();
    let loaded = db.load().await.unwrap();
    assert_eq!(loaded.sessions[0].draft, "café 🍊");
    assert_eq!(loaded.sessions[0].title.as_deref(), Some("Review the API"));
    assert_eq!(loaded.sessions[0].summary.read_at, 777);
    assert_eq!(
        loaded.sessions[0].summary.result,
        Some(LastResult::Completed)
    );
    assert_eq!(
        loaded.sessions[0].anchor,
        Some(Anchor {
            turn: 1,
            item: 0,
            offset: 0,
        })
    );
}

#[tokio::test]
async fn draft_and_anchor_edits_preserve_other_columns_and_sessions_on_reopen() {
    use naive_core::{Navigation, SavedPosition, SessionEdit};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    store.save(&SavedState::default(), &state).await.unwrap();
    let mut previous = store
        .load()
        .await
        .unwrap()
        .sessions
        .into_iter()
        .map(|s| (s.uuid, s))
        .collect();
    let first = state.sessions[0].uuid;
    let second = state.sessions[1].uuid;
    sqlx::raw_sql("CREATE TEMP TRIGGER protect_meta BEFORE UPDATE OF title, options, links, activity, last_result, provider_options, updated_at ON sessions BEGIN SELECT RAISE(ABORT,'unexpected metadata update'); END;
 CREATE TEMP TRIGGER protect_second BEFORE UPDATE ON sessions WHEN OLD.id=1 BEGIN SELECT RAISE(ABORT,'unrelated session updated'); END;
 CREATE TEMP TRIGGER protect_position BEFORE UPDATE OF anchor_offset ON sessions BEGIN SELECT RAISE(ABORT,'draft rewrote anchor'); END;").execute(&mut store.connection).await.unwrap();
    state.sessions[0].draft = "π 🦀".into();
    store
        .save_edits(
            &mut previous,
            vec![(
                first,
                SessionEdit {
                    draft: Some(state.sessions[0].draft.clone()),
                    ..Default::default()
                },
            )],
            None,
            vec![],
        )
        .await
        .unwrap();
    sqlx::raw_sql("DROP TRIGGER protect_position; CREATE TEMP TRIGGER protect_draft BEFORE UPDATE OF draft ON sessions BEGIN SELECT RAISE(ABORT,'anchor rewrote draft'); END;").execute(&mut store.connection).await.unwrap();
    let anchor = Some(Anchor {
        turn: 3,
        item: 2,
        offset: 0x2000_0000_0001_0007,
    });
    state.sessions[0].anchor = anchor;
    state.sessions[0].anchor_item_id = None;
    state.sessions[0].anchor_window = Some(14);
    state.active = Some(0);
    state.previous = Some(1);
    store
        .save_edits(
            &mut previous,
            vec![(
                first,
                SessionEdit {
                    position: Some(SavedPosition {
                        anchor,
                        item_id: None,
                        window: Some(14),
                    }),
                    ..Default::default()
                },
            )],
            Some(Navigation {
                active: Some(first),
                previous: Some(second),
            }),
            vec![],
        )
        .await
        .unwrap();
    drop(store);
    assert_eq!(
        Store::open(dir.path()).await.unwrap().load().await.unwrap(),
        state
    );
}

#[tokio::test]
async fn missing_target_does_not_abort_other_session_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    store.save(&SavedState::default(), &state).await.unwrap();
    let mut previous = store
        .load()
        .await
        .unwrap()
        .sessions
        .into_iter()
        .map(|s| (s.uuid, s))
        .collect();
    let edit = |text: &str| naive_core::SessionEdit {
        draft: Some(text.to_owned()),
        ..Default::default()
    };
    store
        .save_edits(
            &mut previous,
            vec![
                (Uuid::now_v7(), edit("missing")),
                (state.sessions[0].uuid, edit("kept")),
            ],
            None,
            vec![],
        )
        .await
        .unwrap();
    state.sessions[0].draft = "kept".into();
    assert_eq!(store.load().await.unwrap(), state);
}
