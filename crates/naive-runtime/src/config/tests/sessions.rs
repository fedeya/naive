use super::*;
use naive_client::{
    Action, AgentEvent, Change, ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot,
    ItemStatus, Outcome, Request, RunId, SavedSession, SavedState,
};

/// Saved sessions called "task 1" and so on. The last one has focus.
fn restored(count: usize) -> (Runtime, App, Command) {
    let config = parse("").unwrap();
    let key = leader_callback(&config.keymap, 's');
    let sessions = (1..=count).map(|n| SavedSession {
        directory: format!("/work/project-{n}").into(),
        project: None,
        pending: false,
        title: Some(format!("task {n}")),
        draft: String::new(),
        conversation: Some(conversation(n)),
        anchor: None,
        anchor_item_id: None,
        activity: 1,
        updated_at: 0,
        options: Default::default(),
        backend: None,
        stage: None,
        deleted: false,
    });
    let (mut app, first) = App::restore(SavedState {
        sessions: sessions.collect(),
        active: count.checked_sub(1),
        previous: None,
    });
    let mut runtime = config.runtime;
    let load = run(&mut runtime, &mut app, first);
    if count > 0 {
        assert_eq!(loading(load), count);
        history(&mut runtime, &mut app, count, "hello", "hi");
    }
    (runtime, app, key)
}

fn conversation(n: usize) -> ConversationRef {
    ConversationRef {
        provider: "".into(),
        native_id: n.to_string(),
    }
}

/// The session whose conversation was requested.
fn loading(effect: Effect) -> usize {
    let Effect::Agent(Action::LoadHistory { session, .. }) = effect else {
        panic!("{effect:?}")
    };
    session.index() + 1
}

fn message(id: &str, text: &str) -> ItemSnapshot {
    ItemSnapshot {
        id: id.into(),
        info: ItemInfo::message(ItemStatus::Completed),
        text: Some(text.into()),
    }
}

fn history(runtime: &mut Runtime, app: &mut App, n: usize, prompt: &str, reply: &str) -> Effect {
    let tool = ItemSnapshot {
        id: "tool".into(),
        info: ItemInfo {
            kind: "command".into(),
            status: ItemStatus::Completed,
            title: "cargo test".into(),
            data: Default::default(),
        },
        text: Some("a long output".into()),
    };
    let event = AgentEvent::History {
        session: app.sessions()[n - 1].id,
        conversation: conversation(n),
        result: Ok(vec![HistoricalTurn {
            prompt: prompt.into(),
            items: vec![tool, message("reply", reply)],
            outcome: Outcome::Completed,
        }]),
    };
    runtime.update(app, Msg::Agent(event)).effect
}

fn preview(runtime: &mut Runtime, app: &mut App) -> String {
    let view = runtime.float(app, 120, 30).expect("an open dialog");
    let text = view.views.iter().find_map(|(_, node)| match node {
        FloatNode::Text {
            lines,
            wrap: true,
            from_end: true,
            ..
        } => Some(lines),
        _ => None,
    });
    let line = |line: &naive_ui::Line| line.spans.iter().map(|s| s.text.as_str()).collect();
    text.unwrap()
        .iter()
        .map(line)
        .collect::<Vec<String>>()
        .join("\n")
}

fn titles(runtime: &mut Runtime, app: &mut App) -> Vec<String> {
    let rows = shown(runtime, app).rows;
    let title = |row: &String| row.chars().skip(3).take(6).collect();
    rows.iter().map(title).collect()
}

#[test]
fn moving_reads_one_saved_conversation_at_a_time_without_focusing_it() {
    let (mut runtime, mut app, key) = restored(5);
    assert_eq!(loading(run(&mut runtime, &mut app, key)), 4);
    assert!(preview(&mut runtime, &mut app).contains("Loading"));
    // Session 3 passes by while 4 is still on its way.
    for _ in 0..2 {
        assert_eq!(press(&mut runtime, &mut app, "<C-n>"), Effect::None);
    }
    let next = history(&mut runtime, &mut app, 4, "fix it", "fixed");
    assert_eq!(loading(next), 2);
    assert_eq!(
        history(&mut runtime, &mut app, 2, "explain", "because\nof this"),
        Effect::None
    );
    let text = preview(&mut runtime, &mut app);
    assert_eq!(text, "❯ explain\n\n▸ cargo test\n\nbecause\nof this");
    assert_eq!(app.current().unwrap().id.index(), 4);

    // Loaded conversations return without another request.
    press(&mut runtime, &mut app, "<C-p>");
    press(&mut runtime, &mut app, "<C-p>");
    assert!(preview(&mut runtime, &mut app).contains("fixed"));
    press(&mut runtime, &mut app, "<CR>");
    assert_eq!(app.current().unwrap().id.index(), 3);
    assert!(app.float().is_none());
}

#[test]
fn a_failed_load_shows_the_reason_and_does_not_retry_by_itself() {
    let (mut runtime, mut app, key) = restored(2);
    assert_eq!(loading(run(&mut runtime, &mut app, key)), 1);
    let failed = AgentEvent::History {
        session: app.sessions()[0].id,
        conversation: conversation(1),
        result: Err("thread missing".into()),
    };
    assert_eq!(
        runtime.update(&mut app, Msg::Agent(failed)).effect,
        Effect::None
    );
    assert_eq!(preview(&mut runtime, &mut app), "thread missing");
    press(&mut runtime, &mut app, "<C-c>");
    assert!(app.float().is_none());
}

#[test]
fn sidebar_orders_by_activity_without_moving_sessions_on_focus() {
    use naive_client::ItemId::Integer;

    let order = |runtime: &mut Runtime, app: &mut App| {
        let panes = runtime.compose(app, 100, 20);
        let sidebar = panes[0].list.as_ref().unwrap();
        sidebar
            .rows
            .iter()
            .map(|row| row.key.clone())
            .collect::<Vec<_>>()
    };
    let (mut runtime, mut app, _) = restored(3);
    let first = app.sessions()[0].id;
    let second = app.sessions()[1].id;
    run(&mut runtime, &mut app, Command::Focus(first));
    assert_eq!(order(&mut runtime, &mut app), [3, 2, 1].map(Integer));

    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session: first,
            text: "new".into(),
        },
    );
    run(&mut runtime, &mut app, Command::Focus(second));
    assert_eq!(order(&mut runtime, &mut app), [1, 3, 2].map(Integer));
    let (mut reopened, _) = App::restore(app.saved_state());
    assert_eq!(
        order(&mut parse("").unwrap().runtime, &mut reopened),
        [1, 3, 2].map(Integer)
    );
}

#[test]
fn sessions_are_ordered_by_attention_and_use_and_found_by_project() {
    let (mut runtime, mut app, key) = restored(4);
    let focus = |runtime: &mut Runtime, app: &mut App, n: usize| {
        let id = app.sessions()[n - 1].id;
        run(runtime, app, Command::Focus(id));
        history(runtime, app, n, "hello", "hi");
    };
    focus(&mut runtime, &mut app, 1);
    focus(&mut runtime, &mut app, 2);
    run(&mut runtime, &mut app, key.clone());
    let order = titles(&mut runtime, &mut app);
    assert_eq!(order, ["task 1", "task 4", "task 3", "task 2"]);
    filter(&mut runtime, &mut app, "project-3");
    assert_eq!(titles(&mut runtime, &mut app), ["task 3"]);
    press(&mut runtime, &mut app, "<C-c>");

    // An edit takes precedence over a more recent visit.
    let session = app.sessions()[2].id;
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session,
            text: "draft".into(),
        },
    );
    run(&mut runtime, &mut app, key.clone());
    assert_eq!(
        titles(&mut runtime, &mut app),
        ["task 3", "task 1", "task 4", "task 2"]
    );
    press(&mut runtime, &mut app, "<C-c>");

    // A hidden session asks for a decision while another one is in use.
    let session = app.sessions()[3].id;
    focus(&mut runtime, &mut app, 4);
    let text = "deploy".into();
    run(&mut runtime, &mut app, Command::SetDraft { session, text });
    run(&mut runtime, &mut app, Command::Submit);
    focus(&mut runtime, &mut app, 2);
    let turn = RunId { session, index: 1 };
    let mut change = |app: &mut App, change| {
        let event = AgentEvent::Turn { run: turn, change };
        runtime.update(app, Msg::Agent(event)).redraw
    };
    change(&mut app, Change::Started(conversation(4)));
    let delta = |text: &str| Change::Delta {
        item: "live".into(),
        text: text.into(),
    };
    change(&mut app, delta("one "));
    let request = Request {
        id: "r".into(),
        kind: "command".into(),
        title: "Run deploy.sh".into(),
        description: "In production".into(),
        actions: vec![],
        responding: false,
    };
    change(&mut app, Change::Requested(request));
    run(&mut runtime, &mut app, key);
    assert_eq!(titles(&mut runtime, &mut app)[0], "task 4");

    // The preview follows a session that is not on screen.
    let event = AgentEvent::Turn {
        run: turn,
        change: delta("two"),
    };
    assert!(runtime.update(&mut app, Msg::Agent(event)).redraw);
    let text = preview(&mut runtime, &mut app);
    assert!(
        text.ends_with("❯ deploy\n\none two\n\n! Run deploy.sh\nIn production"),
        "{text}"
    );
}

#[test]
fn the_picker_needs_a_session() {
    let (mut runtime, mut app, key) = restored(0);
    run(&mut runtime, &mut app, Command::Normal);
    run(&mut runtime, &mut app, key);
    assert_eq!(app.notice(), Some("No sessions yet"));
}

#[test]
fn the_revision_advances_only_with_the_conversation() {
    let config = parse(
        r#"
        naive.keymap.set("n", "P", function()
          local id = naive.sessions.list()[1].id
          local latest = naive.sessions.turns(id, { items = 1 })[1]
          naive.notify(naive.sessions.revision(id) .. "|" .. #latest.items .. latest.items[1].id)
        end)"#,
    )
    .unwrap();
    let key = window_key(&config.keymap, "P");
    let (_, mut app, _) = restored(1);
    let mut runtime = config.runtime;
    let mut read = |app: &mut App| {
        run(&mut runtime, app, key.clone());
        app.notice().unwrap().to_owned()
    };
    let first = read(&mut app);
    assert!(first.ends_with("|1reply"), "{first}");
    let session = app.sessions()[0].id;
    let text = "next".into();
    app.dispatch(Command::SetDraft { session, text });
    assert_eq!(read(&mut app), first);
    app.dispatch(Command::Submit);
    let run = RunId { session, index: 1 };
    let mut last = app.sessions()[0].revision;
    for change in [
        Change::Started(conversation(1)),
        Change::Delta {
            item: "live".into(),
            text: "one".into(),
        },
        Change::Finished(Outcome::Completed),
    ] {
        app.update(Msg::Agent(AgentEvent::Turn { run, change }));
        assert!(app.sessions()[0].revision > last);
        last = app.sessions()[0].revision;
    }
}

#[test]
fn turns_leave_out_tool_output_unless_requested() {
    let config = parse(
        r#"
        naive.keymap.set("n", "P", function()
          local id = naive.sessions.list()[1].id
          local short = naive.sessions.turns(id, { last = 1 })[1]
          local full = naive.sessions.turns(id, { output = true })[1]
          naive.notify(table.concat({
            #short.items, tostring(short.items[1].text), full.items[1].text, short.items[2].text,
          }, "|"))
        end)"#,
    )
    .unwrap();
    let key = window_key(&config.keymap, "P");
    let (_, mut app, _) = restored(1);
    let mut runtime = config.runtime;
    run(&mut runtime, &mut app, key);
    assert_eq!(app.notice(), Some("2|nil|a long output|hi"));
}

fn sidebar_pane<'a>(runtime: &'a mut Runtime, app: &mut App) -> &'a naive_ui::Pane {
    runtime
        .compose(app, 100, 24)
        .iter()
        .find(|pane| pane.list.is_some())
        .unwrap()
}

fn sidebar(runtime: &mut Runtime, app: &mut App) -> Vec<(i64, String)> {
    let rows = &sidebar_pane(runtime, app).list.as_ref().unwrap().rows;
    let text =
        |line: &Vec<naive_ui::Span>| line.iter().map(|s| s.text.as_str()).collect::<String>();
    rows.iter()
        .map(|row| {
            let naive_client::ItemId::Integer(id) = row.key else {
                panic!("{:?}", row.key)
            };
            (id, row.lines.iter().map(text).collect::<String>())
        })
        .collect()
}

fn ids(runtime: &mut Runtime, app: &mut App) -> Vec<i64> {
    let rows = sidebar(runtime, app);
    rows.into_iter().map(|(id, _)| id).collect()
}

fn active(app: &App) -> usize {
    app.current().unwrap().id.index() + 1
}

/// The bundled actions, with the second session of four in focus.
fn organized() -> (Runtime, App, [Command; 3]) {
    let map = parse("").unwrap().keymap;
    let mut keys = naive_client::PendingKeys::default();
    let next = {
        assert_eq!(keys.push(&map, ']'), None);
        let Some(Binding::Callback(id)) = keys.push(&map, 's') else {
            panic!("expected a callback")
        };
        Command::Callback(id)
    };
    let actions = [leader_callback(&map, 'd'), leader_callback(&map, 'D'), next];
    let (mut runtime, mut app, _) = restored(4);
    let id = app.sessions()[1].id;
    run(&mut runtime, &mut app, Command::Focus(id));
    history(&mut runtime, &mut app, 2, "hello", "hi");
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 2, 1]);
    (runtime, app, actions)
}

#[test]
fn settled_sessions_fold_away_until_the_next_prompt() {
    let (mut runtime, mut app, [settle, _, next]) = organized();
    let update = runtime.update(&mut app, Msg::Command(settle.clone()));
    assert!(update.persist);
    // The next session in the sidebar takes over.
    assert_eq!(loading(update.effect), 1);
    assert_eq!(app.notice(), Some("Settled · task 2"));
    assert_eq!(active(&app), 1);
    let rows = sidebar(&mut runtime, &mut app);
    assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [4, 3, 1, 0]);
    assert!(rows[3].1.contains("Settled  1"));

    // Cycling leaves it out. It is still one click away.
    history(&mut runtime, &mut app, 1, "hello", "hi");
    run(&mut runtime, &mut app, next);
    assert_eq!(active(&app), 3);
    history(&mut runtime, &mut app, 3, "hello", "hi");
    runtime.compose(&mut app, 100, 24);
    let list = sidebar_pane(&mut runtime, &mut app).id;
    let row = |id| Command::Activate(list, Some(naive_client::ItemId::Integer(id)));
    run(&mut runtime, &mut app, row(0));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0, 2]);
    run(&mut runtime, &mut app, row(0));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0]);

    // Reading it changes nothing, not even after a restart.
    let second = app.sessions()[1].id;
    run(&mut runtime, &mut app, Command::Focus(second));
    let (mut reopened, _) = App::restore(app.saved_state());
    let mut fresh = parse("").unwrap().runtime;
    assert_eq!(ids(&mut fresh, &mut reopened), [4, 3, 1, 0, 2]);

    // The same key brings it back, and so does a prompt, but not a draft.
    run(&mut runtime, &mut app, settle.clone());
    assert_eq!(app.notice(), Some("Reopened · task 2"));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 2, 1]);
    run(&mut runtime, &mut app, settle);
    run(&mut runtime, &mut app, Command::Focus(second));
    history(&mut runtime, &mut app, 2, "hello", "hi");
    runtime.compose(&mut app, 100, 24);
    run(&mut runtime, &mut app, Command::Insert);
    let submit = Command::Input(app.panel(), naive_client::InputAction::Submit);
    for (text, order) in [
        (" ", vec![4, 3, 1, 0, 2]),
        ("one more thing", vec![2, 4, 3, 1]),
    ] {
        let draft = Command::SetDraft {
            session: second,
            text: text.into(),
        };
        run(&mut runtime, &mut app, draft);
        assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0, 2]);
        let update = runtime.update(&mut app, Msg::Command(submit.clone()));
        let sent = matches!(update.effect, Effect::Agent(Action::Submit(_)));
        assert_eq!((sent, update.persist), (text != " ", text != " "));
        assert_eq!(ids(&mut runtime, &mut app), order);
    }
}

#[test]
fn the_sidebar_cursor_chooses_the_session_and_stays_in_place() {
    let (mut runtime, mut app, [settle, delete, _]) = organized();
    let list = sidebar_pane(&mut runtime, &mut app).id;
    let select = |id| Command::SelectItem(list, naive_client::ItemId::Integer(id));
    run(&mut runtime, &mut app, Command::FocusPanel(list));
    run(&mut runtime, &mut app, select(4));
    runtime.compose(&mut app, 100, 24);
    for (expected, left) in [("task 4", vec![3, 2, 1, 0]), ("task 3", vec![2, 1, 0])] {
        run(&mut runtime, &mut app, settle.clone());
        assert_eq!(app.notice(), Some(format!("Settled · {expected}").as_str()));
        assert_eq!(ids(&mut runtime, &mut app), left);
        assert_eq!((active(&app), app.panel()), (2, list));
    }
    // The heading is not a session, so nothing else gets deleted instead.
    run(&mut runtime, &mut app, select(0));
    runtime.compose(&mut app, 100, 24);
    run(&mut runtime, &mut app, delete);
    assert!(app.float().is_none());
    assert_eq!(app.notice(), Some("Move to a session first"));
}

#[test]
fn deleting_asks_first_and_keeps_the_other_ids() {
    let (mut runtime, mut app, [settle, delete, _]) = organized();
    run(&mut runtime, &mut app, delete.clone());
    press(&mut runtime, &mut app, "<C-n>");
    press(&mut runtime, &mut app, "<CR>");
    assert_eq!(app.live_sessions().count(), 4);

    run(&mut runtime, &mut app, delete.clone());
    let id = app.float().unwrap().id();
    let enter = Command::Float(id, FloatAction::Key("<CR>".into()));
    let update = runtime.update(&mut app, Msg::Command(enter));
    assert!(update.persist);
    assert_eq!(loading(update.effect), 1);
    assert_eq!(app.notice(), Some("Deleted · task 2"));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1]);
    assert!(app.saved_state().sessions[1].deleted);
    // It leaves no trace, and there is still a way back.
    assert_eq!(app.sessions()[1].title, None);
    history(&mut runtime, &mut app, 1, "hello", "hi");
    run(&mut runtime, &mut app, Command::Alternate);
    assert_eq!(active(&app), 4);

    // A running agent would continue without anyone watching.
    let session = app.current().unwrap().id;
    let text = "work".into();
    run(&mut runtime, &mut app, Command::SetDraft { session, text });
    let Effect::Agent(Action::Submit(submission)) = run(&mut runtime, &mut app, Command::Submit)
    else {
        panic!("expected a prompt")
    };
    for action in [&settle, &delete] {
        run(&mut runtime, &mut app, action.clone());
        assert!(app.notice().unwrap().contains("in progress"));
        assert!(app.float().is_none());
    }
    assert!(!app.delete(submission.run.session));
    let change = Change::Finished(Outcome::Interrupted);
    let run_id = submission.run;
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::Turn {
            run: run_id,
            change,
        }),
    );

    // Deleting every session leaves an empty workspace that still works.
    for left in (0..3).rev() {
        run(&mut runtime, &mut app, delete.clone());
        press(&mut runtime, &mut app, "<CR>");
        assert_eq!(app.live_sessions().count(), left);
        assert_eq!(app.current().is_some(), left > 0);
        runtime.compose(&mut app, 100, 24);
    }
    run(&mut runtime, &mut app, delete);
    assert_eq!(app.notice(), Some("Open a session first"));
}
