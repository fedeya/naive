use super::*;
use naive_client::{
    Action, Anchor, App, Command, ConversationRef, Effect, Msg, SavedSession, SavedState,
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
                directory: "/work/app".into(),
                title: Some("Review the API".into()),
                draft: "café 🍊".into(),
                conversation: Some(reference("codex", "a")),
                anchor: Some(Anchor {
                    turn: 2,
                    item: 1,
                    offset: 35,
                }),
            },
            SavedSession {
                directory: "/home/app".into(),
                title: None,
                draft: "draft b".into(),
                conversation: None,
                anchor: None,
            },
        ],
        active: Some(1),
        previous: Some(0),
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
async fn failed_upgrade_rolls_back_the_legacy_import() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 1).await;
    let mut connection = connect(dir.path()).await;
    // Simulate a conflicting local change that prevents migration 2.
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
async fn reopening_restores_navigation_drafts_and_lazy_loading() {
    let dir = tempfile::tempdir().unwrap();
    let saved = two_projects();
    {
        let mut db = Store::open(dir.path()).await.unwrap();
        db.save(&SavedState::default(), &saved).await.unwrap();
    }
    let mut db = Store::open(dir.path()).await.unwrap();
    let (mut app, first) = App::restore(db.load().await.unwrap());
    assert_eq!(app.update(Msg::Command(first)).effect, Effect::None);
    assert_eq!(app.saved_state(), saved);
    assert_eq!(app.current().unwrap().draft, "draft b");
    let request = app.update(Msg::Command(Command::Alternate));
    let session = app.current().unwrap().id;
    assert_eq!(
        request.effect,
        Effect::Agent(Action::LoadHistory {
            session,
            conversation: reference("codex", "a")
        })
    );
    assert_eq!(app.current().unwrap().draft, "café 🍊");
    assert_eq!(app.anchor(session), saved.sessions[0].anchor);
    assert_eq!(app.dispatch(Command::Submit), Effect::None);
}

#[tokio::test]
async fn sessions_in_one_directory_reopen_with_separate_threads_and_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = two_projects();
    state.sessions[1].directory = state.sessions[0].directory.clone();
    state.sessions[1].conversation = Some(reference("codex", "b"));
    Store::open(dir.path())
        .await
        .unwrap()
        .save(&SavedState::default(), &state)
        .await
        .unwrap();
    let loaded = Store::open(dir.path()).await.unwrap().load().await.unwrap();
    let (mut app, first) = App::restore(loaded);
    assert_eq!(app.saved_state(), state);
    for (command, thread, draft) in [
        (first, "b", "draft b"),
        (Command::Alternate, "a", "café 🍊"),
    ] {
        let Effect::Agent(Action::LoadHistory { conversation, .. }) = app.dispatch(command) else {
            panic!("expected a separate history request");
        };
        assert_eq!(conversation.native_id, thread);
        assert_eq!(app.current().unwrap().draft, draft);
    }
}

#[tokio::test]
async fn switching_references_keeps_old_links_and_rolls_back_cross_session_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let first = two_projects();
    db.save(&SavedState::default(), &first).await.unwrap();
    let mut switched = two_projects();
    switched.sessions[0].conversation = Some(reference("another", "a"));
    db.save(&first, &switched).await.unwrap();
    assert_eq!(db.load().await.unwrap(), switched);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE session_id=0")
        .fetch_one(&mut db.connection)
        .await
        .unwrap();
    assert_eq!(count, 2);
    let mut collision = two_projects();
    collision.sessions[0].draft.clear();
    collision.sessions[1].conversation = Some(reference("codex", "a"));
    assert!(db.save(&switched, &collision).await.is_err());
    assert_eq!(db.load().await.unwrap(), switched);
    let mut detached = two_projects();
    detached.sessions[0].conversation = None;
    db.save(&switched, &detached).await.unwrap();
    assert_eq!(db.load().await.unwrap(), detached);
    db.save(&detached, &first).await.unwrap();
    assert_eq!(db.load().await.unwrap(), first);
}

#[tokio::test]
async fn second_writer_and_newer_formats_fail_without_resetting_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    assert!(
        matches!(Store::open(dir.path()).await, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    );
    sqlx::query("PRAGMA user_version = 2147483647")
        .execute(&mut db.connection)
        .await
        .unwrap();
    drop(db);
    assert!(Store::open(dir.path()).await.is_err());
    let mut c = connect(dir.path()).await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut c)
        .await
        .unwrap();
    assert_eq!(version, i64::from(i32::MAX));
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
