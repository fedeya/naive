use super::*;
use naive_client::{Action, App, Command, Effect, Msg};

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

#[test]
fn version_one_migrates_in_place_and_can_save_a_title_without_changing_the_thread() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = Connection::open(dir.path().join("naive.db")).unwrap();
    legacy.execute_batch(include_str!("001.sql")).unwrap();
    legacy
        .execute_batch(
            "INSERT INTO sessions(id, directory, draft, anchor_turn, anchor_item, anchor_offset)
         VALUES(0, CAST('/work/app' AS BLOB), 'next draft', 1, 2, 3);
         INSERT INTO conversations(id, session_id, provider, native_id)
         VALUES(42, 0, 'codex', 'original');
         UPDATE sessions SET active_conversation_id=42 WHERE id=0;
         UPDATE navigation SET active=0;",
        )
        .unwrap();
    drop(legacy);

    let mut db = Store::open(dir.path()).unwrap();
    let before = db.load().unwrap();
    assert_eq!(before.active, Some(0));
    assert_eq!(before.sessions[0].title, None);
    assert_eq!(before.sessions[0].draft, "next draft");
    assert_eq!(before.sessions[0].anchor.unwrap().offset, 3);
    assert_eq!(
        before.sessions[0].conversation,
        Some(reference("codex", "original"))
    );
    let mut after = db.load().unwrap();
    after.sessions[0].title = Some("Inspect the schema".into());
    db.save(&before, &after).unwrap();
    drop(db);
    assert_eq!(Store::open(dir.path()).unwrap().load().unwrap(), after);
}

#[test]
fn reopening_restores_navigation_drafts_and_lazy_loading() {
    let dir = tempfile::tempdir().unwrap();
    let saved = two_projects();
    {
        let mut db = Store::open(dir.path()).unwrap();
        db.save(&SavedState::default(), &saved).unwrap();
    }
    let db = Store::open(dir.path()).unwrap();
    let (mut app, first) = App::restore(db.load().unwrap());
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

#[test]
fn sessions_in_one_directory_reopen_with_separate_threads_and_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = two_projects();
    state.sessions[1].directory = state.sessions[0].directory.clone();
    state.sessions[1].conversation = Some(reference("codex", "b"));
    Store::open(dir.path())
        .unwrap()
        .save(&SavedState::default(), &state)
        .unwrap();
    let loaded = Store::open(dir.path()).unwrap().load().unwrap();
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

#[test]
fn switching_references_keeps_old_links_and_rolls_back_cross_session_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path()).unwrap();
    let first = two_projects();
    db.save(&SavedState::default(), &first).unwrap();
    let mut switched = two_projects();
    switched.sessions[0].conversation = Some(reference("another", "a"));
    db.save(&first, &switched).unwrap();
    assert_eq!(db.load().unwrap(), switched);
    let count: i64 = db
        .connection
        .query_row(
            "SELECT COUNT(*) FROM conversations WHERE session_id=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
    let mut collision = two_projects();
    collision.sessions[0].draft.clear();
    collision.sessions[1].conversation = Some(reference("codex", "a"));
    assert!(db.save(&switched, &collision).is_err());
    assert_eq!(db.load().unwrap(), switched);
    db.save(&switched, &first).unwrap();
    assert_eq!(db.load().unwrap(), first);
}

#[test]
fn second_writer_and_newer_formats_fail_without_resetting_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    assert!(matches!(Store::open(dir.path()),Err(e) if e.kind()==io::ErrorKind::WouldBlock));
    let future_version = MIGRATIONS.len() as i32 + 1;
    db.connection
        .pragma_update(None, "user_version", future_version)
        .unwrap();
    drop(db);
    assert!(Store::open(dir.path()).is_err());
    let c = Connection::open(dir.path().join("naive.db")).unwrap();
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
            .unwrap(),
        future_version
    );
}

#[cfg(unix)]
#[test]
fn private_files_and_non_utf8_paths_round_trip() {
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("new");
    let mut db = Store::open(&root).unwrap();
    for path in [root.clone(), root.join("naive.db"), root.join("naive.lock")] {
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
    let mut state = two_projects();
    state.sessions[1].directory = std::ffi::OsStr::from_bytes(b"/home/\xff").into();
    db.save(&SavedState::default(), &state).unwrap();
    assert_eq!(db.load().unwrap(), state);
}
