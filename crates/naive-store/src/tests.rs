use super::*;
use naive_client::{
    Action, AgentEvent, Anchor, App, Change, Command, ContextWindow, ConversationRef, Effect,
    HistoricalTurn, Msg, Outcome, RunId, SavedSession, SavedState, Uuid,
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
                project: Some("/work/app".into()),
                pending: false,
                title: Some("Review the API".into()),
                draft: "café 🍊".into(),
                previous_conversations: vec![],
                provider_options: Default::default(),
                conversation: Some(reference("codex", "a")),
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
                options: [("model".to_owned(), "small".to_owned())].into(),
                backend: None,
                uuid: naive_client::Uuid::now_v7(),
                parent_uuid: None,
                stage: Some("settled".into()),
                links: [("issue:42".into(), "done".into())].into(),
                context: Some(naive_client::ContextWindow {
                    used: 84_000,
                    limit: 200_000,
                }),
                deleted: false,
            },
            SavedSession {
                directory: "/home/app".into(),
                project: None,
                pending: true,
                title: None,
                draft: "draft b".into(),
                previous_conversations: vec![],
                provider_options: Default::default(),
                conversation: None,
                anchor_item_id: None,
                anchor: None,
                activity: 0,
                summary: Default::default(),
                anchor_window: None,
                updated_at: 0,
                options: [("model".to_owned(), "small".to_owned())].into(),
                backend: Some("other".into()),
                uuid: naive_client::Uuid::now_v7(),
                parent_uuid: None,
                stage: None,
                links: Default::default(),
                context: None,
                deleted: false,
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
async fn reopening_restores_navigation_drafts_and_lazy_loading() {
    let dir = tempfile::tempdir().unwrap();
    let saved = two_projects();
    {
        let mut db = Store::open(dir.path()).await.unwrap();
        db.save(&SavedState::default(), &saved).await.unwrap();
    }
    let mut db = Store::open(dir.path()).await.unwrap();
    let (mut app, first) = App::restore(db.load().await.unwrap());
    let first = app.update(Msg::Command(first)).effect;
    assert_eq!(first, Effect::Connect("other".into(), None));
    assert_eq!(app.saved_state(), saved);
    assert_eq!(app.current().unwrap().draft, "draft b");
    let request = app.update(Msg::Command(Command::Alternate));
    let session = app.current().unwrap().id;
    assert_eq!(
        request.effect,
        Effect::Agent(Action::LoadHistory {
            follow: false,
            session,
            directory: "/work/app-1".into(),
            cursor: None,
            limit: 0,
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
async fn switching_references_keeps_old_links_and_never_moves_a_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let first = two_projects();
    db.save(&SavedState::default(), &first).await.unwrap();
    let mut switched = db.load().await.unwrap();
    switched.sessions[0]
        .previous_conversations
        .push(naive_client::Segment {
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
async fn migrations_wait_for_running_clients_and_older_clients_keep_the_database() {
    let dir = tempfile::tempdir().unwrap();
    legacy_database(dir.path(), 2).await;
    let other = private_file(&dir.path().join("naive.lock")).unwrap();
    let blocked = async || {
        let start = Instant::now();
        assert!(
            matches!(Store::open(dir.path()).await, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        );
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

#[tokio::test]
async fn several_clients_can_create_the_database_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Store::open(dir.path());
    let (a, b, c) = tokio::join!(open(), open(), open());
    for db in [a, b, c] {
        assert!(db.unwrap().load().await.unwrap().sessions.is_empty());
    }
}

#[tokio::test]
async fn interleaved_remote_sessions_keep_local_rows_and_locks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut writer = Client::open(tmp.path()).await;
    writer.app.open("/a".into());
    writer.app.workspace_mut().restore_on_host(
        Some("lab".into()),
        "/remote".into(),
        Default::default(),
    );
    writer.save().await;
    let mut other = Client::open(tmp.path()).await;
    other.app.open("/b".into());
    other.save().await;
    writer.sync().await;
    writer.save().await;
    assert!(writer.app.read_only(writer.app.sessions()[2].id));
    drop(other);
    writer.edit(2, "private");
    writer.save().await;
    let mut reader = Client::open(tmp.path()).await;
    assert_eq!(reader.drafts(), ["", "private"]);
    assert!(reader.app.read_only(reader.app.sessions()[1].id));
    writer.edit(2, "changed");
    writer.save().await;
    reader.sync().await;
    assert_eq!(reader.drafts(), ["", "changed"]);
    drop(writer);
    reader.edit(1, "claimed");
    reader.save().await;
    let reopened = Client::open(tmp.path()).await;
    assert_eq!(reopened.drafts(), ["", "claimed"]);
    assert!(reopened.app.read_only(reopened.app.sessions()[1].id));
}

struct Client {
    db: Store,
    app: App,
    saved: SavedState,
}

impl Client {
    async fn open(dir: &Path) -> Self {
        let mut db = Store::open(dir).await.unwrap();
        let (mut app, first) = App::restore(db.load().await.unwrap());
        app.locks = Some(Box::new(db.locks()));
        let saved = app.saved_state();
        app.update(Msg::Command(first));
        Self { db, app, saved }
    }

    async fn save(&mut self) {
        let state = self.app.saved_state();
        self.db.save(&self.saved, &state).await.unwrap();
        self.saved = state;
    }

    async fn sync(&mut self) -> Effect {
        let rows = self.db.poll().await.unwrap().expect("another client wrote");
        self.app.update(Msg::Synced(rows)).effect
    }

    fn edit(&mut self, index: usize, text: &str) {
        self.app.dispatch(Command::SetDraft {
            session: self.app.sessions()[index].id,
            text: text.into(),
        });
    }

    fn drafts(&self) -> Vec<&str> {
        self.app
            .sessions()
            .iter()
            .map(|s| s.draft.as_str())
            .collect()
    }

    fn agent(&mut self, run: RunId, change: Change) {
        self.app.update(Msg::Agent(AgentEvent::turn(run, change)));
    }
}

#[tokio::test]
async fn clients_creating_sessions_together_keep_both_and_see_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    let mut b = Client::open(dir.path()).await;
    a.app.open("/a".into());
    a.edit(0, "from a");
    b.app.open("/b".into());
    b.edit(0, "from b");
    a.save().await;
    b.save().await;
    a.sync().await;
    b.sync().await;
    assert_eq!(a.drafts(), ["from a", "from b"]);
    assert_eq!(b.drafts(), ["from b", "from a"]);
    a.save().await;
    b.save().await;
    assert_eq!(a.db.poll().await.unwrap(), None);
    assert_eq!(b.db.poll().await.unwrap(), None);

    let mut c = Client::open(dir.path()).await;
    assert_eq!(c.drafts(), ["from a", "from b"]);
    a.edit(0, "a again");
    b.edit(0, "b again");
    b.save().await;
    a.save().await;
    c.sync().await;
    assert_eq!(c.drafts(), ["a again", "b again"]);
}

#[tokio::test]
async fn clients_importing_one_conversation_together_can_both_keep_saving() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    let mut b = Client::open(dir.path()).await;
    for client in [&mut a, &mut b] {
        let shared = naive_client::NewSession {
            conversation: Some(reference("codex", "shared")),
            backend: Some("codex".into()),
            ..Default::default()
        };
        let (token, _) = client.app.launch("/work".into(), shared).unwrap();
        client.app.update(Msg::Resolved(token, Ok("/work".into())));
        assert!(client.app.take_launched()[0].1.is_ok());
    }
    a.save().await;
    b.save().await;
    b.edit(0, "still saved");
    b.save().await;
    let saved = Client::open(dir.path()).await.saved.sessions;
    assert_eq!(saved[0].conversation, Some(reference("codex", "shared")));
    assert_eq!(saved[1].conversation, None);
    assert_eq!(saved[1].draft, "still saved");
}

#[test]
fn steering_only_probes_the_lock_for_a_running_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    let provider = app.backend(session).to_owned();
    app.update(Msg::BackendCapabilities(
        provider.clone(),
        naive_client::Capabilities {
            history: true,
            interrupt: true,
            respond: true,
            steer: true,
        },
    ));
    let locks = Locks::new(dir.path()).unwrap();
    locks.reset([(app.current().unwrap().uuid, 1)]);
    app.locks = Some(Box::new(locks));
    assert!(!app.steerable(session));
    assert!(
        dir.path()
            .join("sessions")
            .read_dir()
            .unwrap()
            .next()
            .is_none()
    );

    app.dispatch(Command::SetDraft {
        session,
        text: "start".into(),
    });
    let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
        panic!("expected a turn");
    };
    app.update(Msg::Agent(AgentEvent::turn(
        submission.run,
        Change::Started(reference(&provider, "thread")),
    )));
    assert!(app.steerable(session));

    let observer = Locks::new(dir.path()).unwrap();
    observer.reset([(app.current().unwrap().uuid, 1)]);
    let _owner = app.locks.replace(Box::new(observer));
    assert!(!app.steerable(session));
}

#[tokio::test]
async fn a_turn_reserves_its_session_after_the_writer_dies() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/work".into());
    owner.edit(0, "draft");
    owner.save().await;
    let turn = reserve_turn(dir.path(), owner.app.current().unwrap().uuid).unwrap();
    drop(owner);
    let mut other = Client::open(dir.path()).await;
    let id = other.app.current().unwrap().id;
    assert!(other.app.read_only(id));
    other.edit(0, "overwrite");
    assert_eq!(other.drafts(), ["draft"]);
    assert_eq!(other.app.dispatch(Command::Submit), Effect::None);
    drop(turn);
    assert!(!other.app.read_only(id));
    other.edit(0, "allowed");
    assert_eq!(other.drafts(), ["allowed"]);
}

#[tokio::test]
async fn one_client_writes_a_session_until_it_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.app.open("/work".into());
    a.edit(0, "draft");
    a.save().await;

    let mut b = Client::open(dir.path()).await;
    assert_eq!(
        b.app.notice(),
        Some("Active in another Naive window · read only")
    );
    b.edit(0, "overwrite");
    assert_eq!(b.drafts(), ["draft"]);
    assert_eq!(b.app.dispatch(Command::Submit), Effect::None);
    assert!(b.app.current().unwrap().turns.is_empty());

    a.edit(0, "newer");
    let id = a.app.sessions()[0].id;
    let Ok((_, Effect::Open(request, path))) = a.app.relocate(id, "/trees/one".into(), false)
    else {
        panic!()
    };
    a.app.update(Msg::Resolved(request, Ok(path)));
    a.save().await;
    b.sync().await;
    assert_eq!(b.drafts(), ["newer"]);
    let moved = b.app.current().unwrap();
    assert_eq!(moved.directory, Path::new("/trees/one"));
    assert_eq!(moved.project(), Path::new("/work"));
    assert!(b.app.relocate(id, "/other".into(), false).is_err());
    drop(a);
    b.edit(0, "taken over");
    b.save().await;
    assert_eq!(b.app.notice(), None);
    assert_eq!(Client::open(dir.path()).await.drafts(), ["taken over"]);
}

#[tokio::test]
async fn a_deleted_session_disappears_everywhere_and_its_id_is_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.db.save(&SavedState::default(), &two_projects())
        .await
        .unwrap();
    drop(a);
    let mut a = Client::open(dir.path()).await;
    let mut b = Client::open(dir.path()).await;
    let [first, last] = [0, 1].map(|i| a.app.sessions()[i].id);
    assert_eq!(b.app.current().unwrap().id, last);

    a.app.open("/c".into());
    a.edit(2, "never saved");
    let unsaved = a.app.current().unwrap().id;
    assert!(a.app.delete(last) && a.app.delete(unsaved));
    a.save().await;
    b.sync().await;
    assert_eq!(b.app.current().unwrap().id, first);
    assert!(b.app.notice().unwrap().contains("deleted in another"));
    assert_eq!(b.app.live_sessions().count(), 1);

    b.app.open("/new".into());
    b.edit(2, "new");
    b.save().await;
    a.sync().await;
    assert_eq!(a.app.live_sessions().count(), 2);
    assert_eq!(a.drafts(), ["café 🍊", "", "", "new"]);
    a.app.delete(first);
    a.save().await;
    let rows: Vec<(i64, Vec<u8>, String, Option<String>)> =
        sqlx::query_as("SELECT id, directory, draft, title FROM sessions WHERE deleted")
            .fetch_all(&mut a.db.connection)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [(0, vec![], "".into(), None), (1, vec![], "".into(), None)]
    );
    let conversations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations")
        .fetch_one(&mut a.db.connection)
        .await
        .unwrap();
    assert_eq!(conversations, 0);
    let c = Client::open(dir.path()).await;
    assert_eq!(c.app.current().unwrap().draft, "new");
}

#[tokio::test]
async fn a_stage_reaches_other_clients_but_only_its_owner_changes_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.app.open("/work".into());
    a.edit(0, "draft");
    a.save().await;
    let mut b = Client::open(dir.path()).await;
    let id = b.app.sessions()[0].id;
    assert!(!b.app.set_stage(id, Some("settled".into())));
    assert!(!b.app.set_link(id, "issue:42".into(), Some("open".into())));
    assert!(!b.app.delete(id));
    assert!(b.app.notice().unwrap().contains("read only"));
    assert!(a.app.set_stage(id, Some("review".into())));
    a.save().await;
    b.sync().await;
    assert_eq!(b.app.sessions()[0].stage.as_deref(), Some("review"));
    assert!(a.app.set_link(id, "issue:42".into(), Some("open".into())));
    a.save().await;
    b.sync().await;
    assert_eq!(b.app.sessions()[0].links["issue:42"], "open");
    assert!(a.app.set_link(id, "issue:42".into(), None));
    a.save().await;
    b.sync().await;
    assert!(b.app.sessions()[0].links.is_empty());
}

#[tokio::test]
async fn reading_a_session_saves_its_position_without_taking_or_reverting_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.app.open("/work".into());
    a.edit(0, "old");
    a.save().await;
    let mut b = Client::open(dir.path()).await;
    a.edit(0, "new");
    a.save().await;
    let mut state = b.app.saved_state();
    let anchor = Some(Anchor {
        turn: 0,
        item: 0,
        offset: 7,
    });
    state.sessions[0].anchor = anchor;
    b.db.save(&b.saved, &state).await.unwrap();
    a.edit(0, "newest");
    a.save().await;
    let row = b.db.load().await.unwrap().sessions.remove(0);
    assert_eq!((row.draft.as_str(), row.anchor), ("newest", anchor));
}

/// Text keeps the number of its byte, as in the databases from before rows
/// without text had a position of their own.
#[tokio::test]
async fn positions_in_a_long_text_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = Client::open(dir.path()).await;
    client.app.open("/work".into());
    client.save().await;
    drop(client);
    let bytes = [1, 8192, 8193, 8194, (1 << 20) + 1, (1 << 20) + 2];
    let mut offsets = vec![0];
    for byte in bytes {
        offsets.extend([0, 1, 999].map(|row| Anchor::before(byte, row)));
        offsets.push(byte as u64);
    }
    offsets.push(Anchor::END);
    let mut loaded = vec![];
    for offset in offsets {
        let anchor = Anchor {
            turn: 0,
            item: 1,
            offset,
        };
        let mut client = Client::open(dir.path()).await;
        let mut state = client.app.saved_state();
        state.sessions[0].anchor = Some(anchor);
        client.db.save(&client.saved, &state).await.unwrap();
        drop(client);
        let mut db = connect(dir.path()).await;
        let saved: i64 = sqlx::query_scalar("SELECT anchor_offset FROM sessions")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(saved, i64::try_from(offset).unwrap());
        db.close().await.unwrap();
        let state = Store::open(dir.path()).await.unwrap().load().await.unwrap();
        assert_eq!(state.sessions[0].anchor, Some(anchor));
        loaded.push(state.sessions[0].anchor.unwrap());
    }
    assert!(loaded.is_sorted_by(|a, b| a < b), "{loaded:x?}");
}

#[tokio::test]
async fn a_visible_session_reloads_after_another_client_finishes_a_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.app.open("/work".into());
    a.edit(0, "question");
    a.save().await;
    let mut b = Client::open(dir.path()).await;

    let Effect::Agent(Action::Submit(submission)) = a.app.dispatch(Command::Submit) else {
        panic!("expected a turn");
    };
    let conversation = reference("codex", "thread");
    let load = Effect::Agent(Action::LoadHistory {
        follow: false,
        session: b.app.sessions()[0].id,
        directory: "/work".into(),
        cursor: None,
        limit: 1,
        conversation: conversation.clone(),
    });
    a.agent(submission.run, Change::Started(conversation.clone()));
    a.save().await;
    assert_eq!(b.sync().await, load);
    assert_eq!(b.app.sessions()[0].title.as_deref(), Some("question"));

    a.agent(submission.run, Change::Finished(Outcome::Completed));
    a.save().await;
    assert_eq!(b.sync().await, Effect::None);
    assert_eq!(
        b.app.sessions()[0].updated_at,
        a.app.sessions()[0].updated_at
    );
    let history = |b: &mut Client, turns: usize| {
        b.app
            .update(Msg::Agent(AgentEvent::History {
                older: None,
                session: b.app.sessions()[0].id,
                conversation: conversation.clone(),
                result: Ok((0..turns)
                    .map(|_| HistoricalTurn {
                        provider_change: None,
                        native_turn_id: None,
                        duration_ms: None,
                        prompt: "question".into(),
                        items: vec![],
                        outcome: Outcome::Completed,
                    })
                    .collect()),
            }))
            .effect
    };
    assert_eq!(history(&mut b, 0), load);
    assert_eq!(history(&mut b, 1), Effect::None);
    assert_eq!(b.app.sessions()[0].turns.len(), 1);

    a.edit(0, "next");
    a.save().await;
    assert_eq!(b.sync().await, Effect::None);
    assert_eq!(b.drafts(), ["next"]);
    assert!(!a.app.sessions()[0].outdated());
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
async fn background_results_survive_restart_and_only_focus_acknowledges_them() {
    use naive_client::{History, LastResult};
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/app".into());
    owner.edit(0, "work");
    let Effect::Agent(Action::Submit(task)) = owner.app.dispatch(Command::Submit) else {
        panic!("expected submission")
    };
    let thread = reference("codex", "background");
    owner.agent(task.run, Change::Started(thread.clone()));
    owner.app.open("/other".into());
    owner.agent(task.run, Change::Finished(Outcome::Completed));
    owner.save().await;
    let mut reader = Client::open(dir.path()).await;
    let s = &reader.app.sessions()[0];
    assert_eq!(s.history, History::Unloaded);
    assert_eq!(s.summary.result, Some(LastResult::Completed));
    assert!(s.summary.unread());
    let session = s.id;
    reader.app.load_history(session);
    reader.app.update(Msg::Agent(AgentEvent::History {
        session,
        conversation: thread,
        older: Some("before".into()),
        result: Ok(vec![HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: "work".into(),
            items: vec![],
            outcome: Outcome::Completed,
        }]),
    }));
    assert!(reader.app.sessions()[0].summary.unread());
    reader.app.dispatch(Command::Focus(session));
    let anchor = Anchor {
        turn: 0,
        item: 0,
        offset: Anchor::before(1, 7),
    };
    reader.app.dispatch(Command::Read {
        session,
        window: reader.app.panels.transcript(),
        anchor: Some(anchor),
    });
    reader.save().await;
    owner.sync().await;
    assert!(!owner.app.sessions()[0].summary.unread());
    let state = reader.db.load().await.unwrap();
    assert_eq!(state.sessions[0].anchor_window, Some(1));
    assert_eq!(state.sessions[0].anchor, Some(anchor));
    assert!(!state.sessions[0].summary.unread());
    let (mut app, first) = App::restore(state);
    assert!(matches!(
        app.dispatch(first),
        Effect::Agent(Action::LoadHistory { limit: 1, .. })
    ));
}

#[tokio::test]
async fn context_use_follows_the_conversation_across_clients_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/app".into());
    let submit = |owner: &mut Client, thread: &str| {
        owner.edit(0, "work");
        let Effect::Agent(Action::Submit(task)) = owner.app.dispatch(Command::Submit) else {
            panic!("expected submission")
        };
        owner.agent(task.run, Change::Started(reference("codex", thread)));
        task.run
    };
    let report = |owner: &mut Client, run, used| {
        let context = ContextWindow { used, limit: 200 };
        let event = AgentEvent::Context { run, context };
        owner.app.update(Msg::Agent(event)).persist
    };
    let used = |client: &Client| client.app.sessions()[0].context.map(|c| c.used);

    let first = submit(&mut owner, "one");
    assert!(report(&mut owner, first, 80));
    assert!(!report(&mut owner, first, 80), "nothing new to save");
    owner.agent(first, Change::Finished(Outcome::Completed));
    assert!(report(&mut owner, first, 90));
    owner.save().await;
    let mut reader = Client::open(dir.path()).await;
    assert_eq!(used(&reader), Some(90));

    let second = submit(&mut owner, "one");
    assert_eq!(used(&owner), Some(90));
    assert!(!report(&mut owner, first, 10), "an earlier run");
    assert!(report(&mut owner, second, 120));
    owner.agent(second, Change::Finished(Outcome::Completed));
    owner.save().await;
    reader.sync().await;
    assert_eq!(used(&reader), Some(120));

    let third = submit(&mut owner, "two");
    assert_eq!(used(&owner), None);
    owner.agent(third, Change::Finished(Outcome::Completed));
    owner.save().await;
    assert_eq!(used(&Client::open(dir.path()).await), None);
}

#[tokio::test]
async fn reported_session_options_persist_and_respect_user_edits_and_backend_switches() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/app".into());
    let id = owner.app.current().unwrap().id;
    let submit = |owner: &mut Client| {
        owner.edit(0, "work");
        let Effect::Agent(Action::Submit(task)) = owner.app.dispatch(Command::Submit) else {
            panic!("expected submission")
        };
        owner.agent(task.run, Change::Started(reference("antigravity", "s1")));
        task.run
    };
    let report = |owner: &mut Client, run, pairs: &[(&str, &str)]| {
        let options = pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        owner
            .app
            .update(Msg::Agent(AgentEvent::Options { run, options }))
    };

    let first = submit(&mut owner);
    owner
        .app
        .workspace_mut()
        .set_option(id, "model".into(), "claude".into());
    let update = report(
        &mut owner,
        first,
        &[
            ("model", "gemini"),
            ("reasoning", "high"),
            ("mode", "default"),
        ],
    );
    assert!(update.redraw && update.persist);
    assert_eq!(
        owner.app.sessions()[0]
            .options
            .get("model")
            .map(String::as_str),
        Some("claude"),
        "user edit during the turn wins over the backend report"
    );
    assert_eq!(
        owner.app.sessions()[0]
            .options
            .get("reasoning")
            .map(String::as_str),
        Some("high")
    );
    let duplicate = report(&mut owner, first, &[("reasoning", "high")]);
    assert!(!duplicate.redraw && !duplicate.persist);

    owner.agent(first, Change::Finished(Outcome::Completed));
    let late = report(&mut owner, first, &[("mode", "plan")]);
    assert!(late.redraw && late.persist);
    owner.save().await;

    let reloaded = Client::open(dir.path()).await;
    assert_eq!(
        reloaded.app.sessions()[0]
            .options
            .get("reasoning")
            .map(String::as_str),
        Some("high")
    );
    assert_eq!(
        reloaded.app.sessions()[0]
            .options
            .get("mode")
            .map(String::as_str),
        Some("plan")
    );

    let second = submit(&mut owner);
    assert!(!report(&mut owner, first, &[("mode", "auto")]).persist);
    assert!(report(&mut owner, second, &[("mode", "auto")]).persist);
    owner.agent(second, Change::Finished(Outcome::Completed));

    assert!(
        owner
            .app
            .workspace_mut()
            .set_backend(id, "codex".into(), true)
    );
    assert!(!report(&mut owner, second, &[("mode", "default")]).persist);
}

#[tokio::test]
async fn session_uuids_link_children_across_client_orders_promotion_and_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    let mut b = Client::open(dir.path()).await;
    a.app.open("/a".into());
    b.app.open("/b".into());
    let parent = b.app.current().unwrap().id;
    let uuid = b.app.current().unwrap().uuid;
    assert_eq!(uuid.get_version_num(), 7);
    b.app.create_child(parent, Default::default()).unwrap();
    let child = b.app.current().unwrap().id;
    let child_uuid = b.app.current().unwrap().uuid;
    assert_ne!(child_uuid, uuid);
    a.save().await;
    b.save().await;
    a.sync().await;
    b.sync().await;
    let assert_link = |app: &App| {
        let session = &app.sessions()[app.session_by_uuid(child_uuid).unwrap().index()];
        assert_eq!(session.parent, Some(app.session_by_uuid(uuid).unwrap()));
    };
    assert_link(&a.app);
    assert_link(&b.app);
    assert_link(&Client::open(dir.path()).await.app);
    assert!(b.app.promote(child));
    b.save().await;
    a.sync().await;
    assert_eq!(a.app.sessions()[2].parent, None);
    b.app.create_child(parent, Default::default()).unwrap();
    let second = b.app.current().unwrap().uuid;
    b.edit(3, "keep me");
    b.save().await;
    a.sync().await;
    assert!(b.app.delete(parent));
    b.save().await;
    a.sync().await;
    let c = Client::open(dir.path()).await;
    for app in [&a.app, &b.app, &c.app] {
        assert!(app.session_by_uuid(uuid).is_none());
        for key in [child_uuid, second] {
            let session = &app.sessions()[app.session_by_uuid(key).unwrap().index()];
            assert_eq!(session.parent, None);
            if key == second {
                assert_eq!(session.draft, "keep me");
            }
        }
    }
}

#[tokio::test]
async fn restoring_a_window_across_handovers_reads_each_thread_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut saved = two_projects();
    let record = &mut saved.sessions[0];
    let first = reference("codex", "a");
    let second = reference("claude", "b");
    let third = first.clone();
    record
        .provider_options
        .insert("claude".into(), [("model".into(), "chosen".into())].into());
    record.previous_conversations = vec![
        naive_client::Segment {
            conversation: first.clone(),
            end: 1,
        },
        naive_client::Segment {
            conversation: second.clone(),
            end: 2,
        },
    ];
    record.conversation = Some(third.clone());
    record.backend = Some("opencode".into());
    record.anchor_window = Some(3);
    db.save(&SavedState::default(), &saved).await.unwrap();
    let loaded = db.load().await.unwrap();
    assert_eq!(loaded, saved);
    let (mut app, _) = App::restore(loaded);
    let mut effect = app.dispatch(Command::Alternate);
    let session = app.current().unwrap().id;
    for (expected, remaining, prompt, before, older) in [
        (
            third,
            1,
            "<naive-context bytes=4>\n🍊\n</naive-context>\n\nthird",
            None,
            Some("codex-page"),
        ),
        (second, 2, "second", None, None),
        (first, 1, "first", Some("codex-page"), None),
    ] {
        let Effect::Agent(Action::LoadHistory {
            conversation,
            cursor,
            limit,
            ..
        }) = effect
        else {
            panic!("{effect:?}")
        };
        assert_eq!(conversation, expected);
        assert_eq!(limit, remaining);
        assert_eq!(cursor.as_deref(), before);
        effect = app
            .update(Msg::Agent(AgentEvent::History {
                session,
                conversation,
                older: older.map(String::from),
                result: Ok(vec![HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
                    prompt: prompt.into(),
                    items: vec![],
                    outcome: Outcome::Completed,
                }]),
            }))
            .effect;
    }
    let s = app.current().unwrap();
    assert_eq!(
        s.turns
            .iter()
            .map(|t| t.prompt.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    assert!(!s.has_older());
    assert_eq!(app.backend(session), "opencode");
    app.dispatch(Command::SetBackend {
        options: Default::default(),
        remember: true,
        session,
        backend: "claude".into(),
    });
    assert_eq!(app.current().unwrap().unseen_turns(), Some(1));
    assert_eq!(app.current().unwrap().options["model"], "chosen");
    let Effect::Agent(Action::Submit(submit)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    assert_eq!(submit.conversation, None);
    assert_eq!(
        app.current()
            .unwrap()
            .previous_segment()
            .unwrap()
            .conversation,
        reference("claude", "b")
    );
    assert_eq!(submit.text, "café 🍊");
}

#[tokio::test]
async fn checking_busy_status_does_not_create_lock_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Client::open(dir.path()).await;
    first.app.open("/work/a".into());
    first.save().await;
    drop(first);

    let sessions_dir = dir.path().join("sessions");
    for entry in std::fs::read_dir(&sessions_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "lock") {
            std::fs::remove_file(path).unwrap();
        }
    }
    let second = Client::open(dir.path()).await;
    let id = second.app.sessions()[0].id;
    assert!(!second.app.read_only(id));
    let locks: Vec<_> = std::fs::read_dir(&sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "lock"))
        .collect();
    assert!(
        locks.is_empty(),
        "read_only check created lock files: {locks:?}"
    );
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
        .bind(naive_client::Uuid::now_v7())
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions(id,directory,draft,uuid) VALUES(1,x'62','existing',?)")
        .bind(naive_client::Uuid::now_v7())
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
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Origin, Uuid};
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    let uuid = app.current().unwrap().uuid;
    let origin = Origin(serde_json::json!({"kind":"plugin"}));
    let Effect::Agent(Action::Submit(submit)) =
        app.submit_shared(session, "hello".into(), Some(origin.clone()))
    else {
        panic!()
    };
    let run = submit.run;
    app.update(Msg::Agent(AgentEvent::turn(
        run,
        Change::Started(reference("codex", "a")),
    )));
    let started = app.saved_state();
    db.save_history(
        &SavedState::default(),
        &started,
        vec![Boundary::capture(app.current().unwrap()).unwrap()],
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
        vec![Boundary::capture(app.current().unwrap()).unwrap()],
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
        app.update(Msg::Agent(AgentEvent::turn(
            run,
            Change::Item(ItemSnapshot {
                id: i.to_string(),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some(text),
            }),
        )));
    }
    app.update(Msg::Agent(AgentEvent::Turn {
        run,
        change: Change::Finished(Outcome::Failed("oops".into())),
        joined_uuid: None,
        native_turn_id: None,
        duration_ms: Some(52),
    }));
    db.save_history(
        &started,
        &app.saved_state(),
        vec![Boundary::capture(app.current().unwrap()).unwrap()],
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
        naive_client::Status::Finished(Outcome::Failed("oops".into()))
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
    assert!(db.locks.acquire_key(0).unwrap());
    db.save(&before, &deleted).await.unwrap();
    assert!(db.locks.key(new_uuid).is_some());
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
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Turn};
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let (app, _) = App::restore(state);
    let s = &app.sessions()[0];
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
async fn competing_backfills_do_not_claim_the_draft_or_delete_shared_text() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, SessionLocks, Turn};
    let dir = tempfile::tempdir().unwrap();
    let mut first = Store::open(dir.path()).await.unwrap();
    let mut state = two_projects();
    state.sessions[1].conversation = Some(reference("codex", "b"));
    first.save(&SavedState::default(), &state).await.unwrap();
    drop(first);
    let mut reader = Store::open(dir.path()).await.unwrap();
    let (app, _) = App::restore(reader.load().await.unwrap());
    let mut editor = Store::open(dir.path()).await.unwrap();
    editor.load().await.unwrap();
    let body = format!("shared {}🍊 tail", "é".repeat(32764));
    let hash = blake3::hash(body.as_bytes()).to_hex().to_string();
    for s in app.sessions() {
        let thread = s.conversation.as_ref().unwrap();
        let (_, pending) = reader.history(s.uuid, s.id, i64::MAX, 1).await.unwrap();
        assert_eq!(pending.unwrap().next, 0);
        assert!(!reader.locks.owned(s.uuid));
        reader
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
        reader
            .backfill(
                s.uuid,
                thread.clone(),
                0,
                Some(Default::default()),
                vec![make()],
            )
            .await
            .unwrap();
        assert!(editor.locks.acquire(s.uuid));
        editor
            .backfill(s.uuid, thread.clone(), 0, None, vec![make()])
            .await
            .unwrap();
        let (page, pending) = reader.history(s.uuid, s.id, i64::MAX, 5).await.unwrap();
        assert_eq!(pending.unwrap().next, -1);
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.turns[0].native_turn_id.as_deref(), Some("source"));
    }
    let hits = reader.search_turns(search("shared")).await.unwrap();
    assert_eq!(hits.matches.len(), 2);
    assert!(
        hits.matches
            .iter()
            .all(|h| !h.history_complete && h.match_in == "body")
    );
    assert!(
        reader
            .search_turns(search("tail"))
            .await
            .unwrap()
            .matches
            .is_empty()
    );
    for i in 0..2 {
        let before = editor.load().await.unwrap();
        state.sessions[i].deleted = true;
        editor.save(&before, &state).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM turns_fts")
                .fetch_one(&mut reader.connection)
                .await
                .unwrap(),
            1 - i as i64
        );
        assert_eq!(reader.blobs.join(&hash).exists(), i == 0);
        if i == 0 {
            assert_eq!(blobs::read(&reader.blobs, &hash).unwrap(), body);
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
    use naive_client::{Origin, Turn};
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    let (app, _) = App::restore(state);
    let state = app.saved_state();
    let s = &app.sessions()[0];
    let thread = s.conversation.clone().unwrap();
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
    use naive_client::SessionLocks;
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
    let (app, _) = App::restore(state);
    let s = &app.sessions()[1];
    let thread = s.conversation.clone().unwrap();
    let make = || naive_client::Turn::historical(RunId::session(s.id), external("one", None));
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
    assert!(!db.locks.owned(uuid));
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
    assert!(db.locks.acquire(uuid));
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
    let (app, _) = App::restore(state);
    let s = &app.sessions()[0];
    let thread = s.conversation.as_ref().unwrap();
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
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Origin, Turn};
    for (stored, reported, steer) in [
        (Outcome::Failed("lost".into()), Outcome::Completed, false),
        (Outcome::Interrupted, Outcome::Completed, false),
        (Outcome::Completed, Outcome::Interrupted, false),
        (Outcome::Completed, Outcome::Completed, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path()).await.unwrap();
        let (app, _) = App::restore(two_projects());
        let s = &app.sessions()[0];
        let thread = s.conversation.clone().unwrap();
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
        db.save_history(&SavedState::default(), &app.saved_state(), changes)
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
    let (app, _) = App::restore(two_projects());
    let state = app.saved_state();
    let s = &app.sessions()[0];
    let thread = s.conversation.clone().unwrap();
    db.save(&SavedState::default(), &state).await.unwrap();
    let turn =
        |prompt| naive_client::Turn::historical(RunId::session(s.id), external(prompt, None));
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
        naive_client::Segment {
            conversation: thread.clone(),
            end: 2,
        },
        naive_client::Segment {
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

fn search(query: &str) -> naive_client::TurnSearch {
    naive_client::TurnSearch {
        query: query.into(),
        sessions: None,
        limit: 20,
        offset: 0,
    }
}

#[tokio::test]
async fn history_search_migrates_v17_and_quotes_user_input() {
    use naive_client::Uuid;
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
    let (app, _) = App::restore(db.load().await.unwrap());
    let s = &app.sessions()[0];
    let thread = s.conversation.clone().unwrap();
    let make = |q| naive_client::Turn::historical(RunId::session(s.id), external(q, None));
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
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Turn};
    use unicode_normalization::UnicodeNormalization;

    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).await.unwrap();
    let state = two_projects();
    db.save(&SavedState::default(), &state).await.unwrap();
    let (app, _) = App::restore(db.load().await.unwrap());
    let s = &app.sessions()[0];
    let korean = "한국".nfd().collect::<String>();
    let mut history = external(&format!("⚠️Warning Việt Nam {korean}"), None);
    history.items.push(ItemSnapshot {
        id: "reply".into(),
        info: ItemInfo::message(ItemStatus::Completed),
        text: Some("がんばる".nfd().collect()),
    });
    db.backfill(
        s.uuid,
        s.conversation.clone().unwrap(),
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

fn relation(from: Uuid, to: Uuid, kind: &str) -> naive_client::NewRelation {
    naive_client::NewRelation {
        from,
        to,
        kind: kind.into(),
        data: None,
    }
}

fn about(sessions: &[Uuid]) -> naive_client::RelationQuery {
    naive_client::RelationQuery {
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
    use naive_client::{RelationDirection, RelationQuery};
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
    use naive_client::NewRelation;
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
    let query = || naive_client::RelationQuery {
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
    use naive_client::RelationQuery;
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
async fn another_client_relates_turns_of_a_session_it_does_not_own() {
    let dir = tempfile::tempdir().unwrap();
    let (mut owner, state, [first, _, third]) = related_store(dir.path()).await;
    let mut other = Store::open(dir.path()).await.unwrap();
    other.load().await.unwrap();
    let saved = other.relate_turns(relation(first, third, "seen")).await;
    assert!(saved.unwrap().is_some());
    let query = about(&[state.sessions[1].uuid]);
    assert_eq!(owner.turn_relations(query).await.unwrap().len(), 1);
    assert_eq!(count_relations(&mut owner).await, 1);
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
    let query = naive_client::RelationQuery {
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
