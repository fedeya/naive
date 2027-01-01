use super::*;
use naive_core::Request;

fn edit(app: &mut App, text: &str) {
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: text.into(),
    });
}

fn send(app: &mut App, text: &str) -> RunId {
    edit(app, text);
    let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    assert_eq!(submission.text, text);
    submission.run
}

fn event(app: &mut App, run: RunId, change: Change) -> bool {
    app.update(Msg::Agent(AgentEvent::turn(run, change))).redraw
}

#[test]
fn saves_external_history_and_interrupts_but_skips_transient_updates() {
    let mut app = App::default();
    app.open("/work".into());
    let run = send(&mut app, "work");
    assert!(app.update(Msg::Command(Command::Interrupt(run))).persist);
    assert!(!app.update(Msg::HistorySynced(run.session, Ok(0))).persist);
    assert!(app.update(Msg::HistorySynced(run.session, Ok(1))).persist);
    let background = app.update(Msg::Agent(AgentEvent::Background { run, count: 1 }));
    assert!(background.redraw && !background.persist);
    assert!(!app.update(Msg::Wake).persist);
}

#[test]
fn subscribers_keep_independent_drafts_undo_anchors_and_focus() {
    let mut author = App::default();
    author.open("/work".into());
    let id = author.current().unwrap().id;
    let (mut viewer, first) = App::restore(author.saved_state());
    viewer.dispatch(first);
    viewer.edit_draft(id, "private".into());
    viewer.edit_draft(id, "same text".into());
    let anchor = Anchor {
        turn: 0,
        item: 0,
        offset: 1,
    };
    viewer.dispatch(Command::Read {
        window: viewer.panels.native_transcript(),
        session: id,
        anchor: Some(anchor),
    });
    viewer.open("/other".into());
    viewer.dispatch(Command::Insert);
    let focused = viewer.current().unwrap().id;

    edit(&mut author, "same text");
    let Effect::Agent(Action::Submit(submission)) = author.dispatch(Command::Submit) else {
        panic!()
    };
    let live = LiveTurn::submitted("p".into(), &submission);
    let run = viewer.observe_turn(id, live.into()).unwrap();
    assert_eq!(viewer.sessions()[id.index()].draft, "same text");
    event(
        &mut viewer,
        run,
        Change::Finished(Outcome::Failed("rejected".into())),
    );
    assert_eq!(viewer.current().unwrap().id, focused);
    assert_eq!(viewer.mode(), Mode::Insert);
    assert_eq!(viewer.anchor(id), Some(anchor));
    assert_eq!(author.anchor(id), None);
    assert_eq!(author.current().unwrap().draft, "");
    assert!(!viewer.sessions()[id.index()].send_failed);
    event(
        &mut author,
        submission.run,
        Change::Finished(Outcome::Failed("rejected".into())),
    );
    assert!(author.current().unwrap().send_failed);
    viewer.dispatch(Command::Alternate);
    let session = viewer.current().unwrap();
    assert_eq!(session.uuid, author.current().unwrap().uuid);
    assert_eq!(session.draft, "same text");
    assert_eq!(viewer.take_draft_edits(session), ["", "private"]);
}

#[test]
fn observing_a_finished_turn_and_a_follow_up_keeps_the_private_draft() {
    let mut viewer = App::default();
    viewer.open("/work".into());
    let id = viewer.current().unwrap().id;
    viewer.edit_draft(id, "private".into());
    let joined = || {
        LiveTurn::joined(
            RunId::session(id),
            ConversationRef {
                provider: "p".into(),
                native_id: "n".into(),
            },
            "hello".into(),
        )
    };
    let mut finished = joined();
    finished.apply(Change::Finished(Outcome::Completed));
    let old = viewer.observe_turn(id, finished.into()).unwrap();
    let session = viewer.current().unwrap();
    assert!(session.active_turn().is_none());
    assert_eq!(
        session.latest().unwrap().status,
        Status::Finished(Outcome::Completed)
    );

    let run = viewer.observe_turn(id, joined().into()).unwrap();
    assert!(!viewer.observe_steer(old, "stale".into(), None));
    assert!(viewer.observe_steer(run, "follow up".into(), None));
    let session = viewer.current().unwrap();
    assert_eq!(session.active_turn().unwrap().items[0].text, "follow up");
    assert_eq!(session.draft_for_save(), "private");
    event(&mut viewer, run, Change::Steered(Err("rejected".into())));
    assert_eq!(viewer.current().unwrap().draft, "private");
}

#[test]
fn creating_a_duplicate_thread_neither_rebinds_it_nor_changes_focus() {
    let mut app = App::default();
    app.open("/work".into());
    let parent = app.current().unwrap().id;
    let create = || ChildOptions {
        native_id: Some("thread".into()),
        ..Default::default()
    };
    assert!(matches!(
        app.create_child(parent, create()).unwrap().1,
        Effect::Agent(Action::LoadHistory { follow: true, .. })
    ));
    app.dispatch(Command::Focus(parent));
    assert!(app.create_child(parent, create()).is_err());
    assert_eq!(app.current().unwrap().id, parent);
    assert_eq!(app.sessions().len(), 2);
}

#[test]
fn attaching_survives_input_and_never_shares_a_thread() {
    let mut app = App::default();
    app.open("/work".into());
    let current = app.current().unwrap().id;
    let attach = |background| NewSession {
        conversation: Some(ConversationRef {
            provider: "other".into(),
            native_id: "thread".into(),
        }),
        backend: Some("other".into()),
        title: Some("Imported".into()),
        project: Some("/repo".into()),
        background,
        ..Default::default()
    };
    let (first, effect) = app.launch("/tree".into(), attach(true)).unwrap();
    assert_eq!(effect, Effect::Open(first, "/tree".into()));
    let (second, _) = app.launch("/tree".into(), attach(false)).unwrap();
    let (missing, _) = app.launch("/gone".into(), attach(false)).unwrap();
    app.dispatch(Command::Insert);
    app.update(Msg::Resolved(missing, Err("missing".into())));
    assert!(app.take_launched()[0].1.is_err());

    assert!(app.update(Msg::Resolved(first, Ok("/tree".into()))).persist);
    let (token, result) = app.take_launched().pop().unwrap();
    let session = &app.sessions()[result.unwrap().index()];
    assert_eq!(token, first);
    assert_eq!(session.directory, PathBuf::from("/tree"));
    assert_eq!(session.project(), PathBuf::from("/repo"));
    assert_eq!(app.backend(session.id), "other");
    assert_eq!(app.current().unwrap().id, current);

    app.update(Msg::Resolved(second, Ok("/tree".into())));
    assert!(app.take_launched()[0].1.is_err());
    assert!(app.launch("/tree".into(), attach(false)).is_err());
    for id in [" ", "\0thread"] {
        let mut invalid = attach(false);
        invalid.conversation.as_mut().unwrap().native_id = id.into();
        assert!(app.launch("/tree".into(), invalid).is_err());
    }
    assert_eq!(app.sessions().len(), 2);
}

#[test]
fn a_launched_session_works_in_the_background_whatever_the_user_does() {
    let mut app = App::default();
    app.open("/work".into());
    edit(&mut app, "unfinished");
    let current = app.current().unwrap().id;
    let task = |backend: &str, prepare| NewSession {
        backend: Some(backend.into()),
        prompt: Some("fix it".into()),
        title: Some("Fix".into()),
        prepare,
        background: true,
        ..Default::default()
    };
    let (now, _) = app.launch("/a".into(), task("agent", false)).unwrap();
    let (later, _) = app.launch("/b".into(), task("agent", true)).unwrap();
    app.dispatch(Command::Insert);
    edit(&mut app, "still typing");
    let Effect::Agent(Action::Submit(sent)) =
        app.update(Msg::Resolved(now, Ok("/a".into()))).effect
    else {
        panic!()
    };
    assert_eq!(
        (sent.text.as_str(), &sent.directory),
        ("fix it", &"/a".into())
    );
    assert_eq!(app.backend(sent.run.session), "agent");
    assert_eq!(app.take_launched(), [(now, Ok(sent.run.session))]);

    let update = app.update(Msg::Resolved(later, Ok("/b".into())));
    assert_eq!(update.effect, Effect::None);
    let queued = app.take_launched()[0].1.clone().unwrap();
    assert!(app.sessions()[queued.index()].queued());
    assert_eq!(app.take_setup_events().len(), 2);
    assert!(app.begin_setup(queued));
    let Effect::Open(place, _) = app.place(queued, "/tree".into(), None).unwrap() else {
        panic!()
    };
    let Effect::Agent(Action::Submit(sent)) =
        app.update(Msg::Resolved(place, Ok("/tree".into()))).effect
    else {
        panic!()
    };
    assert_eq!(sent.directory, PathBuf::from("/tree"));

    app.update(Msg::Disconnected("gone".into(), "not installed".into()));
    let mut outdated = task("agent", false);
    outdated.options.insert("model".into(), "old".into());
    for (new, reason) in [(task("gone", false), "installed"), (outdated, "options")] {
        let (token, _) = app.launch("/a".into(), new).unwrap();
        let update = app.update(Msg::Resolved(token, Ok("/a".into())));
        assert_eq!(update.effect, Effect::None);
        assert!(
            app.take_launched()[0]
                .1
                .as_ref()
                .unwrap_err()
                .contains(reason)
        );
    }
    assert_eq!(app.sessions().len(), 3);
    assert_eq!(app.current().unwrap().id, current);
    assert_eq!(app.current().unwrap().draft, "still typing");
}

#[test]
fn background_child_uses_its_own_backend_without_steering_or_focusing() {
    let mut app = App::default();
    app.open("/work".into());
    let run = send(&mut app, "parent task");
    app.projection
        .workspace
        .set_option(run.session, "model".into(), "parent-only".into());
    edit(&mut app, "new draft");
    let launch = |app: &mut App, expected: &str| {
        app.create_child(
            run.session,
            ChildOptions {
                background: true,
                backend: Some("other".into()),
                consume: Some(expected.into()),
                prompt: Some("child task".into()),
                ..Default::default()
            },
        )
    };
    assert!(launch(&mut app, "stale").is_err());
    assert_eq!(app.sessions().len(), 1);
    assert_eq!(app.current().unwrap().draft, "new draft");
    let Ok((_, Effect::Agent(Action::Submit(child)))) = launch(&mut app, "new draft") else {
        panic!()
    };
    assert_eq!(child.text, "child task");
    assert_eq!(child.directory, PathBuf::from("/work"));
    assert!(child.conversation.is_none());
    assert!(!child.options.contains_key("model"));
    assert_eq!(app.backend(child.run.session), "other");
    assert_ne!(child.run.session, run.session);
    let parent = app.current().unwrap();
    assert_eq!(parent.active_turn().unwrap().id, run);
    assert!(parent.draft.is_empty());
}

#[test]
fn steer_shows_delivery_in_place_and_preserves_newer_edits() {
    let mut app = App::default();
    app.open("/a".into());
    let run = send(&mut app, "start");
    let provider = app.backend(run.session).to_owned();
    event(
        &mut app,
        run,
        Change::Started(ConversationRef {
            provider: provider.clone(),
            native_id: "thread".into(),
        }),
    );
    edit(&mut app, "more");
    assert_eq!(app.dispatch(Command::Submit), Effect::None);
    app.update(Msg::BackendCapabilities(
        provider,
        Capabilities {
            history: true,
            interrupt: true,
            respond: true,
            steer: true,
        },
    ));
    let steer = Effect::Agent(Action::Steer {
        run,
        text: "more".into(),
        origin: None,
    });
    assert_eq!(app.dispatch(Command::Submit), steer);
    assert!(app.current().unwrap().draft.is_empty());
    assert_eq!(app.saved_state().sessions[0].draft, "more");
    assert_eq!(app.dispatch(Command::Submit), Effect::None);
    event(&mut app, run, Change::Steered(Err("rejected".into())));
    assert_eq!(app.current().unwrap().draft, "more");
    assert_eq!(app.dispatch(Command::SubmitDraft(run.session)), steer);
    edit(&mut app, "next");
    event(&mut app, run, Change::Steered(Ok(())));
    let session = app.current().unwrap();
    assert_eq!(session.draft, "next");
    let turn = session.active_turn().unwrap();
    assert_eq!(turn.id, run);
    assert_eq!(turn.items.len(), 2);
    assert_eq!(turn.items[0].info.status, ItemStatus::Failed);
    assert_eq!(turn.items[1].info.status, ItemStatus::Completed);
    assert_eq!(turn.items[1].text, "more");
    assert!(!turn.items[0].info.is_tool());
    assert!(matches!(
        app.dispatch(Command::Submit),
        Effect::Agent(Action::Steer { .. })
    ));
    let update = app.update(Msg::Agent(AgentEvent::turn(run, Change::Steered(Ok(())))));
    assert!(update.persist);
    assert!(app.current().unwrap().draft.is_empty());
    edit(&mut app, "late");
    app.dispatch(Command::Submit);
    event(&mut app, run, Change::Finished(Outcome::Completed));
    event(&mut app, run, Change::Steered(Ok(())));
    assert_eq!(app.current().unwrap().draft, "late");
}

#[test]
fn a_rename_is_saved_and_survives_later_prompts() {
    let mut app = App::default();
    app.open("/src/app".into());
    let run = send(&mut app, "Keep the title after restart");
    edit(&mut app, "next draft");
    app.open("/other".into());
    event(
        &mut app,
        run,
        Change::Started(ConversationRef {
            provider: "codex".into(),
            native_id: "one".into(),
        }),
    );
    event(&mut app, run, Change::Finished(Outcome::Completed));
    let before = app.organized();
    assert!(app.set_title(run.session, "Persistent session titles".into()));
    assert_eq!(app.organized(), before + 1);
    assert_eq!(
        app.saved_state().sessions[0].title.as_deref(),
        Some("Persistent session titles")
    );
    assert_eq!(app.sessions()[0].draft, "next draft");
    assert_eq!(app.current().unwrap().meta.title, None);
    app.dispatch(Command::Alternate);
    let followup = send(&mut app, "Another question");
    event(&mut app, followup, Change::Finished(Outcome::Completed));
    assert_eq!(
        app.sessions()[0].meta.title.as_deref(),
        Some("Persistent session titles")
    );
}

#[test]
fn native_titles_follow_the_setting_and_preserve_manual_renames() {
    for enabled in [true, false] {
        let mut app = App {
            titles: enabled,
            default_backend: "opencode".into(),
            ..App::default()
        };
        app.open("/a".into());
        edit(&mut app, "Original\nMore");
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        assert_eq!(
            submission.title_seed.as_deref(),
            enabled.then_some("Original")
        );
        let run = submission.run;
        let conversation = ConversationRef {
            provider: "opencode".into(),
            native_id: "first".into(),
        };
        app.update(Msg::BackendCapabilities(
            "opencode".into(),
            Capabilities {
                history: true,
                steer: true,
                interrupt: true,
                respond: true,
            },
        ));
        app.update(Msg::Agent(AgentEvent::turn(
            run,
            Change::Started(conversation.clone()),
        )));
        event(&mut app, run, Change::Finished(Outcome::Completed));
        app.open("/b".into());
        let suggest = || {
            Msg::Agent(AgentEvent::Title {
                session: run.session,
                conversation: conversation.clone(),
                seed: "Original".into(),
                title: "Generated".into(),
            })
        };
        let update = app.update(suggest());
        assert_eq!((update.redraw, update.persist), (enabled, enabled));
        let expected = if enabled { "Generated" } else { "Original" };
        assert_eq!(
            app.saved_state().sessions[0].title.as_deref(),
            Some(expected)
        );
        assert!(app.current().unwrap().meta.title.is_none());
        assert!(app.projection.workspace.replace_title(
            run.session,
            &conversation,
            expected,
            "Manual".into()
        ));
        assert!(!app.update(suggest()).persist);
        assert_eq!(app.sessions()[0].meta.title.as_deref(), Some("Manual"));
        app.dispatch(Command::Alternate);
        edit(&mut app, "Next");
        let Effect::Agent(Action::Submit(next)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        assert!(next.title_seed.is_none());
    }
}

#[test]
fn title_comes_from_the_accepted_prompt_even_after_the_draft_changes() {
    let mut app = App::default();
    app.open("/app".into());
    let run = send(&mut app, "  Review\tthe API  \nDetailed instructions");
    edit(&mut app, "my next draft");
    assert_eq!(app.current().unwrap().meta.title, None);
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "thread".into(),
    };
    let update = app.update(Msg::Agent(AgentEvent::turn(
        run,
        Change::Started(conversation.clone()),
    )));
    assert!(update.persist);
    assert_eq!(update.effect, Effect::None);
    let saved = app.saved_state();
    assert_eq!(saved.sessions[0].title.as_deref(), Some("Review the API"));
    assert_eq!(saved.sessions[0].draft, "my next draft");
    event(&mut app, run, Change::Finished(Outcome::Completed));
    let next = send(&mut app, "Something else");
    event(&mut app, next, Change::Started(conversation));
    assert_eq!(
        app.current().unwrap().meta.title.as_deref(),
        Some("Review the API")
    );
}

#[test]
fn history_fills_missing_titles_once_and_keeps_saved_titles() {
    let mut app = App::default();
    app.open("/app".into());
    let mut state = app.saved_state();
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "legacy".into(),
    };
    state.sessions[0].conversation = Some(conversation.clone());
    let expected = "🍊".repeat(80);
    for prompt in ["🍊".repeat(120), "Different history".into()] {
        let (mut app, first) = App::restore(state);
        app.dispatch(first);
        let update = app.update(Msg::Agent(AgentEvent::History {
            older: None,
            session: app.current().unwrap().id,
            conversation: conversation.clone(),
            result: Ok(vec![naive_core::HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt,
                items: vec![],
                outcome: Outcome::Completed,
            }]),
        }));
        assert!(update.persist);
        state = app.saved_state();
        assert_eq!(state.sessions[0].title.as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn events_reach_only_the_dialog_and_the_discovery_on_screen() {
    let mut app = App::default();
    dialog(&mut app);
    let old = app.float().unwrap().id();
    assert_eq!(app.discover(), Effect::Discover(1));
    dismiss(&mut app);
    dialog(&mut app);
    assert_eq!(app.discover(), Effect::Discover(2));
    assert!(!app.update(Msg::Discovered(1, vec!["/old".into()])).redraw);
    let paths = vec!["/new".into()];
    assert_eq!(
        app.update(Msg::Discovered(2, paths.clone())).effect,
        Effect::Ui(UiEvent::Discovered(paths))
    );
    let enter = FloatAction::Key("<CR>".into());
    assert_eq!(
        app.dispatch(Command::Float(old, enter.clone())),
        Effect::None
    );
    let id = app.float().unwrap().id();
    assert_eq!(
        app.dispatch(Command::Float(id, enter.clone())),
        Effect::Ui(UiEvent::Float(enter))
    );
    assert_eq!(
        app.resolve("/new".into(), OpenIntent::Resume),
        Effect::Open(3, "/new".into())
    );
    let edit = FloatAction::Edit {
        text: "x".into(),
        mode: Mode::Insert,
    };
    app.dispatch(Command::Float(id, edit));
    assert!(!app.update(Msg::Resolved(3, Ok("/new".into()))).redraw);
    assert!(app.current().is_none());
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(app.float().unwrap().text, "x");
}

#[test]
fn new_session_in_the_same_project_has_its_own_draft_and_thread() {
    let mut app = App::default();
    app.open("/work/app".into());
    let first = send(&mut app, "review");
    event(
        &mut app,
        first,
        Change::Started(ConversationRef {
            provider: "codex".into(),
            native_id: "first".into(),
        }),
    );
    edit(&mut app, "follow up");
    dialog(&mut app);
    app.discover();
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(
        app.resolve(
            "/work/app".into(),
            OpenIntent::Create(NewSession::default())
        ),
        Effect::Open(2, "/work/app".into())
    );
    let created = app.update(Msg::Resolved(2, Ok("/work/app".into())));
    assert!(created.persist);
    assert_eq!(created.effect, Effect::Connect("".into(), None));
    assert!(app.float().is_none());
    assert_eq!(app.mode(), Mode::Insert);
    let second = app.current().unwrap();
    assert!(second.draft.is_empty());
    assert!(second.meta.conversation.is_none());
    assert_eq!(app.label(second), "app");
    let second = send(&mut app, "test");
    assert_ne!(first.session, second.session);
    app.dispatch(Command::Alternate);
    assert_eq!(app.current().unwrap().draft, "follow up");
    assert_eq!(app.current().unwrap().active_turn().unwrap().id, first);
    app.open("/elsewhere".into());
    app.open("/work/app".into());
    assert_eq!(app.current().unwrap().id, first.session);
    assert_eq!(app.sessions().len(), 3);
}

#[test]
fn dismissing_a_new_session_picker_preserves_prompt_focus_and_ignores_late_results() {
    let mut app = App::default();
    app.open("/a".into());
    app.dispatch(Command::Insert);
    edit(&mut app, "unfinished");
    dialog(&mut app);
    app.discover();
    assert_eq!(
        app.resolve("/a".into(), OpenIntent::Create(NewSession::default())),
        Effect::Open(2, "/a".into())
    );
    dismiss(&mut app);
    assert!(!app.update(Msg::Resolved(2, Ok("/a".into()))).redraw);
    assert!(!app.update(Msg::Discovered(1, vec![])).redraw);
    assert!(app.float().is_none());
    assert_eq!(app.sessions().len(), 1);
    assert_eq!(app.mode(), Mode::Insert);
    assert_eq!(app.current().unwrap().draft, "unfinished");
}

#[test]
fn switching_preserves_new_edits_and_routes_hidden_items_and_requests() {
    let mut app = App::default();
    app.open("/a".into());
    let a = send(&mut app, "first");
    assert_eq!(app.dispatch(Command::Submit), Effect::None);
    edit(&mut app, "changed");
    edit(&mut app, "first");
    app.open("/b".into());
    let b = send(&mut app, "second");
    event(
        &mut app,
        b,
        Change::Started(ConversationRef {
            provider: "test".into(),
            native_id: "thread".into(),
        }),
    );
    assert_eq!(app.current().unwrap().draft, "");
    edit(&mut app, "later");
    event(
        &mut app,
        a,
        Change::Started(ConversationRef {
            provider: "test".into(),
            native_id: "thread".into(),
        }),
    );
    for text in ["a", "b"] {
        assert!(!event(
            &mut app,
            a,
            Change::Delta {
                item: "1".into(),
                text: text.into()
            }
        ));
    }
    assert_eq!(app.sessions()[0].latest().unwrap().items[0].text, "ab");
    event(
        &mut app,
        a,
        Change::Final {
            item: "1".into(),
            text: "abc".into(),
        },
    );
    for _ in 0..2 {
        assert!(event(
            &mut app,
            a,
            Change::Requested(Request {
                data: Default::default(),
                id: "r".into(),
                kind: "question".into(),
                title: "Choose".into(),
                description: "Pick one".into(),
                actions: vec![RequestAction {
                    id: "later".into(),
                    detail: None,
                    label: "Later".into()
                }],
                responding: false,
            })
        ));
    }
    assert_eq!(app.current().unwrap().draft, "later");
    let response = Response {
        run: a,
        request: "r".into(),
        action: "later".into(),
        text: None,
    };
    let reply = || Command::Respond(response.clone());
    assert_eq!(app.dispatch(reply()), Effect::None);
    app.dispatch(Command::Alternate);
    let turn = app.current().unwrap().active_turn().unwrap();
    assert_eq!(turn.items[0].text, "abc");
    assert_eq!(turn.requests.len(), 1);
    assert_eq!(
        app.dispatch(Command::Respond(Response {
            action: "unknown".into(),
            ..response.clone()
        })),
        Effect::None
    );
    assert_eq!(
        app.dispatch(reply()),
        Effect::Agent(Action::Respond(response.clone()))
    );
    assert_eq!(app.dispatch(reply()), Effect::None);
    event(
        &mut app,
        a,
        Change::ResponseFailed {
            request: "r".into(),
            reason: "Queue full".into(),
        },
    );
    assert_eq!(
        app.dispatch(reply()),
        Effect::Agent(Action::Respond(response.clone()))
    );
    event(&mut app, a, Change::Resolved("r".into()));
    assert_eq!(app.dispatch(reply()), Effect::None);
    assert_eq!(app.current().unwrap().draft, "first");
    event(&mut app, a, Change::Finished(Outcome::Completed));
    let follow = send(&mut app, "follow up");
    assert!(!event(&mut app, a, Change::Finished(Outcome::Interrupted)));
    assert_eq!(app.current().unwrap().active_turn().unwrap().id, follow);
    app.update(Msg::Disconnected("test".into(), "gone".into()));
    assert_eq!(app.current().unwrap().draft, "follow up");
    assert_eq!(app.sessions()[1].draft, "later");
    assert!(app.sessions().iter().all(|s| s.active_turn().is_none()));
}

#[test]
fn disconnect_only_ends_turns_for_the_failed_provider() {
    let mut app = App {
        default_backend: "second".into(),
        ..App::default()
    };
    app.open("/one".into());
    let a = send(&mut app, "first");
    event(
        &mut app,
        a,
        Change::Started(ConversationRef {
            provider: "first".into(),
            native_id: "id".into(),
        }),
    );
    app.open("/two".into());
    let b = send(&mut app, "second");
    app.update(Msg::Disconnected("first".into(), "gone".into()));
    assert_eq!(app.sessions()[0].draft, "first");
    assert!(app.sessions()[0].active_turn().is_none());
    assert_eq!(app.current().unwrap().active_turn().unwrap().id, b);
    assert_eq!(app.notice(), None);
    event(&mut app, b, Change::Finished(Outcome::Completed));
    send(&mut app, "still connected");
}

#[test]
fn interruption_before_confirmation_restores_only_an_untouched_prompt() {
    let mut app = App::default();
    app.open("/a".into());
    for edited in [false, true] {
        let run = send(&mut app, "prompt");
        if edited {
            edit(&mut app, "next");
        }
        let expected = if edited { "next" } else { "prompt" };
        assert_eq!(app.saved_state().sessions[0].draft, expected);
        event(&mut app, run, Change::Finished(Outcome::Interrupted));
        let session = app.current().unwrap();
        assert_eq!(session.draft, expected);
        assert_eq!(
            session.latest().unwrap().prompt_status,
            ItemStatus::Interrupted
        );
    }
}

#[test]
fn late_failure_restores_only_an_untouched_draft() {
    let mut app = App::default();
    app.open("/a".into());
    for edited in [false, true] {
        let run = send(&mut app, "prompt");
        event(
            &mut app,
            run,
            Change::Started(ConversationRef {
                provider: "test".into(),
                native_id: "thread".into(),
            }),
        );
        if edited {
            edit(&mut app, "new");
        }
        event(
            &mut app,
            run,
            Change::Finished(Outcome::Failed("authentication".into())),
        );
        assert_eq!(
            app.current().unwrap().draft,
            if edited { "new" } else { "prompt" }
        );
    }
}
