use std::{fs, path::Path};

use naive_client::{
    Action, AgentEvent, Anchor, App, Capabilities, Change, Command, ContextWindow, ConversationRef,
    Effect, HistoricalTurn, History, LastResult, LiveTurn, Msg, Outcome, RunId, SavedSession,
    SavedState, Segment, SessionMeta, Uuid,
};
use naive_store::{Store, read_sessions, reserve_turn};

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
async fn interleaved_remote_sessions_keep_local_rows_across_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut writer = Client::open(tmp.path()).await;
    writer.app.open("/a".into());
    writer.app.workspace_mut().restore_on_host(
        Some("lab".into()),
        "/remote".into(),
        Default::default(),
    );
    writer.app.open("/b".into());
    writer.edit(2, "private");
    writer.save().await;
    drop(writer);
    let mut reopened = Client::open(tmp.path()).await;
    assert_eq!(reopened.drafts(), ["", "private"]);
    reopened.edit(1, "changed");
    reopened.save().await;
    drop(reopened);
    let final_client = Client::open(tmp.path()).await;
    assert_eq!(final_client.drafts(), ["", "changed"]);
}

#[tokio::test]
async fn steering_respects_turn_reservations_without_creating_lock_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    let uuid = app.current().unwrap().uuid;
    let provider = app.backend(session).to_owned();
    app.update(Msg::BackendCapabilities(
        provider.clone(),
        Capabilities {
            history: true,
            interrupt: true,
            respond: true,
            steer: true,
        },
    ));
    let db = Store::open(dir.path()).await.unwrap();
    app.locks = Some(Box::new(db.locks()));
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

    let _turn = reserve_turn(dir.path(), uuid).unwrap();
    drop(db);
    let observer = Store::open(dir.path()).await.unwrap();
    let _owner = app.locks.replace(Box::new(observer.locks()));
    assert!(!app.steerable(session));
}

#[tokio::test]
async fn a_turn_reserves_its_session_after_the_writer_dies_and_sweeps_stale_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/work".into());
    owner.edit(0, "draft");
    owner.save().await;
    let uuid = owner.app.current().unwrap().uuid;
    let stale_uuid = Uuid::now_v7();
    let sessions_dir = dir.path().join("sessions");
    fs::write(sessions_dir.join("0.lock"), b"").unwrap();
    fs::write(sessions_dir.join(format!("{stale_uuid}.turn")), b"").unwrap();
    let turn = reserve_turn(dir.path(), uuid).unwrap();
    drop(owner);

    let mut other = Client::open(dir.path()).await;
    assert!(!sessions_dir.join("0.lock").exists());
    assert!(!sessions_dir.join(format!("{stale_uuid}.turn")).exists());
    assert!(sessions_dir.join(format!("{uuid}.turn")).exists());
    assert!(other.app.has_external_locks());
    let id = other.app.current().unwrap().id;
    assert!(other.app.read_only(id));
    other.edit(0, "overwrite");
    assert_eq!(other.drafts(), ["draft"]);
    assert_eq!(other.app.dispatch(Command::Submit), Effect::None);
    drop(turn);
    assert!(!sessions_dir.join(format!("{uuid}.turn")).exists());
    assert!(!other.app.read_only(id));
    assert!(!other.app.has_external_locks());
    other.edit(0, "allowed");
    assert_eq!(other.drafts(), ["allowed"]);
}

#[tokio::test]
async fn adopting_a_reserved_turn_clears_external_locks() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Client::open(dir.path()).await;
    owner.app.open("/work".into());
    owner.edit(0, "work");
    let Effect::Agent(Action::Submit(submission)) = owner.app.dispatch(Command::Submit) else {
        panic!("expected submission");
    };
    let live = LiveTurn::submitted("codex".into(), &submission);
    owner.save().await;
    let uuid = owner.app.current().unwrap().uuid;
    let _turn = reserve_turn(dir.path(), uuid).unwrap();
    drop(owner);

    let mut reopened = Client::open(dir.path()).await;
    let id = reopened.app.current().unwrap().id;
    assert!(reopened.app.has_external_locks());
    assert!(reopened.app.read_only(id));
    assert!(reopened.app.adopt(id, live).is_some());
    assert!(!reopened.app.has_external_locks());
    assert!(!reopened.app.read_only(id));
}

#[tokio::test]
async fn refreshing_external_locks_clears_a_released_orphan_turn() {
    let dir = tempfile::tempdir().unwrap();
    let orphan = Uuid::now_v7();
    let turn = reserve_turn(dir.path(), orphan).unwrap();

    let client = Client::open(dir.path()).await;
    assert!(client.app.has_external_locks());
    client.app.refresh_external_locks();
    assert!(client.app.has_external_locks());
    drop(turn);
    client.app.refresh_external_locks();
    assert!(!client.app.has_external_locks());
}

#[tokio::test]
async fn reserved_sessions_reject_metadata_edits_until_released() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Client::open(dir.path()).await;
    a.app.open("/work".into());
    a.edit(0, "draft");
    a.save().await;
    let uuid = a.app.sessions()[0].uuid;
    let turn = reserve_turn(dir.path(), uuid).unwrap();
    drop(a);

    let mut b = Client::open(dir.path()).await;
    let id = b.app.sessions()[0].id;
    assert!(!b.app.set_stage(id, Some("settled".into())));
    assert!(!b.app.set_link(id, "issue:42".into(), Some("open".into())));
    assert!(!b.app.delete(id));
    assert!(b.app.notice().unwrap().contains("read only"));
    drop(turn);
    assert!(b.app.set_stage(id, Some("review".into())));
    assert!(b.app.set_link(id, "issue:42".into(), Some("open".into())));
    b.save().await;
    drop(b);

    let mut c = Client::open(dir.path()).await;
    let id = c.app.sessions()[0].id;
    assert_eq!(c.app.sessions()[0].meta.stage.as_deref(), Some("review"));
    assert_eq!(c.app.sessions()[0].meta.links["issue:42"], "open");
    assert!(c.app.set_link(id, "issue:42".into(), None));
    c.save().await;
    drop(c);

    let d = Client::open(dir.path()).await;
    assert!(d.app.sessions()[0].meta.links.is_empty());
}

#[tokio::test]
async fn background_results_survive_restart_and_only_focus_acknowledges_them() {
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
    drop(owner);
    let mut reader = Client::open(dir.path()).await;
    let s = &reader.app.sessions()[0];
    assert_eq!(s.pagination.history, History::Unloaded);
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
        offset: 0x2000_0000_0001_0007,
    };
    reader.app.dispatch(Command::Read {
        session,
        window: reader.app.panels.transcript(),
        anchor: Some(anchor),
    });
    reader.save().await;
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
async fn context_use_follows_the_conversation_across_restarts() {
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
    drop(owner);
    let mut owner = Client::open(dir.path()).await;
    assert_eq!(used(&owner), Some(90));
    let id = owner.app.sessions()[0].id;
    let one_turn = || HistoricalTurn {
        provider_change: None,
        native_turn_id: None,
        duration_ms: None,
        prompt: "work".into(),
        items: vec![],
        outcome: Outcome::Completed,
    };
    owner.app.update(Msg::Agent(AgentEvent::History {
        session: id,
        conversation: reference("codex", "one"),
        older: None,
        result: Ok(vec![one_turn()]),
    }));

    let second = submit(&mut owner, "one");
    assert_eq!(used(&owner), Some(90));
    assert!(!report(&mut owner, first, 10), "an earlier run");
    assert!(report(&mut owner, second, 120));
    owner.agent(second, Change::Finished(Outcome::Completed));
    owner.save().await;
    drop(owner);
    let mut owner = Client::open(dir.path()).await;
    assert_eq!(used(&owner), Some(120));
    let id = owner.app.sessions()[0].id;
    owner.app.update(Msg::Agent(AgentEvent::History {
        session: id,
        conversation: reference("codex", "one"),
        older: None,
        result: Ok(vec![one_turn(), one_turn()]),
    }));

    let third = submit(&mut owner, "two");
    assert_eq!(used(&owner), None);
    owner.agent(third, Change::Finished(Outcome::Completed));
    owner.save().await;
    drop(owner);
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
            .meta
            .options
            .get("model")
            .map(String::as_str),
        Some("claude"),
        "user edit during the turn wins over the backend report"
    );
    assert_eq!(
        owner.app.sessions()[0]
            .meta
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

    let reloaded = read_sessions(dir.path()).await.unwrap();
    assert_eq!(
        reloaded[0].options.get("reasoning").map(String::as_str),
        Some("high")
    );
    assert_eq!(
        reloaded[0].options.get("mode").map(String::as_str),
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
async fn session_uuids_link_children_across_promotion_and_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Client::open(dir.path()).await;
    b.app.open("/a".into());
    b.app.open("/b".into());
    let parent = b.app.current().unwrap().id;
    let uuid = b.app.current().unwrap().uuid;
    assert_eq!(uuid.get_version_num(), 7);
    b.app.create_child(parent, Default::default()).unwrap();
    let child_uuid = b.app.current().unwrap().uuid;
    assert_ne!(child_uuid, uuid);
    b.save().await;
    drop(b);

    let mut b = Client::open(dir.path()).await;
    let assert_link = |app: &App| {
        let session = &app.sessions()[app.session_by_uuid(child_uuid).unwrap().index()];
        assert_eq!(session.parent, Some(app.session_by_uuid(uuid).unwrap()));
    };
    assert_link(&b.app);
    let parent = b.app.session_by_uuid(uuid).unwrap();
    let child = b.app.session_by_uuid(child_uuid).unwrap();
    assert!(b.app.promote(child));
    b.app.create_child(parent, Default::default()).unwrap();
    let second = b.app.current().unwrap().uuid;
    let second_index = b.app.sessions().len() - 1;
    b.edit(second_index, "keep me");
    b.save().await;
    assert!(b.app.delete(parent));
    b.save().await;
    drop(b);

    let c = Client::open(dir.path()).await;
    assert!(c.app.session_by_uuid(uuid).is_none());
    for key in [child_uuid, second] {
        let session = &c.app.sessions()[c.app.session_by_uuid(key).unwrap().index()];
        assert_eq!(session.parent, None);
        if key == second {
            assert_eq!(session.draft, "keep me");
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
        Segment {
            conversation: first.clone(),
            end: 1,
        },
        Segment {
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
    assert_eq!(app.current().unwrap().meta.options["model"], "chosen");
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
