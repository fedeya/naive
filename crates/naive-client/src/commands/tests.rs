use super::*;
use WorkspaceCommand::*;
use std::collections::BTreeMap;

fn client() -> App {
    let mut app = App::default();
    app.record_workspace_commands(true);
    app
}

#[test]
fn opening_and_importing_emit_only_new_sessions_with_their_initial_metadata() {
    let mut app = client();
    app.open("/work".into());
    let parent = app.current().unwrap().id;
    let parent_uuid = app.current().unwrap().uuid;
    app.open("/work".into());
    assert!(
        matches!(app.take_workspace_commands().as_slice(), [CreateSession { uuid, .. }] if *uuid == parent_uuid)
    );
    let conversation = ConversationRef {
        provider: "one".into(),
        native_id: "thread".into(),
    };
    let links = BTreeMap::from([("pr".into(), "open".into())]);
    let (token, _) = app
        .launch(
            "/tree".into(),
            NewSession {
                project: Some("/work".into()),
                parent: Some(parent),
                stage: Some("imported".into()),
                backend: Some("one".into()),
                title: Some("example".into()),
                links: links.clone(),
                conversation: Some(conversation.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    app.update(Msg::Resolved(token, Ok("/tree".into())));
    let uuid = app.current().unwrap().uuid;
    assert_ne!(uuid, parent_uuid);
    assert_eq!(
        app.take_workspace_commands(),
        [CreateSession {
            host: None,
            uuid,
            cwd: "/tree".into(),
            parent_uuid: Some(parent_uuid),
            meta: Box::new(SessionMeta {
                project: Some("/work".into()),
                stage: Some("imported".into()),
                backend: Some("one".into()),
                options: Settings::new(),
                title: Some("example".into()),
                links,
                conversation: Some(conversation),
            }),
            prepare: false,
        }]
    );
}

#[test]
fn edits_survive_intervening_changes_and_failed_edits_stay_local() {
    let mut app = client();
    app.open("/work".into());
    let parent = app.current().unwrap().id;
    let (id, _) = app.create_child(parent, ChildOptions::default()).unwrap();
    let session = app.sessions()[id.index()].uuid;
    assert!(matches!(
        app.take_workspace_commands().as_slice(),
        [CreateSession { uuid: parent, .. }, CreateSession { uuid, parent_uuid: Some(p), .. }]
            if parent == p && *uuid == session
    ));
    app.set_read_only(id, true);
    assert!(!app.set_title(id, "blocked".into()));
    app.set_read_only(id, false);
    assert!(app.set_title(id, "new".into()));
    assert!(app.clear_title(id));
    assert!(app.set_stage(id, Some("done".into())));
    assert!(app.set_stage(id, None));
    assert!(app.promote(id));
    let link = |value: Option<&str>| SetLink {
        session,
        key: "pr".into(),
        value: value.map(str::to_owned),
    };
    for value in [Some("open"), Some("merged"), None] {
        assert!(app.set_link(id, "pr".into(), value.map(str::to_owned)));
    }
    let (token, _) = app
        .relocate(id, "relative".into(), MoveProject::Keep, false)
        .unwrap();
    app.update(Msg::Resolved(token, Ok("/resolved".into())));
    let (token, _) = app
        .relocate(id, "/other".into(), MoveProject::Directory, false)
        .unwrap();
    app.update(Msg::Resolved(token, Ok("/other".into())));
    assert_eq!(
        app.current().unwrap().project(),
        std::path::Path::new("/other")
    );
    let (token, _) = app
        .relocate(
            id,
            "/trees/x".into(),
            MoveProject::Path("/main".into()),
            false,
        )
        .unwrap();
    app.update(Msg::Resolved(token, Ok("/trees/x".into())));
    assert_eq!(
        app.current().unwrap().project(),
        std::path::Path::new("/main")
    );
    assert!(app.delete(id));
    assert_eq!(
        app.take_workspace_commands(),
        [
            SetTitle {
                session,
                title: Some("new".into())
            },
            SetTitle {
                session,
                title: None
            },
            SetStage {
                session,
                stage: Some("done".into())
            },
            SetStage {
                session,
                stage: None
            },
            PromoteSession { session },
            link(Some("open")),
            link(Some("merged")),
            link(None),
            MoveSession {
                session,
                cwd: "/resolved".into(),
                project: None,
            },
            MoveSession {
                session,
                cwd: "/other".into(),
                project: Some("/other".into()),
            },
            MoveSession {
                session,
                cwd: "/trees/x".into(),
                project: Some("/main".into()),
            },
            DeleteSession { session }
        ]
    );
    assert!(app.take_workspace_commands().is_empty());
}

#[test]
fn backend_changes_preserve_the_choice_to_remember_and_option_edits() {
    let mut app = client();
    app.open("/work".into());
    let id = app.current().unwrap().id;
    let session = app.current().unwrap().uuid;
    app.take_workspace_commands();
    app.update(Msg::BackendOptions(
        "one".into(),
        vec![OptionSpec {
            id: "model".into(),
            name: "Model".into(),
            default: "fast".into(),
            strict: true,
            choices: ["fast", "slow"]
                .map(|name| OptionChoice {
                    id: name.into(),
                    label: name.into(),
                    detail: String::new(),
                    options: vec![],
                })
                .into(),
        }],
    ));
    let settings = |name: &str| Settings::from([("model".into(), name.into())]);
    app.dispatch(Command::SetBackend {
        session: id,
        backend: "one".into(),
        remember: false,
        options: settings("fast"),
    });
    app.dispatch(Command::SetOption {
        session: id,
        option: "model".into(),
        value: "slow".into(),
    });
    app.change_backend(id, "two".into(), true, Settings::new())
        .unwrap();
    assert_eq!(
        app.take_workspace_commands(),
        [
            SetBackend {
                session,
                backend: "one".into(),
                options: settings("fast"),
                remember: false
            },
            SetBackend {
                session,
                backend: "one".into(),
                options: settings("slow"),
                remember: true
            },
            SetBackend {
                session,
                backend: "two".into(),
                options: Settings::new(),
                remember: true
            }
        ]
    );
}

#[test]
fn terminal_checkout_and_a_prompt_during_setup_each_emit_once() {
    let mut app = client();
    app.on_enter = Some(Box::new(|_| Ok(SessionStart::Terminal(vec![]))));
    let (id, _) = app
        .create_shared(
            "/work".into(),
            NewSession {
                prepare: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let session = app.current().unwrap().uuid;
    app.start_terminal(id);
    assert!(matches!(
        app.take_workspace_commands().as_slice(),
        [CreateSession { uuid, prepare: true, .. }, PrepareCheckout { session: s }]
            if *uuid == session && *s == session
    ));
    app.edit_draft(id, "queued".into());
    app.dispatch(Command::SubmitDraft(id));
    app.dispatch(Command::SubmitDraft(id));
    assert!(!app.awaiting_terminal(id));
    let run = app.current().unwrap().latest().unwrap().id;
    assert_eq!(
        app.take_workspace_commands(),
        [Submit {
            session,
            run: Some(run),
            text: "queued".into(),
            origin: None
        }]
    );
}

#[test]
fn direct_and_background_prompts_are_addressed_to_their_own_runs() {
    let mut app = client();
    app.open("/work".into());
    let id = app.current().unwrap().id;
    app.take_workspace_commands();
    app.edit_draft(id, "immediate".into());
    let Effect::Agent(Action::Submit(sent)) = app.dispatch(Command::SubmitDraft(id)) else {
        panic!()
    };
    let session = app.current().unwrap().uuid;
    assert_eq!(
        app.take_workspace_commands(),
        [Submit {
            session,
            run: Some(sent.run),
            text: "immediate".into(),
            origin: None
        }]
    );
    let (child, _) = app
        .create_child(
            id,
            ChildOptions {
                prompt: Some("later".into()),
                prepare: true,
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(
        app.take_workspace_commands().as_slice(),
        [CreateSession { uuid, .. }, Submit { session, run: Some(run), text, .. }]
            if uuid == session && run.session == child && text == "later"
    ));
}

#[test]
fn projection_is_silent_and_focus_acknowledges_only_the_unread_completion() {
    let mut app = client();
    let id = app.workspace_mut().create("/work".into());
    let session = app.sessions()[id.index()].uuid;
    app.workspace_mut().project(
        id,
        "/work".into(),
        Record {
            summary: Summary {
                result: Some(LastResult::Completed),
                completed_at: 123,
                read_at: 100,
            },
            ..Record::new()
        },
    );
    app.workspace_mut().advertise(id, None, None, 0);
    app.workspace_mut().replace_history(id, vec![], false);
    app.set_read_only(id, true);
    app.set_read_only(id, false);
    assert!(app.take_workspace_commands().is_empty());
    app.dispatch(Command::Focus(id));
    app.dispatch(Command::Focus(id));
    assert_eq!(
        app.take_workspace_commands(),
        [MarkRead {
            session,
            completed_at: 123
        }]
    );
    app.workspace_mut().observe_queue(id, "remote".into());
    app.workspace_mut().restore_queued(id);
    assert!(app.current().unwrap().draft.is_empty());
    let mut daemon = App::default();
    daemon.open("/work".into());
    let sender = daemon.current().unwrap().id;
    let Effect::Agent(Action::Submit(sent)) = daemon.submit_shared(sender, "remote".into(), None)
    else {
        panic!()
    };
    daemon.update(Msg::Agent(AgentEvent::turn(
        sent.run,
        Change::Started(ConversationRef {
            provider: daemon.backend(sender).to_owned(),
            native_id: "remote".into(),
        }),
    )));
    assert!(daemon.take_workspace_commands().is_empty());
    let live = daemon
        .current()
        .unwrap()
        .shared_turn(&daemon.default_backend)
        .unwrap();
    let run = app.observe_turn(id, live).unwrap();
    assert!(app.observe_steer(run, "another".into(), None));
    app.forget(id);
    assert!(app.take_workspace_commands().is_empty());
}

#[test]
fn follow_up_keeps_the_origin_and_leaves_the_draft_local() {
    let mut app = client();
    let id = app.workspace_mut().restore(
        "/work".into(),
        Record {
            meta: SessionMeta {
                conversation: Some(ConversationRef {
                    provider: "one".into(),
                    native_id: "thread".into(),
                }),
                ..Default::default()
            },
            draft: "local".into(),
            ..Record::new()
        },
    );
    app.workspace_mut().replace_history(id, vec![], false);
    let session = app.sessions()[id.index()].uuid;
    let origin = Some(Origin("plugin".into()));
    let Effect::Agent(Action::Submit(sent)) = app.follow_up(id, "continue".into(), origin.clone())
    else {
        panic!()
    };
    assert_eq!(
        app.take_workspace_commands(),
        [Submit {
            session,
            run: Some(sent.run),
            text: "continue".into(),
            origin
        }]
    );
    assert_eq!(app.sessions()[id.index()].draft, "local");
}

#[test]
fn an_initial_prompt_owns_checkout_even_when_enter_starts_a_terminal() {
    let mut app = client();
    app.on_enter = Some(Box::new(|_| Ok(SessionStart::Terminal(vec![]))));
    let (id, effect) = app
        .create_shared(
            "/work".into(),
            NewSession {
                prepare: true,
                prompt: Some("fix the parser".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(effect, Effect::None);
    let session = app.current().unwrap();
    assert!(session.queued());
    assert!(matches!(session.setup, Some(Setup::Deferred)));
    assert!(!app.awaiting_terminal(id));
    assert!(matches!(
        app.take_workspace_commands().as_slice(),
        [CreateSession { uuid, prepare: true, .. }, Submit { session, text, .. }]
            if uuid == session && text == "fix the parser"
    ));
    app.dispatch(Command::Focus(id));
    assert!(!app.awaiting_terminal(id));
    app.fail_setup(id, "failed".into());
    app.edit_draft(id, String::new());
    app.dispatch(Command::Focus(id));
    assert!(matches!(
        app.current().unwrap().setup,
        Some(Setup::Failed(_))
    ));
    assert!(!app.awaiting_terminal(id));
    assert!(app.take_workspace_commands().is_empty());
}

#[test]
fn attached_clients_cannot_place_a_checkout_locally() {
    let mut app = client();
    let (id, _) = app
        .create_shared(
            "/work".into(),
            NewSession {
                prepare: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    app.take_workspace_commands();
    assert_eq!(
        app.place(id, "/elsewhere".into(), None),
        Err(SessionError::DaemonRequired)
    );
    assert_eq!(app.current().unwrap().directory, PathBuf::from("/work"));
    assert!(app.take_workspace_commands().is_empty());
}

#[test]
fn mounted_sessions_keep_their_catalog_and_never_claim_local_rows() {
    struct LocalOnly;
    impl SessionLocks for LocalOnly {
        fn reserved(&self, _: Uuid) -> bool {
            panic!("remote reservation")
        }
        fn adopt(&self, _: Uuid) {
            panic!("remote adoption")
        }
        fn has_reserved(&self) -> bool {
            false
        }
        fn refresh_reserved(&self) {}
    }
    let mut app = client();
    app.locks = Some(Box::new(LocalOnly));
    app.default_backend = "local".into();
    app.remote_default("studio", Some("other".into()));
    app.remote_provider(
        "studio",
        "other".into(),
        Capabilities {
            history: true,
            interrupt: true,
            respond: true,
            steer: false,
        },
        vec![],
        None,
    );
    let (id, _) = app
        .create_shared(
            "/work".into(),
            NewSession {
                host: Some("studio".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(app.backend(id), "other");
    assert!(app.capabilities(id).unwrap().interrupt);
    assert!(app.set_title(id, "remote".into()));
    let uuid = app.sessions()[id.index()].uuid;
    assert!(
        matches!(app.take_workspace_commands().as_slice(),[CreateSession{host:Some(name),uuid:u,..},SetTitle{session,..}] if name=="studio" && *u==uuid && *session==uuid)
    );
    assert!(app.saved_state().sessions.is_empty());
}
