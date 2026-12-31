use super::*;
use naive_client::{Action, AgentEvent, Change};
use naive_ui::Workspace;

#[tokio::test]
async fn a_lua_backend_and_the_default_picker_exchange_an_arbitrary_action() {
    use naive_backend::{Event, Host};
    use naive_client::Status;
    use tokio::time::{Duration, timeout};

    let config = load_file(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/requests.lua"),
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    let (mut host, mut events) = Host::new(config.backends);
    app.open("/a".into());
    let session = app.current().unwrap().id;
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session,
            text: "TEST".into(),
        },
    );
    let Effect::Agent(submit) = run(&mut rt, &mut app, Command::Submit) else {
        panic!()
    };
    host.send("choices", submit).unwrap();
    let mut replied = false;
    loop {
        match timeout(Duration::from_secs(3), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            Event::Capabilities(name, caps) => {
                assert!(caps.respond);
                rt.update(&mut app, Msg::BackendCapabilities(name, caps));
            }
            Event::Agent(event) => {
                rt.update(&mut app, Msg::Agent(event));
                let turn = app.current().unwrap().latest().unwrap();
                if !turn.active() {
                    assert!(replied);
                    assert_eq!(
                        turn.status,
                        Status::Finished(naive_client::Outcome::Completed)
                    );
                    assert_eq!(turn.items[0].text, "test");
                    assert!(turn.requests.is_empty());
                    break;
                }
                if turn.requests.is_empty() || replied {
                    continue;
                }
                assert_eq!(turn.requests[0].kind, "choice");
                let panes = rt.compose(&mut app, 110, 20);
                let request = panes
                    .iter()
                    .position(|p| app.panels.get(p.id).is_some_and(|p| p.title == "Requests"));
                let request = request.unwrap();
                let heading = panes[request - 1].text.as_ref().unwrap();
                let title = &heading.lines[0].spans[0].text;
                assert!(title.contains("Format the prompt"), "{title}");
                assert_eq!(panes[request].document.as_ref().unwrap().rows.len(), 2);
                assert_eq!(
                    run(&mut rt, &mut app, window_key(&config.keymap, "n")),
                    Effect::None
                );
                run(&mut rt, &mut app, window_key(&config.keymap, " r"));
                assert_eq!(shown(&mut rt, &mut app).rows.len(), 2);
                filter(&mut rt, &mut app, "lower");
                let Effect::Agent(action @ Action::Respond(_)) = press(&mut rt, &mut app, "<CR>")
                else {
                    panic!()
                };
                assert!(app.float().is_none());
                assert!(app.current().unwrap().active_turn().unwrap().requests[0].responding);
                host.send("choices", action).unwrap();
                replied = true;
            }
            Event::Options(..) => {}
            Event::Disconnected(_, reason) => panic!("{reason}"),
        }
    }
    drop(events);
    host.shutdown().await;
}

fn pending_request(id: &str) -> Change {
    Change::Requested(naive_client::Request {
        data: Default::default(),
        id: id.into(),
        kind: "review".into(),
        title: "Review".into(),
        description: "Inspect changes".into(),
        responding: false,
        actions: vec![naive_client::RequestAction {
            id: "inspect".into(),
            detail: None,
            label: "Inspect".into(),
        }],
    })
}

#[test]
fn a_stale_choice_never_targets_another_request_or_another_run() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    let start = |rt: &mut Runtime, app: &mut App| {
        run(
            rt,
            app,
            Command::SetDraft {
                session,
                text: "test".into(),
            },
        );
        let Effect::Agent(Action::Submit(s)) = run(rt, app, Command::Submit) else {
            panic!()
        };
        s.run
    };
    let first = start(&mut rt, &mut app);
    let emit = |rt: &mut Runtime, app: &mut App, run, change| {
        rt.update(app, Msg::Agent(AgentEvent::turn(run, change)));
    };
    for id in ["a", "b"] {
        emit(&mut rt, &mut app, first, pending_request(id));
    }
    rt.compose(&mut app, 100, 24);
    run(&mut rt, &mut app, window_key(&config.keymap, " r"));
    assert_eq!(shown(&mut rt, &mut app).rows.len(), 2);
    emit(&mut rt, &mut app, first, Change::Resolved("a".into()));
    assert_eq!(press(&mut rt, &mut app, "<CR>"), Effect::None);
    assert!(!app.current().unwrap().active_turn().unwrap().requests[0].responding);
    rt.compose(&mut app, 100, 24);
    run(&mut rt, &mut app, window_key(&config.keymap, " r"));
    emit(
        &mut rt,
        &mut app,
        first,
        Change::Finished(naive_client::Outcome::Completed),
    );
    let second = start(&mut rt, &mut app);
    emit(&mut rt, &mut app, second, pending_request("b"));
    assert_eq!(press(&mut rt, &mut app, "<CR>"), Effect::None);
    assert!(!app.current().unwrap().active_turn().unwrap().requests[0].responding);
}

#[test]
fn a_custom_component_can_respond_without_trusting_mutable_lua_ids() {
    let config = parse(
        r#"
      require("naive.defaults").setup({
        requests = function(ctx)
          local item = ctx.session.requests[1]
          if not item then return end
          item.id = "other"
          local rows = {}
          for i, action in ipairs(item.actions) do
            rows[i] = { id=action.id, text={naive.ui.span("Custom "..action.label)},
              on_activate=function() naive.requests.respond(item, action.id, "Check dependencies") end }
          end
          return require("naive.ui.rows").view(ctx.session.conversation,"review"):document(rows,{key="review", title="Review", height=1})
        end,
      })
      naive.keymap.set("n", "r", function()
        naive.requests.respond(naive.requests.list()[1], "inspect")
        error("discard me")
      end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session,
            text: "test".into(),
        },
    );
    let Effect::Agent(Action::Submit(s)) = run(&mut rt, &mut app, Command::Submit) else {
        panic!()
    };
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(s.run, pending_request("original"))),
    );
    let pane = rt
        .compose(&mut app, 100, 24)
        .iter()
        .find(|p| app.panels.get(p.id).unwrap().title == "Review")
        .unwrap();
    assert_eq!(
        pane.document.as_ref().unwrap().rows[0].line.spans[0].text,
        "Custom Inspect"
    );
    let click = Command::ClickItem(
        pane.id,
        pane.document.as_ref().unwrap().rows[0].key.clone(),
        0,
    );
    assert_eq!(
        run(&mut rt, &mut app, window_key(&config.keymap, "r")),
        Effect::None
    );
    assert!(app.notice().unwrap().contains("discard me"));
    let Effect::Agent(Action::Respond(response)) = run(&mut rt, &mut app, click.clone()) else {
        panic!()
    };
    assert_eq!(response.run, s.run);
    assert_eq!(response.request, "original");
    assert_eq!(response.action, "inspect");
    assert_eq!(response.text.as_deref(), Some("Check dependencies"));
    assert_eq!(run(&mut rt, &mut app, click), Effect::None);
}

#[test]
fn agents_are_idle_once_their_background_work_ends() {
    let mut rt = parse(
        r#"
        naive.g.sounds = false
        naive.g.github = false
        events = {}
        local streams = naive.sessions.events
        local stop
        streams.started:on(function(event)
          if stop then stop() end
          local state = naive.sessions.state(event.session)
          stop = naive.state.watch(function() return state:get().background end, function(count)
            table.insert(events, "background/" .. count)
          end)
        end)
        for name, stream in pairs({ finish = streams.finished, idle = streams.idle }) do
          stream:on(function(event)
            table.insert(events, name .. "/" .. event.session.background)
          end)
        end
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    let submit = |rt: &mut Runtime, app: &mut App| {
        let text = "test".into();
        app.dispatch(Command::SetDraft { session, text });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let reference = naive_client::ConversationRef {
            provider: "claude".into(),
            native_id: "a".into(),
        };
        let run = submission.run;
        let change = Change::Started(reference);
        rt.update(app, Msg::Agent(AgentEvent::turn(run, change)));
        run
    };
    let settle = |rt: &mut Runtime, app: &mut App| -> String {
        while rt.keep_alive() {
            rt.update(app, Msg::Timer);
        }
        let take = "local all = table.concat(events, ' ') events = {} return all";
        rt.lua.load(take).eval().unwrap()
    };
    let finished = || Change::Finished(naive_client::Outcome::Completed);

    let first = submit(&mut rt, &mut app);
    for count in [1, 1] {
        rt.update(
            &mut app,
            Msg::Agent(AgentEvent::Background { run: first, count }),
        );
    }
    let change = finished();
    rt.update(&mut app, Msg::Agent(AgentEvent::turn(first, change)));
    assert_eq!(settle(&mut rt, &mut app), "background/1 finish/1");
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::Background {
            run: first,
            count: 0,
        }),
    );
    assert_eq!(settle(&mut rt, &mut app), "background/0 idle/0");

    let second = submit(&mut rt, &mut app);
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::Background {
            run: first,
            count: 3,
        }),
    );
    let change = finished();
    rt.update(&mut app, Msg::Agent(AgentEvent::turn(second, change)));
    assert_eq!(settle(&mut rt, &mut app), "finish/0 idle/0");
}

#[test]
fn turn_listeners_skip_duplicate_requests_and_stale_events() {
    let mut rt = parse(
        r#"
        naive.g.sounds = false
        naive.g.github = false
        events = {}
        naive.sessions.events.request:on(function(event)
          table.insert(events, event.session.id .. "/" .. event.request_id .. "/" .. #event.session.requests)
        end)
        naive.sessions.events.finished:on(function(event)
          table.insert(events, event.session.id .. "/" .. event.outcome)
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "test".into(),
    });
    let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    for change in [
        pending_request("a"),
        pending_request("a"),
        pending_request("b"),
        Change::Finished(naive_client::Outcome::Interrupted),
        pending_request("late"),
        Change::Finished(naive_client::Outcome::Completed),
    ] {
        rt.update(
            &mut app,
            Msg::Agent(AgentEvent::turn(submission.run, change)),
        );
    }
    while rt.keep_alive() {
        rt.update(&mut app, Msg::Timer);
    }
    let events: String = rt
        .lua
        .load("return table.concat(events, ',')")
        .eval()
        .unwrap();
    assert_eq!(events, "1/a/1,1/b/2,1/interrupted");
    assert!(rt.process_requests().is_empty());
}

#[test]
fn backend_signals_are_transient_and_scoped_to_the_latest_run() {
    let mut team = super::delegation::Team::new(
        r#"
        signals = {}
        naive.sessions.events.signal:on(function(event)
          table.insert(signals, event.session.id .. "/" .. event.data.kind)
        end)
    "#,
    );
    let run = team.turn;
    team.finish(run, "Done");
    team.settle();
    let signal = || {
        Msg::Agent(AgentEvent::Signal {
            run,
            data: serde_json::json!({"kind":"usage"}),
        })
    };
    assert!(!team.rt.update(&mut team.app, signal()).persist);
    team.settle();
    let Effect::Agent(Action::Submit(next)) = team.app.follow_up(team.lead, "Next".into(), None)
    else {
        panic!()
    };
    assert!(!next.from_draft);
    team.rt.update(&mut team.app, signal());
    team.settle();
    assert_eq!(
        team.rt
            .lua
            .load("return table.concat(signals, ',')")
            .eval::<String>()
            .unwrap(),
        "1/usage"
    );
}

#[test]
fn start_listeners_hear_each_accepted_prompt_once_and_which_one_named_the_session() {
    use naive_client::{ConversationRef, Outcome};
    let mut rt = parse(
        r#"
        naive.g.sounds = false
        naive.g.github = false
        naive.g.titles = false
        events, started, finished = {}, {}, {}
        naive.sessions.events.finished:on(function(event) table.insert(finished, event.turn_uuid) end)
        naive.sessions.events.started:on(function(event)
          local session = event.session
          table.insert(started, event.turn_uuid)
          table.insert(events, session.title .. "/" .. session.native_id .. "/" .. tostring(event.untitled))
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    let started = || {
        Change::Started(ConversationRef {
            provider: "codex".into(),
            native_id: "thread".into(),
        })
    };
    for (text, changes) in [
        (
            "First\nmore",
            vec![started(), started(), Change::Finished(Outcome::Completed)],
        ),
        (
            "Second",
            vec![started(), Change::Finished(Outcome::Completed), started()],
        ),
    ] {
        app.dispatch(Command::SetDraft {
            session,
            text: text.into(),
        });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        for change in changes {
            rt.update(
                &mut app,
                Msg::Agent(AgentEvent::turn(submission.run, change)),
            );
        }
    }
    while rt.keep_alive() {
        rt.update(&mut app, Msg::Timer);
    }
    let events: String = rt
        .lua
        .load("return table.concat(events, ',')")
        .eval()
        .unwrap();
    assert_eq!(events, "First/thread/true,First/thread/false");
    let turns = app.current().unwrap().turns.iter();
    let turns = turns.map(|t| t.uuid.to_string()).collect::<Vec<_>>();
    for list in ["started", "finished"] {
        assert_eq!(rt.lua.globals().get::<Vec<String>>(list).unwrap(), turns);
    }
}

#[test]
fn context_use_hides_while_a_switch_to_another_agent_is_pending() {
    use naive_client::{ContextWindow, ConversationRef, Outcome};
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "work".into(),
    });
    let Effect::Agent(Action::Submit(task)) = app.dispatch(Command::Submit) else {
        panic!("expected submission")
    };
    let run = task.run;
    let context = ContextWindow {
        used: 84,
        limit: 200,
    };
    for event in [
        AgentEvent::turn(
            run,
            Change::Started(ConversationRef {
                provider: "codex".into(),
                native_id: "a".into(),
            }),
        ),
        AgentEvent::Context { run, context },
        AgentEvent::turn(run, Change::Finished(Outcome::Completed)),
    ] {
        rt.update(&mut app, Msg::Agent(event));
    }
    for (backend, shown) in [("codex", true), ("claude", false), ("codex", true)] {
        let switch = Command::SetBackend {
            options: Default::default(),
            remember: true,
            session,
            backend: backend.into(),
        };
        rt.update(&mut app, Msg::Command(switch));
        let mut texts = String::new();
        for pane in rt.compose(&mut app, 120, 24) {
            let lines = pane.text.iter().flat_map(|t| &t.lines);
            texts.extend(lines.flat_map(|l| &l.spans).map(|s| s.text.as_str()));
        }
        assert_eq!(texts.contains("ctx 42%"), shown, "{backend}: {texts}");
    }
}
