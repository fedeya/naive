use super::*;
use naive_client::{
    Action, AgentEvent, Change, ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot,
    ItemStatus, Outcome, Request, RunId, SavedSession, SavedState,
};

/// Group every session together, so that the sidebar lists them all.
const ONE_PROJECT: &str = "require('naive.sessions').group = function() return 'work', 'work' end";

/// Saved sessions called "task 1" and so on. The last one has focus.
fn restored(count: usize) -> (Runtime, App, Command) {
    let config = parse(ONE_PROJECT).unwrap();
    let key = window_key(&config.keymap, "<prefix>s");
    let sessions = (1..=count).map(|n| SavedSession {
        directory: format!("/work/project-{n}").into(),
        meta: naive_client::SessionMeta {
            title: Some(format!("task {n}")),
            conversation: Some(conversation(n)),
            ..Default::default()
        },
        pending: false,
        draft: String::new(),
        previous_conversations: vec![],
        provider_options: Default::default(),
        anchor: None,
        anchor_item_id: None,
        activity: 1,
        summary: Default::default(),
        anchor_window: None,
        updated_at: 0,
        uuid: naive_client::Uuid::now_v7(),
        parent_uuid: None,
        context: None,
        deleted: false,
    });
    let (mut app, first) = App::restore(SavedState {
        sessions: sessions.collect(),
        active: count.checked_sub(1),
        previous: None,
    });
    app.keymap = config.keymap;
    let mut runtime = config.runtime;
    let load = run(&mut runtime, &mut app, first);
    if count > 0 {
        assert_eq!(loading(load), count);
        history(&mut runtime, &mut app, count, "hello", "hi");
    }
    (runtime, app, key)
}

pub(super) fn conversation(n: usize) -> ConversationRef {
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

pub(super) fn message(id: &str, text: &str) -> ItemSnapshot {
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
        older: None,
        session: app.sessions()[n - 1].id,
        conversation: conversation(n),
        result: Ok(vec![HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: Some(154_000),
            prompt: prompt.into(),
            items: vec![tool, message("reply", reply)],
            outcome: Outcome::Completed,
        }]),
    };
    runtime.update(app, Msg::Agent(event)).single()
}

fn preview(runtime: &mut Runtime, app: &mut App) -> String {
    let view = runtime.float(app, 120, 30).expect("an open dialog");
    let text = view.views.iter().find_map(|(_, node)| match node {
        FloatNode::Text {
            lines,
            layout:
                naive_ui::TextLayout {
                    wrap: true,
                    from_end: true,
                    ..
                },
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
    rows.iter()
        .step_by(2)
        .map(|row| row.chars().skip(3).collect())
        .collect()
}

#[test]
fn moving_reads_one_saved_conversation_at_a_time_without_focusing_it() {
    let (mut runtime, mut app, key) = restored(5);
    assert_eq!(run(&mut runtime, &mut app, key), Effect::None);
    press(&mut runtime, &mut app, "<C-n>");
    let target = app.prefetch_target().unwrap();
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Prefetch(target))),
        4
    );
    assert!(preview(&mut runtime, &mut app).contains("Loading"));
    for _ in 0..2 {
        assert_eq!(press(&mut runtime, &mut app, "<C-n>"), Effect::None);
    }
    let next = history(&mut runtime, &mut app, 4, "fix it", "fixed");
    assert_eq!(next, Effect::None);
    let target = app.prefetch_target().unwrap();
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Prefetch(target))),
        2
    );
    assert_eq!(
        history(&mut runtime, &mut app, 2, "explain", "because\nof this"),
        Effect::None
    );
    let text = preview(&mut runtime, &mut app);
    assert_eq!(text, "❯ explain\n\n▸ cargo test\n\nbecause\nof this");
    assert_eq!(app.current().unwrap().id.index(), 4);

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
    assert_eq!(run(&mut runtime, &mut app, key), Effect::None);
    press(&mut runtime, &mut app, "<C-n>");
    let target = app.prefetch_target().unwrap();
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Prefetch(target))),
        1
    );
    let failed = AgentEvent::History {
        older: None,
        session: app.sessions()[0].id,
        conversation: conversation(1),
        result: Err("thread missing".into()),
    };
    assert_eq!(
        runtime.update(&mut app, Msg::Agent(failed)).single(),
        Effect::None
    );
    assert_eq!(preview(&mut runtime, &mut app), "thread missing");
    press(&mut runtime, &mut app, "<C-c>");
    assert!(app.float().is_none());
}

#[test]
fn sidebar_orders_by_activity_without_moving_sessions_on_focus() {
    let order = |runtime: &mut Runtime, app: &mut App| {
        let panes = runtime.compose(app, 100, 20);
        let (_, sidebar) = document_pane(panes, app, "sessions").unwrap();
        sidebar
            .rows
            .chunks(2)
            .map(|pair| {
                assert_eq!(pair[0].geometry.item, pair[1].geometry.item);
                pair[0].geometry.item.parse::<i64>().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let (mut runtime, mut app, _) = restored(3);
    let first = app.sessions()[0].id;
    let second = app.sessions()[1].id;
    run(&mut runtime, &mut app, Command::Focus(first));
    assert_eq!(order(&mut runtime, &mut app), [3, 2, 1]);

    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session: first,
            text: "new".into(),
        },
    );
    run(&mut runtime, &mut app, Command::Focus(second));
    assert_eq!(order(&mut runtime, &mut app), [3, 2, 1]);
    let (mut reopened, _) = App::restore(app.saved_state());
    assert_eq!(
        order(&mut parse(ONE_PROJECT).unwrap().runtime, &mut reopened),
        [3, 2, 1]
    );
}

#[test]
fn sessions_are_ordered_by_activity_and_found_by_project() {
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
    assert_eq!(order, ["task 4", "task 3", "task 2", "task 1"]);
    filter(&mut runtime, &mut app, "project-3");
    assert_eq!(titles(&mut runtime, &mut app), ["task 3"]);
    press(&mut runtime, &mut app, "<C-c>");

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
        ["task 4", "task 3", "task 2", "task 1"]
    );
    press(&mut runtime, &mut app, "<C-c>");

    let session = app.sessions()[3].id;
    focus(&mut runtime, &mut app, 4);
    let text = "deploy".into();
    run(&mut runtime, &mut app, Command::SetDraft { session, text });
    run(&mut runtime, &mut app, Command::Submit);
    focus(&mut runtime, &mut app, 2);
    let turn = RunId { session, index: 1 };
    let mut change = |app: &mut App, change| {
        let event = AgentEvent::turn(turn, change);
        runtime.update(app, Msg::Agent(event)).redraw
    };
    change(&mut app, Change::Started(conversation(4)));
    let delta = |text: &str| Change::Delta {
        item: "live".into(),
        text: text.into(),
    };
    change(&mut app, delta("one "));
    let request = Request {
        data: Default::default(),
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

    let event = AgentEvent::turn(turn, delta("two"));
    assert!(runtime.update(&mut app, Msg::Agent(event)).redraw);
    let text = preview(&mut runtime, &mut app);
    assert!(
        text.ends_with("❯ deploy\n\none two\n\n! Run deploy.sh\nIn production"),
        "{text}"
    );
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
        notification(&runtime).unwrap()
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
        app.update(Msg::Agent(AgentEvent::turn(run, change)));
        assert!(app.sessions()[0].revision > last);
        last = app.sessions()[0].revision;
    }
}

#[test]
fn latest_turn_summarizes_the_last_item_of_each_kind_without_bodies() {
    let (mut rt, mut app, _) = restored(1);
    let Effect::Agent(Action::Submit(task)) = composer(&mut rt, &mut app, "Inspect") else {
        panic!("expected submission")
    };
    let summary = |app: &App| {
        let session = app.current().unwrap();
        crate::workspace::session_item(&rt.lua, app, session, &app.label(session))
            .unwrap()
            .get::<mlua::Table>("latest_turn")
            .unwrap()
    };
    let change = |app: &mut App, change| {
        app.update(Msg::Agent(AgentEvent::turn(task.run, change)));
    };
    change(&mut app, Change::Progress("indexing".into()));
    let sending = summary(&app);
    assert_eq!(sending.get::<String>("progress").unwrap(), "indexing");
    change(&mut app, Change::Started(conversation(1)));
    change(&mut app, Change::Item(message("first", "first answer")));
    change(&mut app, Change::Item(message("second", "sí")));
    change(&mut app, Change::Activity(Some("thinking".into())));
    let running = summary(&app);
    assert_eq!(running.get::<usize>("index").unwrap(), task.run.index);
    assert_eq!(running.get::<String>("status").unwrap(), "running");
    assert_eq!(running.get::<String>("activity").unwrap(), "thinking");
    assert!(running.get::<bool>("interruptible").unwrap());
    let items: mlua::Table = running.get("items").unwrap();
    let reply: mlua::Table = items.get("message").unwrap();
    assert_eq!(reply.get::<String>("id").unwrap(), "second");
    assert_eq!(reply.get::<usize>("bytes").unwrap(), 3);
    assert!(!reply.contains_key("text").unwrap());
    change(
        &mut app,
        Change::Finished(Outcome::Failed("offline".into())),
    );
    let finished = summary(&app);
    assert_eq!(finished.get::<String>("status").unwrap(), "failed");
    assert_eq!(finished.get::<String>("error").unwrap(), "offline");
    assert!(!finished.get::<bool>("interruptible").unwrap());
}

#[test]
fn turns_leave_out_tool_output_unless_requested() {
    let config = parse(
        r#"
        naive.keymap.set("n", "P", function()
          local session = naive.sessions.list({ active = true })[1]
          local id, latest = session.id, session.latest_turn
          assert(latest.duration_ms == 154000 and latest.status == "completed")
          assert(latest.items.command.id == "tool" and latest.items.command.bytes == #"a long output")
          assert(latest.items.message.id == "reply" and latest.items.message.bytes == 2)
          assert(not latest.items.command.text and not latest.items.message.text)
          local short = naive.sessions.turns(id, { last = 1 })[1]
          local full = naive.sessions.turns(id, { output = true })[1]
          assert(short.duration_ms == 154000 and full.duration_ms == 154000)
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
    assert_eq!(
        notification(&runtime).as_deref(),
        Some("2|nil|a long output|hi")
    );
}

/// The list of settled sessions at the bottom of the sidebar, when there is one.
fn settled_list(runtime: &mut Runtime, app: &mut App) -> Option<naive_client::PanelId> {
    let panes = runtime.compose(app, 100, 24);
    document_pane(panes, app, "settled").map(|(id, _)| id)
}

/// The session rows from the top, without the headings of projects and
/// sections. The heading of the settled list has the ID 0.
fn sidebar(runtime: &mut Runtime, app: &mut App) -> Vec<(i64, String)> {
    let panes = runtime.compose(app, 100, 24);
    let text = |line: &naive_ui::Line| {
        line.spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
    };
    let mut rows = vec![];
    for key in ["sessions", "settled"] {
        let view = document_pane(panes, app, key);
        assert!(view.is_some() || key == "settled");
        let mut lines = view.iter().flat_map(|(_, view)| &view.rows);
        while let Some(row) = lines.next() {
            let id = match &*row.geometry.item {
                "section" => 0,
                item => match item.parse() {
                    Ok(id) => id,
                    Err(_) => continue,
                },
            };
            let mut label = text(&row.line);
            if id != 0 {
                let subtitle = lines.next().expect("session subtitle");
                assert_eq!(row.geometry.item, subtitle.geometry.item);
                label.push('\n');
                label.push_str(&text(&subtitle.line));
            }
            rows.push((id, label));
        }
    }
    rows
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
    let next = window_key(&map, "]s");
    let actions = [window_key(&map, "gs"), window_key(&map, "gD"), next];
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
    assert_eq!(loading(update.single()), 1);
    assert_eq!(notification(&runtime).as_deref(), Some("Settled · task 2"));
    assert_eq!(active(&app), 1);
    let rows = sidebar(&mut runtime, &mut app);
    assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [4, 3, 1, 0]);
    assert!(rows[3].1.contains("Settled  1"));

    history(&mut runtime, &mut app, 1, "hello", "hi");
    run(&mut runtime, &mut app, next.clone());
    assert_eq!(active(&app), 4);
    run(&mut runtime, &mut app, next);
    assert_eq!(active(&app), 3);
    history(&mut runtime, &mut app, 3, "hello", "hi");
    let list = settled_list(&mut runtime, &mut app).unwrap();
    let heading = |runtime: &mut Runtime, app: &mut App| {
        let panes = runtime.compose(app, 100, 24);
        let (_, view) = document_pane(panes, app, "settled").unwrap();
        Command::ClickItem(list, row_of(view, "section").unwrap().key.clone(), 2)
    };
    let fold = heading(&mut runtime, &mut app);
    run(&mut runtime, &mut app, fold);
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0, 2]);
    let fold = heading(&mut runtime, &mut app);
    run(&mut runtime, &mut app, fold);
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0]);

    let second = app.sessions()[1].id;
    run(&mut runtime, &mut app, Command::Focus(second));
    let (mut reopened, _) = App::restore(app.saved_state());
    let mut fresh = parse(ONE_PROJECT).unwrap().runtime;
    assert_eq!(ids(&mut fresh, &mut reopened), [4, 3, 1, 0, 2]);

    run(&mut runtime, &mut app, settle.clone());
    assert_eq!(notification(&runtime).as_deref(), Some("Reopened · task 2"));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 2, 1]);
    run(&mut runtime, &mut app, settle);
    run(&mut runtime, &mut app, Command::Focus(second));
    history(&mut runtime, &mut app, 2, "hello", "hi");
    runtime.compose(&mut app, 100, 24);
    run(&mut runtime, &mut app, Command::Insert);
    let submit = Command::Input(app.panel(), naive_client::InputAction::Submit);
    for (text, order) in [
        (" ", vec![4, 3, 1, 0, 2]),
        ("one more thing", vec![4, 3, 1, 2]),
    ] {
        let draft = Command::SetDraft {
            session: second,
            text: text.into(),
        };
        run(&mut runtime, &mut app, draft);
        assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1, 0, 2]);
        let update = runtime.update(&mut app, Msg::Command(submit.clone()));
        let sent = matches!(
            update.effects.as_slice(),
            [Effect::Agent(Action::Submit(_))]
        );
        assert_eq!((sent, update.persist), (text != " ", text != " "));
        assert_eq!(ids(&mut runtime, &mut app), order);
    }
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
    assert_eq!(loading(update.single()), 1);
    assert_eq!(notification(&runtime).as_deref(), Some("Deleted · task 2"));
    assert_eq!(ids(&mut runtime, &mut app), [4, 3, 1]);
    assert!(app.saved_state().sessions[1].deleted);
    assert_eq!(app.sessions()[1].meta.title, None);
    history(&mut runtime, &mut app, 1, "hello", "hi");
    run(&mut runtime, &mut app, Command::Alternate);
    assert_eq!(active(&app), 4);

    let session = app.current().unwrap().id;
    let text = "work".into();
    run(&mut runtime, &mut app, Command::SetDraft { session, text });
    let Effect::Agent(Action::Submit(submission)) = run(&mut runtime, &mut app, Command::Submit)
    else {
        panic!("expected a prompt")
    };
    for action in [&settle, &delete] {
        run(&mut runtime, &mut app, action.clone());
        assert!(notification(&runtime).unwrap().contains("in progress"));
        assert!(app.float().is_none());
    }
    assert!(!app.delete(submission.run.session));
    let change = Change::Finished(Outcome::Interrupted);
    let run_id = submission.run;
    runtime.update(&mut app, Msg::Agent(AgentEvent::turn(run_id, change)));

    for left in (0..3).rev() {
        run(&mut runtime, &mut app, delete.clone());
        press(&mut runtime, &mut app, "<CR>");
        assert_eq!(app.live_sessions().count(), left);
        assert_eq!(app.current().is_some(), left > 0);
        runtime.compose(&mut app, 100, 24);
    }
    run(&mut runtime, &mut app, delete);
    assert_eq!(
        notification(&runtime).as_deref(),
        Some("Open a session first")
    );
}

#[test]
fn sidebar_prefetch_follows_the_cursor_without_acknowledging_results() {
    use naive_client::{LastResult, Summary};
    let (mut runtime, app, _) = restored(3);
    let mut state = app.saved_state();
    for (s, result) in state
        .sessions
        .iter_mut()
        .zip([LastResult::Completed, LastResult::Failed])
    {
        s.summary = Summary {
            completed_at: 12,
            read_at: 5,
            result: Some(result),
        };
    }
    let keymap = app.keymap;
    let (mut app, first) = App::restore(state);
    app.keymap = keymap;
    run(&mut runtime, &mut app, first);
    let row = |runtime: &mut Runtime, app: &mut App, id: i64| {
        let rows = sidebar(runtime, app);
        rows.into_iter().find(|row| row.0 == id).unwrap().1
    };
    assert_eq!(ids(&mut runtime, &mut app), [2, 3, 1]);
    assert!(row(&mut runtime, &mut app, 2).contains('!'));
    assert!(row(&mut runtime, &mut app, 1).contains('✓'));
    let panes = runtime.compose(&mut app, 100, 24);
    let (list, _) = document_pane(panes, &app, "sessions").unwrap();
    run(&mut runtime, &mut app, Command::FocusPanel(list));
    move_to(&mut runtime, &mut app, "sessions", "1");
    settle(&mut runtime, &mut app);
    let skipped = app.prefetch_target().unwrap();
    move_to(&mut runtime, &mut app, "sessions", "2");
    settle(&mut runtime, &mut app);
    assert_eq!(
        run(&mut runtime, &mut app, Command::Prefetch(skipped)),
        Effect::None
    );
    let target = app.prefetch_target().unwrap();
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Prefetch(target))),
        2
    );
    history(&mut runtime, &mut app, 2, "question", "reply");
    assert!(row(&mut runtime, &mut app, 2).contains('!'));
    run(&mut runtime, &mut app, Command::Focus(target));
    assert!(!row(&mut runtime, &mut app, 2).contains('!'));
}

#[test]
fn previews_evict_old_history_but_keep_the_active_session() {
    use naive_client::History;
    let (mut runtime, mut app, _) = restored(12);
    for n in 1..12 {
        let id = app.sessions()[n - 1].id;
        assert_eq!(loading(app.load_history(id)), n);
        history(&mut runtime, &mut app, n, "hello", "hi");
    }
    assert_eq!(
        app.sessions()
            .iter()
            .filter(|s| s.pagination.history == History::Ready)
            .count(),
        8
    );
    assert!(app.current().unwrap().latest().is_some());
    assert!(app.sessions()[0].turns.is_empty());
    let first = app.sessions()[0].id;
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Focus(first))),
        1
    );
}

#[test]
fn prepending_keeps_the_reading_position_and_the_live_run() {
    use naive_client::Anchor;
    let (mut runtime, mut app, _) = restored(2);
    let id = app.sessions()[0].id;
    run(&mut runtime, &mut app, Command::Focus(id));
    let page = |prompt: &str| {
        Msg::Agent(AgentEvent::History {
            session: id,
            conversation: conversation(1),
            older: Some(prompt.into()),
            result: Ok(vec![HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt: prompt.into(),
                items: vec![],
                outcome: Outcome::Completed,
            }]),
        })
    };
    runtime.update(&mut app, page("recent"));
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session: id,
            text: "next".into(),
        },
    );
    let Effect::Agent(Action::Submit(task)) = run(&mut runtime, &mut app, Command::Submit) else {
        panic!()
    };
    let event = |change| Msg::Agent(AgentEvent::turn(task.run, change));
    runtime.update(&mut app, event(Change::Started(conversation(1))));
    let anchor = Anchor {
        turn: 0,
        item: 0,
        offset: 2,
    };
    let read = Command::Read {
        window: app.panels.transcript(),
        session: id,
        anchor: Some(anchor),
    };
    assert!(
        matches!(run(&mut runtime, &mut app, read.clone()), Effect::Agent(Action::LoadHistory { cursor: Some(c), .. }) if c == "recent")
    );
    assert_eq!(run(&mut runtime, &mut app, read.clone()), Effect::None);
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::History {
            session: id,
            conversation: conversation(1),
            older: None,
            result: Err("retry".into()),
        }),
    );
    assert_eq!(app.anchor(id), Some(anchor));
    assert_eq!(loading(run(&mut runtime, &mut app, read)), 1);
    runtime.update(&mut app, page("earlier"));
    assert_eq!(app.anchor(id), Some(Anchor { turn: 1, ..anchor }));
    runtime.update(
        &mut app,
        event(Change::Finished(Outcome::Failed("oops".into()))),
    );
    let s = app.current().unwrap();
    assert_eq!(s.turns[1].prompt, "recent");
    assert_eq!(s.summary.result, Some(naive_client::LastResult::Failed));
    assert!(!s.summary.unread());
}

pub(super) fn composer(rt: &mut Runtime, app: &mut App, text: &str) -> Effect {
    let session = app.current().unwrap().id;
    rt.compose(app, 100, 24);
    run(rt, app, Command::Insert);
    run(
        rt,
        app,
        Command::SetDraft {
            session,
            text: text.into(),
        },
    );
    rt.compose(app, 100, 24);
    run(rt, app, Command::Submit)
}

fn command_line(rt: &mut Runtime, app: &mut App, name: &str) -> Effect {
    let panel = window_key(&parse("").unwrap().keymap, ":");
    run(rt, app, panel);
    filter(rt, app, name);
    press(rt, app, "<CR>")
}

#[test]
fn interrupt_command_observes_the_current_run_and_provider_capabilities() {
    let (mut rt, mut app, _) = restored(1);
    let Effect::Agent(Action::Submit(task)) = composer(&mut rt, &mut app, "keep working") else {
        panic!()
    };
    let provider = app.backend(task.run.session).to_owned();
    for interrupt in [false, true] {
        rt.update(
            &mut app,
            Msg::BackendCapabilities(
                provider.clone(),
                naive_client::Capabilities {
                    interrupt,
                    history: true,
                    steer: false,
                    respond: false,
                },
            ),
        );
        let effect = command_line(&mut rt, &mut app, "interrupt");
        if interrupt {
            assert_eq!(effect, Effect::Agent(Action::Interrupt(task.run)));
        } else {
            assert_eq!(effect, Effect::None);
        }
    }
}

#[test]
fn side_question_uses_a_fresh_conversation_without_steering_the_parent() {
    let (mut rt, mut app, _) = restored(1);
    let parent = app.current().unwrap().id;
    let Effect::Agent(Action::Submit(task)) = composer(&mut rt, &mut app, "keep working") else {
        panic!()
    };
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(task.run, Change::Started(conversation(1)))),
    );
    let effect = composer(&mut rt, &mut app, "/side why?\nexplain");
    let Effect::Agent(Action::Submit(child)) = effect else {
        panic!("{effect:?} {:?}", app.notice())
    };
    assert_eq!(child.conversation, None);
    assert_ne!(child.run.session, parent);
    assert_eq!(child.directory, task.directory);
    assert!(child.text.starts_with("why?\nexplain"));
    assert!(child.text.contains("User: hello"));
    assert!(child.text.contains("Assistant: hi"));
    assert!(child.text.contains("User: keep working"));
    assert!(!child.text.contains("a long output"));
    assert!(app.sessions()[0].draft.is_empty());
    assert_eq!(app.sessions()[0].active_turn().unwrap().id, task.run);
    assert_eq!(app.current().unwrap().parent, Some(parent));
    assert_eq!(ids(&mut rt, &mut app), [1, 2]);
    assert!(sidebar(&mut rt, &mut app)[1].1.contains('↳'));
    command_line(&mut rt, &mut app, "parent");
    assert_eq!(active(&app), 1);
    command_line(&mut rt, &mut app, "children");
    assert_eq!(titles(&mut rt, &mut app).len(), 1);
    press(&mut rt, &mut app, "<CR>");
    assert_eq!(active(&app), 2);
    command_line(&mut rt, &mut app, "promote");
    assert_eq!(app.current().unwrap().parent, None);
    assert_eq!(app.current().unwrap().active_turn().unwrap().id, child.run);
}

#[test]
fn bare_side_opens_an_empty_prompt_and_preserves_unrelated_drafts() {
    let (mut rt, mut app, _) = restored(1);
    let parent = app.current().unwrap().id;
    composer(&mut rt, &mut app, "/side");
    assert_eq!(active(&app), 2);
    assert!(app.current().unwrap().turns.is_empty());
    assert!(app.current().unwrap().draft.is_empty());
    assert_eq!(app.mode(), naive_client::Mode::Insert);
    run(&mut rt, &mut app, Command::Focus(parent));
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session: parent,
            text: "unfinished".into(),
        },
    );
    command_line(&mut rt, &mut app, "side");
    assert_eq!(active(&app), 3);
    assert_eq!(app.sessions()[0].draft, "unfinished");
    let Effect::Agent(Action::Submit(task)) = composer(&mut rt, &mut app, "/sideways") else {
        panic!()
    };
    assert_eq!(task.text, "/sideways");
    assert_eq!(app.sessions().len(), 3);
}

#[test]
fn switching_agents_preserves_the_session_and_quotes_chat_once() {
    let (mut rt, mut app, _) = restored(1);
    let session = app.current().unwrap().id;
    let original = app.current().unwrap().uuid;
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session,
            text: "continue".into(),
        },
    );
    command_line(&mut rt, &mut app, "agent");
    filter(&mut rt, &mut app, "claude");
    press(&mut rt, &mut app, "<CR>");
    assert_eq!(app.backend(session), "claude");
    assert_eq!(app.current().unwrap().draft, "continue");
    let Effect::Agent(Action::Submit(first)) = composer(&mut rt, &mut app, "continue") else {
        panic!()
    };
    assert!(first.conversation.is_none());
    assert!(first.text.contains("> User: hello\n> Assistant: hi"));
    assert!(!first.text.contains("long output"));
    assert!(first.text.ends_with("\n\ncontinue"));
    assert_eq!(app.saved_state().sessions[0].draft, "continue");
    let failed = Change::Finished(Outcome::Failed("offline".into()));
    rt.update(&mut app, Msg::Agent(AgentEvent::turn(first.run, failed)));
    assert_eq!(
        app.current().unwrap().meta.conversation,
        Some(conversation(1))
    );
    let Effect::Agent(Action::Submit(retry)) = composer(&mut rt, &mut app, "continue") else {
        panic!()
    };
    assert_eq!(retry.text, first.text);
    let next = ConversationRef {
        provider: "claude".into(),
        native_id: "new".into(),
    };
    for change in [
        Change::Started(next.clone()),
        Change::Finished(Outcome::Completed),
    ] {
        rt.update(&mut app, Msg::Agent(AgentEvent::turn(retry.run, change)));
    }
    let s = app.current().unwrap();
    assert_eq!(s.uuid, original);
    assert_eq!(s.meta.title.as_deref(), Some("task 1"));
    assert_eq!(s.previous_conversations[0].conversation, conversation(1));
    let Effect::Agent(Action::Submit(follow)) = composer(&mut rt, &mut app, "more") else {
        panic!()
    };
    assert_eq!(follow.conversation, Some(next));
    assert_eq!(follow.text, "more");

    let source = r#"require("naive.import").sources = { { name = "Test", list = function(done)
        previous = naive.sessions.list()[1].previous_conversations[1].native_id
        done({})
    end } }"#;
    rt.lua.load(source).exec().unwrap();
    command_line(&mut rt, &mut app, "import");
    let previous: String = rt.lua.globals().get("previous").unwrap();
    assert_eq!(previous, "1");
}

#[test]
fn attaching_by_directory_reports_each_result_and_chains_from_its_callback() {
    let config = parse(
        r#"
        results = {}
        local function attach(id, background, done)
          naive.sessions.create({
            cwd = "/work/tree", project = "/work/repo", backend = "claude", native_id = id,
            title = "Imported " .. id, background = background,
          }, function(session, reason)
            results[#results + 1] = session and session.title .. " " .. session.root or reason
            if done then done() end
          end)
        end
        naive.keymap.set("n", "<leader>1", function()
          attach("a", true, function() attach("a", true, function() attach("b") end) end)
        end)
        "#,
    )
    .unwrap();
    let key = leader_callback(&config.keymap, '1');
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/work".into());
    let Effect::Open(token, path) = run(&mut rt, &mut app, key) else {
        panic!()
    };
    let update = rt.update(&mut app, Msg::Resolved(token, Ok(path)));
    assert!(update.persist);
    assert_eq!(
        app.current().unwrap().directory,
        std::path::PathBuf::from("/work")
    );
    let Effect::Open(token, path) = update.single() else {
        panic!()
    };
    let update = rt.update(&mut app, Msg::Resolved(token, Ok(path)));
    assert_eq!(loading(update.single()), 3);
    let current = app.current().unwrap();
    assert_eq!(current.meta.title.as_deref(), Some("Imported b"));
    assert_eq!(app.backend(current.id), "claude");
    let results: Vec<String> = rt.lua.globals().get("results").unwrap();
    assert_eq!(
        results,
        [
            "Imported a /work/repo",
            "Conversation already belongs to a session",
            "Imported b /work/repo",
        ]
    );
}

#[test]
fn side_context_keeps_the_latest_unicode_characters_and_inherits_the_checkout() {
    let (_, original, _) = restored(1);
    let mut state = original.saved_state();
    let source = &mut state.sessions[0];
    source.project = Some("/work/root".into());
    source.options.insert("model".into(), "small".into());
    let (mut app, first) = App::restore(state);
    let mut rt = parse("").unwrap().runtime;
    run(&mut rt, &mut app, first);
    let reply = "🍊".repeat(8100);
    history(&mut rt, &mut app, 1, "old prompt", &reply);
    let Effect::Agent(Action::Submit(submission)) = composer(&mut rt, &mut app, "/side why?")
    else {
        panic!("{:?}", app.notice())
    };
    assert_eq!(
        submission.text.split_once("> ").unwrap().1,
        "🍊".repeat(8000)
    );
    assert_eq!(submission.options["model"], "small");
    assert_eq!(
        app.current().unwrap().project(),
        std::path::Path::new("/work/root")
    );
}

const PR: &str = "https://github.com/owner/project/pull/42";

fn worktree() -> (Runtime, App) {
    let (_, app, _) = restored(1);
    let mut state = app.saved_state();
    state.sessions[0].project = Some("/work/project".into());
    let (mut app, first) = App::restore(state);
    let mut runtime = parse(
        r#"
        naive.g.statusline_git = false
        naive.g.sounds = false
        naive.scope("notifications", { clear = true }):close()
    "#,
    )
    .unwrap()
    .runtime;
    run(&mut runtime, &mut app, first);
    history(&mut runtime, &mut app, 1, "hello", "hi");
    (runtime, app)
}

fn tick(runtime: &mut Runtime, app: &mut App) {
    runtime.expire_next_timer();
    runtime.update(app, Msg::Timer);
    while runtime
        .next_timer()
        .is_some_and(|due| due <= std::time::Instant::now())
    {
        runtime.update(app, Msg::Timer);
    }
}

fn lookup(runtime: &mut Runtime, app: &mut App, output: &str, branch: &str) -> bool {
    tick(runtime, app);
    finish_lookup(runtime, app, output, branch)
}

fn finish_lookup(runtime: &mut Runtime, app: &mut App, output: &str, branch: &str) -> bool {
    finish_lookup_with(runtime, app, output, &[], branch)
}

fn git_reply(runtime: &mut Runtime, app: &mut App, stdout: &str) -> crate::Update {
    let mut requests = runtime.process_requests();
    if requests.is_empty() {
        tick(runtime, app);
        requests = runtime.process_requests();
    }
    let [ProcessRequest::Start(id, spec)] = &requests[..] else {
        panic!("{requests:?} {:?}", app.notice());
    };
    assert_eq!(spec.argv[0], "git");
    assert_eq!(spec.cwd.as_deref(), Some(Path::new("/work/project-1")));
    let exit = ProcessEvent::Exited(ProcessResult {
        code: Some(0),
        stdout: stdout.into(),
        ..Default::default()
    });
    runtime.update(app, Msg::Process(*id, exit))
}

fn github_reply(
    runtime: &mut Runtime,
    app: &mut App,
    variables: serde_json::Value,
    repo: serde_json::Value,
) {
    use naive_client::{HttpHead, HttpResult, NetEvent, NetRequest};
    let requests = runtime.process_requests();
    if let [ProcessRequest::Start(id, spec)] = &requests[..] {
        assert_eq!(
            spec.argv,
            ["gh", "auth", "token", "--hostname", "github.com"]
        );
        let exit = ProcessEvent::Exited(ProcessResult {
            code: Some(0),
            stdout: "test-token\n".into(),
            ..Default::default()
        });
        assert!(!runtime.update(app, Msg::Process(*id, exit)).redraw);
    }
    let requests = runtime.net_requests();
    let [NetRequest::Http(id, spec)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert_eq!(spec.url, "https://api.github.com/graphql");
    let body: serde_json::Value = serde_json::from_slice(spec.body.as_ref().unwrap()).unwrap();
    assert_eq!(body["variables"], variables);
    let event = NetEvent::Done(HttpResult {
        head: Some(HttpHead {
            status: 200,
            ..Default::default()
        }),
        body: serde_json::json!({"data":{"repository":repo}})
            .to_string()
            .into(),
        error: None,
    });
    assert!(!runtime.update(app, Msg::Net(*id, event)).redraw);
}

fn branch_lookup(runtime: &mut Runtime, app: &mut App, output: &str) {
    assert!(!git_reply(runtime, app, "git@github.com:Owner/Project.git\n").redraw);
    assert!(!git_reply(runtime, app, "feature\n").redraw);
    let nodes: Vec<_> = output
        .lines()
        .map(|line| {
            let mut fields = line.split('\t');
            serde_json::json!({
                "headRefName":fields.next(), "url":fields.next(), "state":fields.next(),
                "mergeable":fields.next().unwrap_or("UNKNOWN"), "isCrossRepository":false,
            })
        })
        .collect();
    github_reply(
        runtime,
        app,
        serde_json::json!({"owner":"owner","name":"project","branch":"feature"}),
        serde_json::json!({"items":{"nodes":nodes}}),
    );
}

/// Also answer for each linked PR that the branch does not list.
fn finish_lookup_with(
    runtime: &mut Runtime,
    app: &mut App,
    output: &str,
    others: &[(&str, Option<&str>)],
    branch: &str,
) -> bool {
    branch_lookup(runtime, app, output);
    for &(url, state) in others {
        let path = url.strip_prefix("https://github.com/").unwrap();
        let (repo, number) = path.split_once("/pull/").unwrap();
        let (owner, name) = repo.split_once('/').unwrap();
        let pull = state.map(|text| {
            let mut fields = text.trim().split('\t');
            serde_json::json!({"state":fields.next(),"mergeable":fields.next().unwrap_or("UNKNOWN")})
        });
        github_reply(
            runtime,
            app,
            serde_json::json!({"owner":owner,"name":name,"number":number.parse::<u64>().unwrap()}),
            serde_json::json!({"pullRequest":pull}),
        );
    }
    let persisted = git_reply(runtime, app, branch).persist;
    tick(runtime, app);
    persisted
}

#[test]
fn idle_open_pr_settles_before_the_next_worktree_scan() {
    use std::time::{Duration, Instant, SystemTime};

    let (mut runtime, app, _) = restored(2);
    let mut state = app.saved_state();
    state.sessions[0].project = Some("/work/project".into());
    state.sessions[0].updated_at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_micros() as i64;
    let (mut app, _) = App::restore(state);
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert!(runtime.next_timer().unwrap() <= Instant::now() + Duration::from_secs(15));

    app.set_link(
        app.sessions()[1].id,
        PR.replace("/42", "/43"),
        Some("open".into()),
    );
    let merged = open.replace("OPEN", "MERGED");
    assert!(lookup(&mut runtime, &mut app, &merged, "feature"));
    assert_eq!(app.sessions()[0].meta.stage.as_deref(), Some("settled"));
    assert!(runtime.process_requests().is_empty());
    tick(&mut runtime, &mut app);
    assert!(runtime.next_timer().unwrap() > Instant::now() + Duration::from_secs(90));
}

#[test]
fn worktree_pr_links_follow_merges_across_restarts_without_resettling() {
    let (mut runtime, mut app) = worktree();
    let open = format!("feature\t{PR}\tOPEN\n");
    let merged = open.replace("OPEN", "MERGED");
    assert!(!lookup(&mut runtime, &mut app, &merged, "feature"));
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert_eq!(app.sessions()[0].meta.links[PR], "open");
    assert!(sidebar(&mut runtime, &mut app)[0].1.contains("#42"));
    let (mut app, first) = App::restore(app.saved_state());
    let mut runtime = parse("").unwrap().runtime;
    run(&mut runtime, &mut app, first);
    assert!(lookup(&mut runtime, &mut app, &merged, "feature"));
    assert_eq!(app.sessions()[0].meta.stage.as_deref(), Some("settled"));
    assert_eq!(app.sessions()[0].meta.links[PR], "merged");
    app.set_stage(app.sessions()[0].id, None);
    assert!(!lookup(&mut runtime, &mut app, &merged, "feature"));
    assert!(app.sessions()[0].meta.stage.is_none());
}

#[test]
fn a_prompt_that_waits_for_the_merge_keeps_its_session_open() {
    let (mut runtime, mut app) = worktree();
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    let id = app.sessions()[0].id;
    let wait = format!(
        r#"{{"action":"prompt","args":{{"prompt":"Deploy"}},"wait":{{"on":"pull_request","key":"{PR}"}}}}"#
    );
    app.set_link(id, "naive:schedule:1".into(), Some(wait));
    let merged = open.replace("OPEN", "MERGED");
    assert!(lookup(&mut runtime, &mut app, &merged, "feature"));
    let session = &app.sessions()[0];
    assert_eq!(session.meta.links[PR], "merged");
    assert!(session.meta.stage.is_none());
    assert!(session.meta.links["naive:schedule:1"].contains("was merged."));
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn worktree_checks_ignore_unrelated_stale_and_incomplete_results() {
    let (mut runtime, mut app) = worktree();
    let open = format!("feature\t{PR}\tOPEN\n");
    let merged = open.replace("OPEN", "MERGED");
    let other = open.replace("/42", "/43");
    let unrelated = open.replace("feature", "fix") + &open.replace("owner/", "fork/");
    assert!(!lookup(&mut runtime, &mut app, &unrelated, "feature"));
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert!(!lookup(&mut runtime, &mut app, &merged, "different"));
    tick(&mut runtime, &mut app);
    let unchanged = [(PR, Some("OPEN\n"))];
    assert!(!finish_lookup_with(
        &mut runtime,
        &mut app,
        "",
        &unchanged,
        "feature"
    ));
    assert!(lookup(
        &mut runtime,
        &mut app,
        &(merged + &other),
        "feature"
    ));
    assert!(app.sessions()[0].meta.stage.is_none());
    assert!(lookup(
        &mut runtime,
        &mut app,
        &other.replace("OPEN", "CLOSED"),
        "feature"
    ));
    assert!(app.sessions()[0].meta.stage.is_none());
}

#[test]
fn detached_turn_completion_checks_its_worktree_and_protects_drafts() {
    let (mut runtime, mut app) = worktree();
    let session = app.sessions()[0].id;
    app.dispatch(Command::SetDraft {
        session,
        text: "next".into(),
    });
    let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    tick(&mut runtime, &mut app);
    assert!(runtime.process_requests().is_empty());
    for change in [
        Change::Started(conversation(1)),
        Change::Finished(Outcome::Completed),
    ] {
        runtime.update(
            &mut app,
            Msg::Agent(AgentEvent::turn(submission.run, change)),
        );
    }
    assert!(
        runtime
            .next_timer()
            .is_some_and(|due| due <= std::time::Instant::now())
    );
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    app.dispatch(Command::SetDraft {
        session,
        text: "unfinished".into(),
    });
    assert!(lookup(
        &mut runtime,
        &mut app,
        &open.replace("OPEN", "MERGED"),
        "feature"
    ));
    assert_eq!(app.sessions()[0].draft, "unfinished");
    assert!(app.sessions()[0].meta.stage.is_none());
}

#[test]
fn side_chats_do_not_discover_the_parent_worktree_pr() {
    let (_, app, _) = restored(2);
    let mut state = app.saved_state();
    for session in &mut state.sessions {
        session.directory = "/work/project-1".into();
        session.project = Some("/work/project".into());
    }
    state.sessions[1].parent_uuid = Some(state.sessions[0].uuid);
    let (mut app, _) = App::restore(state);
    let mut runtime = parse("").unwrap().runtime;
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert_eq!(app.sessions()[0].meta.links[PR], "open");
    assert!(app.sessions()[1].meta.links.is_empty());
    assert!(runtime.process_requests().is_empty());
}

#[test]
fn shared_checkout_requires_an_explicit_pr_command() {
    let (mut runtime, mut app, _) = restored(1);
    tick(&mut runtime, &mut app);
    assert!(runtime.process_requests().is_empty());
    let colon = window_key(&parse("").unwrap().keymap, ":");
    run(&mut runtime, &mut app, colon);
    filter(&mut runtime, &mut app, "pr");
    press(&mut runtime, &mut app, "<CR>");
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(finish_lookup(&mut runtime, &mut app, &open, "feature"));
    assert_eq!(notification(&runtime).as_deref(), Some("#42 open"));
    let other = open.replace("/42", "/43");
    tick(&mut runtime, &mut app);
    let unchanged = [(PR, Some("OPEN\n"))];
    assert!(!finish_lookup_with(
        &mut runtime,
        &mut app,
        &other,
        &unchanged,
        "feature"
    ));
    assert_eq!(app.sessions()[0].meta.links.len(), 1);
    assert!(lookup(
        &mut runtime,
        &mut app,
        &open.replace("OPEN", "MERGED"),
        "feature"
    ));
    assert_eq!(app.sessions()[0].meta.stage.as_deref(), Some("settled"));
}

#[test]
fn linked_prs_from_other_branches_and_repositories_follow_their_state() {
    const FIX: &str = "https://github.com/owner/project/pull/43";
    const OTHER: &str = "https://github.com/team/library/pull/7";
    let (mut runtime, mut app) = worktree();
    let session = app.sessions()[0].id;
    for url in [PR, FIX, OTHER] {
        app.set_link(session, url.into(), Some("linked".into()));
    }
    let open = format!("feature\t{PR}\tOPEN\n");
    let merged = open.replace("OPEN", "MERGED");
    let mut check = |output: &str, others: &[(&str, Option<&str>)]| {
        tick(&mut runtime, &mut app);
        finish_lookup_with(&mut runtime, &mut app, output, others, "feature");
        let session = &app.sessions()[0];
        let states = [PR, FIX, OTHER].map(|url| session.meta.links[url].clone());
        (states.join(" "), session.meta.stage.is_some())
    };
    let seen = check(&open, &[(FIX, Some("OPEN\n")), (OTHER, Some("OPEN\n"))]);
    assert_eq!(seen, ("open open open".into(), false));
    let seen = check(&merged, &[(FIX, Some("MERGED\n")), (OTHER, None)]);
    assert_eq!(seen, ("merged merged open".into(), false));
    let seen = check(&merged, &[(OTHER, Some("MERGED\n"))]);
    assert_eq!(seen, ("merged merged merged".into(), true));
}

#[test]
fn open_prs_with_conflicts_say_so_until_github_can_merge_them() {
    const OTHER: &str = "https://github.com/team/library/pull/7";
    let (mut runtime, mut app) = worktree();
    let session = app.sessions()[0].id;
    app.set_link(session, OTHER.into(), Some("linked".into()));
    let open = format!("feature\t{PR}\tOPEN\tCONFLICTING\n");
    let mut check = |output: &str, other: &str| {
        tick(&mut runtime, &mut app);
        let others = [(OTHER, Some(other))];
        finish_lookup_with(&mut runtime, &mut app, output, &others, "feature");
        let row = sidebar(&mut runtime, &mut app)[0].1.clone();
        assert_eq!(runtime.update(&mut app, Msg::Timer).single(), Effect::None);
        row
    };
    let row = check(&open, "OPEN\tMERGEABLE\n");
    assert!(row.ends_with("#42! #7 "), "{row}");
    let unknown = open.replace("CONFLICTING", "UNKNOWN");
    let row = check(&unknown, "OPEN\tCONFLICTING\n");
    assert!(row.ends_with("#42! #7! "), "{row}");
    let clean = open.replace("CONFLICTING", "MERGEABLE");
    let row = check(&clean, "MERGED\tUNKNOWN\n");
    assert!(row.ends_with("#42 "), "{row}");
    assert_eq!(app.sessions()[0].meta.links[PR], "open");
}

#[test]
fn clearing_the_merge_listener_preserves_github_tracking() {
    let (_, mut app) = worktree();
    let mut runtime = parse("naive.scope('auto_settle', { clear = true }):close()")
        .unwrap()
        .runtime;
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert!(lookup(
        &mut runtime,
        &mut app,
        &open.replace("OPEN", "MERGED"),
        "feature"
    ));
    assert_eq!(app.sessions()[0].meta.links[PR], "merged");
    assert!(app.sessions()[0].meta.stage.is_none());
    runtime
        .lua
        .load("naive.scope('github', { clear = true }):close()")
        .exec()
        .unwrap();
    tick(&mut runtime, &mut app);
    tick(&mut runtime, &mut app);
    assert!(runtime.process_requests().is_empty());
    assert!(runtime.next_timer().is_none());
}

#[test]
fn github_settings_and_failed_lookups_leave_sessions_active() {
    let (_, mut app) = worktree();
    let mut disabled = parse("naive.g.github = false").unwrap().runtime;
    disabled.expire_next_timer();
    disabled.update(&mut app, Msg::Timer);
    assert!(disabled.process_requests().is_empty());
    assert!(disabled.next_timer().is_none());

    let mut runtime = parse("naive.g.auto_settle = false").unwrap().runtime;
    let open = format!("feature\t{PR}\tOPEN\n");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    tick(&mut runtime, &mut app);
    for _ in 1..=3 {
        tick(&mut runtime, &mut app);
        let requests = runtime.process_requests();
        let [ProcessRequest::Start(id, _)] = &requests[..] else {
            panic!()
        };
        let failure = ProcessEvent::Exited(ProcessResult {
            error: Some("directory unavailable".into()),
            ..Default::default()
        });
        runtime.update(&mut app, Msg::Process(*id, failure));
        tick(&mut runtime, &mut app);
        assert_eq!(app.sessions()[0].meta.links[PR], "open");
    }
    assert!(lookup(
        &mut runtime,
        &mut app,
        &open.replace("OPEN", "MERGED"),
        "feature"
    ));
    assert_eq!(app.sessions()[0].meta.links[PR], "merged");
    assert!(app.sessions()[0].meta.stage.is_none());
}

#[test]
fn agent_links_are_verified_during_the_turn_and_unlinks_survive_discovery() {
    let (mut runtime, mut app) = worktree();
    let session = app.sessions()[0].id;
    app.dispatch(Command::SetDraft {
        session,
        text: "create a PR".into(),
    });
    let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    let turn = |change| Msg::Agent(AgentEvent::turn(submission.run, change));
    runtime.update(&mut app, turn(Change::Started(conversation(1))));
    let args = serde_json::json!({"url":PR});
    let open = format!("feature\t{PR}\tOPEN\n");
    runtime
        .call_tool(&mut app, session, "link_pull_request", args.clone())
        .unwrap();
    assert_eq!(app.sessions()[0].meta.links[PR], "linked");
    assert!(lookup(&mut runtime, &mut app, &open, "feature"));
    assert_eq!(app.sessions()[0].meta.links[PR], "open");
    runtime
        .call_tool(&mut app, session, "unlink_pull_request", args)
        .unwrap();
    let rename = |runtime: &mut Runtime, app: &mut App, args| {
        runtime.call_tool(app, session, "rename_session", args)
    };
    let reply = rename(
        &mut runtime,
        &mut app,
        serde_json::json!({"title":"  Parser rewrite "}),
    );
    assert_eq!(
        reply.unwrap(),
        crate::ToolReply::Value(serde_json::json!({"title":"Parser rewrite"}))
    );
    assert_eq!(
        app.sessions()[0].meta.title.as_deref(),
        Some("Parser rewrite")
    );
    for bad in [
        serde_json::json!({}),
        serde_json::json!({"title":"Two\nlines"}),
        serde_json::json!({"title":"x".repeat(81)}),
        serde_json::json!({"title":"Other","session":2}),
    ] {
        assert!(rename(&mut runtime, &mut app, bad).is_err());
    }
    assert_eq!(
        app.sessions()[0].meta.title.as_deref(),
        Some("Parser rewrite")
    );
    runtime.update(&mut app, turn(Change::Finished(Outcome::Completed)));
    assert!(!lookup(&mut runtime, &mut app, &open, "feature"));
    assert!(!sidebar(&mut runtime, &mut app)[0].1.contains("#42"));
    assert!(!lookup(
        &mut runtime,
        &mut app,
        &open.replace("OPEN", "MERGED"),
        "feature"
    ));
    assert!(app.sessions()[0].meta.stage.is_none());
}

#[test]
fn update_follows_up_only_on_interrupted_threads_without_touching_drafts_or_focus() {
    let (mut runtime, mut app, _) = restored(3);
    let first = app.sessions()[0].id;
    app.dispatch(Command::SetDraft {
        session: first,
        text: "unsent".into(),
    });
    let ids = format!(
        "update:{},{}",
        app.sessions()[0].uuid,
        app.sessions()[1].uuid
    );
    runtime.restarted(ids).unwrap();
    runtime.update(&mut app, Msg::Timer);
    assert_eq!(loading(runtime.update(&mut app, Msg::Timer).single()), 1);
    assert_eq!(loading(runtime.update(&mut app, Msg::Timer).single()), 2);
    assert_eq!(
        history(&mut runtime, &mut app, 2, "finished", "done"),
        Effect::None
    );
    let event = AgentEvent::History {
        older: None,
        session: first,
        conversation: conversation(1),
        result: Ok(vec![HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: "original task".into(),
            items: vec![],
            outcome: Outcome::Interrupted,
        }]),
    };
    let Effect::Agent(Action::Submit(submission)) =
        runtime.update(&mut app, Msg::Agent(event)).single()
    else {
        panic!("expected follow-up: {:?}", app.notice());
    };
    assert_eq!(submission.conversation, Some(conversation(1)));
    assert!(submission.text.contains("continue"));
    assert_eq!(app.current().unwrap().id.index(), 2);
    assert_eq!(app.sessions()[0].draft_for_save(), "unsent");
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            submission.run,
            Change::Finished(Outcome::Failed("offline".into())),
        )),
    );
    assert_eq!(app.sessions()[0].draft, "unsent");
}

#[test]
fn handoff_loads_missing_context_only_after_submit_and_can_be_cancelled() {
    for cancel in [true, false] {
        let (mut rt, mut app, _) = restored(2);
        let session = app.sessions()[0].id;
        run(&mut rt, &mut app, Command::Focus(session));
        rt.update(
            &mut app,
            Msg::Agent(AgentEvent::History {
                session,
                conversation: conversation(1),
                older: Some("page".into()),
                result: Ok(vec![HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    duration_ms: None,
                    prompt: "recent".into(),
                    items: vec![],
                    outcome: Outcome::Completed,
                }]),
            }),
        );
        let switch = Command::SetBackend {
            options: Default::default(),
            remember: true,
            session,
            backend: "claude".into(),
        };
        assert_eq!(
            run(&mut rt, &mut app, switch),
            Effect::Connect("claude".into(), None)
        );
        assert!(!app.current().unwrap().pagination.loading_older);
        let effect = composer(&mut rt, &mut app, "continue");
        assert!(
            matches!(effect, Effect::Agent(Action::LoadHistory { conversation: thread, cursor: Some(c), .. }) if thread == conversation(1) && c == "page")
        );
        let id = app.current().unwrap().active_turn().unwrap().id;
        if cancel {
            assert_eq!(run(&mut rt, &mut app, Command::Interrupt(id)), Effect::None);
        }
        let delivery = history(&mut rt, &mut app, 1, "first", "initial answer");
        if cancel {
            assert_eq!(delivery, Effect::None);
            assert_eq!(app.current().unwrap().draft, "continue");
        } else {
            let Effect::Agent(Action::Submit(submit)) = delivery else {
                panic!("{delivery:?}")
            };
            assert_eq!(submit.run, id);
            assert!(submit.text.contains("initial answer"));
            assert!(submit.text.contains("recent"));
            assert!(submit.text.ends_with("continue"));
            let turn = app.current().unwrap().active_turn().unwrap();
            assert_eq!(turn.prompt, "continue");
            let context = turn.handoff_context.as_deref().unwrap();
            assert!(context.contains("initial answer") && !context.contains("naive-context"));
        }
    }
}

#[test]
fn a_failed_resume_keeps_the_draft_and_the_next_send_can_start_fresh() {
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/project".into());
    let session = app.current().unwrap().id;
    let choose = |backend: &str| Command::SetBackend {
        options: Default::default(),
        remember: true,
        session,
        backend: backend.into(),
    };
    for (backend, text) in [("codex", "first"), ("claude", "second")] {
        run(&mut rt, &mut app, choose(backend));
        let Effect::Agent(Action::Submit(submit)) = composer(&mut rt, &mut app, text) else {
            panic!()
        };
        for change in [
            Change::Started(ConversationRef {
                provider: backend.into(),
                native_id: "native".into(),
            }),
            Change::Finished(Outcome::Completed),
        ] {
            rt.update(&mut app, Msg::Agent(AgentEvent::turn(submit.run, change)));
        }
    }
    run(&mut rt, &mut app, choose("codex"));
    let Effect::Agent(Action::Submit(resume)) = composer(&mut rt, &mut app, "next") else {
        panic!()
    };
    assert_eq!(resume.conversation.unwrap().native_id, "native");
    assert!(!resume.text.contains("User: first"));
    assert!(resume.text.contains("User: second"));
    let update = rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            resume.run,
            Change::Finished(Outcome::Failed("thread not found".into())),
        )),
    );
    assert_eq!(update.single(), Effect::None);
    assert_eq!(app.current().unwrap().draft, "next");
    let Effect::Agent(Action::Submit(fresh)) = composer(&mut rt, &mut app, "next") else {
        panic!()
    };
    assert!(fresh.conversation.is_none());
    assert!(fresh.text.contains("User: first") && fresh.text.contains("User: second"));
    assert_eq!(fresh.text.matches("next").count(), 1);
}

#[test]
fn submit_listeners_can_wait_for_history_and_a_timer_without_following_focus() {
    let mut rt = parse(
        r#"
        naive.g.statusline_git = false
        naive.g.github = false
        naive.sessions.before_submit:add(function(event)
          assert(not naive.sessions.load_older(event.session.id, 4))
          naive.sleep(0)
          event.context = "note"
          event.text = event.text .. " edited"
        end)
        naive.sessions.before_submit:add(function(event)
          event.context = event.context .. " for " .. event.session.id
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/one".into());
    let first = app.current().unwrap().id;
    rt.compose(&mut app, 100, 24);
    assert_eq!(rt.update(&mut app, Msg::Timer).single(), Effect::None);
    assert_eq!(composer(&mut rt, &mut app, "original"), Effect::None);
    app.open("/two".into());
    let Effect::Agent(Action::Submit(submit)) = rt.update(&mut app, Msg::Timer).single() else {
        panic!("{:?}", app.notice())
    };
    assert_ne!(app.current().unwrap().id, first);
    assert_eq!(submit.run.session, first);
    assert!(submit.text.contains("note for 1"));
    assert!(submit.text.ends_with("original edited"));
    assert_eq!(app.sessions()[0].latest().unwrap().prompt, "original");
}

#[test]
fn a_cancelled_or_failed_listener_never_sends_and_restores_the_original_draft() {
    for result in [
        "event.cancelled = true",
        "naive.system({'unused'}, {}, function() end) error('no context')",
        "coroutine.yield()",
        "event.resume = true",
    ] {
        let mut rt = parse(&format!(
            r#"
            naive.g.statusline_git = false
            naive.g.github = false
            naive.sessions.before_submit:add(function(event)
              naive.sleep(0)
              event.text = "replaced"
              {result}
            end)
        "#
        ))
        .unwrap()
        .runtime;
        let mut app = App::default();
        app.open("/project".into());
        rt.compose(&mut app, 100, 24);
        assert_eq!(rt.update(&mut app, Msg::Timer).single(), Effect::None);
        assert_eq!(composer(&mut rt, &mut app, "draft"), Effect::None);
        assert_eq!(rt.update(&mut app, Msg::Timer).single(), Effect::None);
        assert!(rt.process_requests().is_empty());
        let session = app.current().unwrap();
        assert!(session.active_turn().is_none());
        assert_eq!(session.draft, "draft");
    }
}

#[test]
fn a_tool_can_read_cold_and_older_history_without_focusing_the_target() {
    let (mut rt, mut app, _) = restored(2);
    let caller = app.current().unwrap().id;
    let target = app.sessions()[0].id;
    let uuid = app.sessions()[0].uuid.to_string();
    app.dispatch(Command::SetDraft {
        session: caller,
        text: "look up".into(),
    });
    assert!(matches!(app.dispatch(Command::Submit), Effect::Agent(_)));
    let args = serde_json::json!({"session_id":uuid,"all_projects":true,"offset":1,"limit":1});
    let crate::ToolReply::Later(read) = rt
        .call_tool(&mut app, caller, "read_session", args)
        .unwrap()
    else {
        panic!("expected a history request");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    rt.finish_tool(&mut app, read, move |reply| tx.send(reply).unwrap());
    assert_eq!(loading(rt.update(&mut app, Msg::Wake).single()), 1);
    let next = rt.update(
        &mut app,
        Msg::Agent(AgentEvent::History {
            session: target,
            conversation: conversation(1),
            older: Some("page".into()),
            result: Ok(vec![HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt: "recent".into(),
                items: vec![],
                outcome: Outcome::Completed,
            }]),
        }),
    );
    assert!(
        matches!(next.single(),Effect::Agent(Action::LoadHistory {cursor:Some(c), ..}) if c == "page")
    );
    history(&mut rt, &mut app, 1, "old", "answer");
    let reply = rx.try_recv().unwrap().unwrap();
    assert_eq!(reply["turns"][0]["text"], "User: old\nAssistant: answer");
    assert_eq!(app.current().unwrap().id, caller);
    assert!(!reply.to_string().contains("a long output"));
}

#[test]
fn pending_history_tools_expire_with_their_callers_turn() {
    let (mut rt, mut app, _) = restored(2);
    let caller = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session: caller,
        text: "search".into(),
    });
    let Effect::Agent(Action::Submit(submit)) = app.dispatch(Command::Submit) else {
        panic!()
    };
    let args = serde_json::json!({"query":"old prompt","all_projects":true});
    let crate::ToolReply::Later(read) = rt
        .call_tool(&mut app, caller, "search_sessions", args)
        .unwrap()
    else {
        panic!("expected a history request");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    rt.finish_tool(&mut app, read, move |reply| tx.send(reply).unwrap());
    let Effect::Search(token, query) = rt.update(&mut app, Msg::Wake).single() else {
        panic!("expected index search")
    };
    assert_eq!(query.sessions, Some(vec![app.sessions()[0].uuid]));
    assert_eq!(
        loading(
            rt.update(&mut app, Msg::Searched(token, Err("unavailable".into())))
                .single()
        ),
        1
    );
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            submit.run,
            Change::Finished(Outcome::Interrupted),
        )),
    );
    assert!(rx.try_recv().unwrap().is_err());
    history(&mut rt, &mut app, 1, "old prompt", "late response");
}

/// Settle with a store that saves every relation, returning those apart, or
/// refuses all of them for a reason.
pub(super) fn settle_relations(
    rt: &mut Runtime,
    app: &mut App,
    refusal: Option<&str>,
) -> (Vec<Effect>, Vec<naive_client::NewRelation>) {
    use naive_client::{RelationRequest, TurnRelation};
    let (mut effects, mut saved) = (vec![], vec![]);
    let mut queue = std::collections::VecDeque::from(settle(rt, app));
    while let Some(effect) = queue.pop_front() {
        let Effect::Relations(token, RelationRequest::Save(relation)) = effect else {
            effects.push(effect);
            continue;
        };
        let reply = TurnRelation {
            from_turn: relation.from,
            from_session: naive_client::Uuid::now_v7(),
            to_turn: relation.to,
            to_session: naive_client::Uuid::now_v7(),
            kind: relation.kind.clone(),
            data: None,
            created_at: 1,
        };
        let result = match refusal {
            Some(reason) => Err(reason.to_owned()),
            None => {
                saved.push(relation);
                Ok(vec![reply])
            }
        };
        queue.extend(rt.update(app, Msg::Related(token, result)).effects);
        queue.extend(settle(rt, app));
        queue.retain(|effect| *effect != Effect::None);
    }
    (effects, saved)
}

/// Run the timers that are due, collecting what they ask the host to do.
pub(super) fn settle(rt: &mut Runtime, app: &mut App) -> Vec<Effect> {
    let mut effects = vec![];
    while rt
        .next_timer()
        .is_some_and(|due| due <= std::time::Instant::now())
    {
        effects.extend(rt.update(app, Msg::Timer).effects);
    }
    effects
}

pub(super) fn catalog(models: &[&str], permissions: &[&str]) -> Vec<naive_client::OptionSpec> {
    let spec = |id: &str, choices: &[&str]| naive_client::OptionSpec {
        id: id.into(),
        name: id.into(),
        default: choices[0].into(),
        strict: false,
        choices: choices
            .iter()
            .map(|id| naive_client::OptionChoice {
                id: (*id).into(),
                label: (*id).into(),
                detail: String::new(),
                options: vec![],
            })
            .collect(),
    };
    vec![spec("model", models), spec("permissions", permissions)]
}

#[test]
fn an_agent_delegates_to_another_model_and_hears_back() {
    let config = parse("naive.g.github = false; naive.g.statusline_git = false").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/work".into());
    for (name, models) in [("codex", ["gpt", "mini"]), ("claude", ["sonnet", "opus"])] {
        let levels = ["workspace", "read-only", "full"];
        let msg = Msg::BackendOptions(name.into(), catalog(&models, &levels));
        rt.update(&mut app, msg);
    }
    let parent = app.current().unwrap().id;
    let Effect::Agent(Action::Submit(work)) = composer(&mut rt, &mut app, "delegate this") else {
        panic!()
    };
    let turn = |run, change| Msg::Agent(AgentEvent::turn(run, change));
    let thread = |provider: &str, id: &str| ConversationRef {
        provider: provider.into(),
        native_id: id.into(),
    };
    rt.update(
        &mut app,
        turn(work.run, Change::Started(thread("codex", "p"))),
    );
    app.open("/other".into());
    let elsewhere = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session: elsewhere,
        text: "unfinished".into(),
    });

    let args = |extra: serde_json::Value| {
        let mut args = serde_json::json!({"task":"Review it","agent":"claude","model":"opus"});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    for bad in [
        serde_json::json!({"model":"gpt"}),
        serde_json::json!({"agent":"nobody"}),
        serde_json::json!({"options":{"permissions":"full"}}),
    ] {
        assert!(
            rt.call_tool(&mut app, parent, "delegate_task", args(bad))
                .is_err()
        );
    }
    let good = args(serde_json::json!({}));
    let crate::ToolReply::Later(child) = rt
        .call_tool(&mut app, parent, "delegate_task", good)
        .unwrap()
    else {
        panic!("expected a child")
    };
    let (tx, rx) = std::sync::mpsc::channel();
    rt.finish_tool(&mut app, child, move |reply| tx.send(reply).unwrap());
    let Effect::Agent(Action::Submit(task)) = rt.update(&mut app, Msg::Wake).single() else {
        panic!("expected the child's first prompt")
    };
    let reply = rx.try_recv().unwrap().unwrap();
    let session = &app.sessions()[task.run.session.index()];
    assert_eq!(reply["session_id"], session.uuid.to_string());
    assert_eq!(reply["model"], "opus");
    assert_eq!(session.parent, Some(parent));
    assert_eq!(app.backend(session.id), "claude");
    assert_eq!(task.text, "Review it");
    assert_eq!(task.options["model"], "opus");
    assert_eq!(task.options["permissions"], "workspace");

    rt.update(
        &mut app,
        turn(task.run, Change::Started(thread("claude", "c"))),
    );
    let answer = message("answer", "Two bugs\nin main.rs");
    rt.update(&mut app, turn(task.run, Change::Item(answer)));
    rt.update(
        &mut app,
        turn(task.run, Change::Finished(Outcome::Completed)),
    );
    assert_eq!(
        settle_relations(&mut rt, &mut app, None).0,
        [],
        "the parent is still working"
    );
    rt.update(
        &mut app,
        turn(work.run, Change::Finished(Outcome::Completed)),
    );
    let effects = settle_relations(&mut rt, &mut app, None).0;
    let [Effect::Agent(Action::Submit(wake))] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(wake.run.session, parent);
    assert!(
        wake.text.contains("> Two bugs\n> in main.rs"),
        "{}",
        wake.text
    );

    rt.update(
        &mut app,
        turn(wake.run, Change::Started(thread("codex", "p"))),
    );
    rt.update(
        &mut app,
        turn(wake.run, Change::Finished(Outcome::Completed)),
    );
    assert_eq!(settle_relations(&mut rt, &mut app, None).0, []);
    let effect = app.follow_up(parent, "and then?".into(), None);
    let Effect::Agent(Action::Submit(wake)) = effect else {
        panic!()
    };
    rt.update(
        &mut app,
        turn(wake.run, Change::Started(thread("codex", "p"))),
    );

    let id = serde_json::json!({"session_id":reply["session_id"],"message":"Fix them"});
    rt.call_tool(&mut app, parent, "send_message", id).unwrap();
    let effects = settle_relations(&mut rt, &mut app, None).0;
    let [Effect::Agent(Action::Submit(again))] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(again.run.session, task.run.session);
    assert!(again.text.ends_with("Fix them") && !again.text.contains("<naive-origin"));
    assert_eq!(again.origin.as_ref().unwrap().0["kind"], "naive.messages");
    rt.update(
        &mut app,
        turn(again.run, Change::Started(thread("claude", "c"))),
    );
    let id = serde_json::json!({"session_id":reply["session_id"]});
    rt.call_tool(&mut app, parent, "stop_task", id).unwrap();
    assert_eq!(
        settle_relations(&mut rt, &mut app, None).0,
        [Effect::Agent(Action::Interrupt(again.run))]
    );
    rt.update(
        &mut app,
        turn(again.run, Change::Finished(Outcome::Interrupted)),
    );
    rt.update(
        &mut app,
        turn(wake.run, Change::Finished(Outcome::Completed)),
    );
    assert_eq!(settle_relations(&mut rt, &mut app, None).0, []);
    assert_eq!(app.current().unwrap().id, elsewhere);
    assert_eq!(app.current().unwrap().draft, "unfinished");
}

#[test]
fn a_tool_can_only_create_a_background_child_of_its_caller() {
    for opts in [
        "parent = 1, prompt = 'x', background = true",
        "parent = 2, prompt = 'x'",
        "parent = 2, prompt = 'x', background = true, consume = 'work'",
        "parent = 2, native_id = 'thread', background = true",
        "cwd = '/elsewhere'",
        "cwd = '/elsewhere', prompt = 'x', background = true",
    ] {
        let mut rt = parse(&format!(
            "naive.tools.register('bad', {{ description = 'x', run = function()
               naive.sessions.create({{ {opts} }}, function() end) end }})"
        ))
        .unwrap()
        .runtime;
        let mut app = App::default();
        app.open("/one".into());
        app.open("/two".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "work".into(),
        });
        app.dispatch(Command::Submit);
        let result = rt.call_tool(&mut app, session, "bad", serde_json::json!({}));
        assert!(result.is_err(), "{opts}");
        assert_eq!(app.sessions().len(), 2);
    }
}

#[test]
fn automatic_pr_checks_only_redraw_when_links_or_conflicts_change() {
    let (mut runtime, mut app) = worktree();
    for (mergeable, redraw) in [
        ("MERGEABLE", true),
        ("MERGEABLE", false),
        ("CONFLICTING", true),
        ("UNKNOWN", false),
        ("MERGEABLE", true),
    ] {
        tick(&mut runtime, &mut app);
        let listing = format!("feature\t{PR}\tOPEN\t{mergeable}\n");
        branch_lookup(&mut runtime, &mut app, &listing);
        assert_eq!(
            git_reply(&mut runtime, &mut app, "feature").redraw,
            redraw,
            "{mergeable}"
        );
        tick(&mut runtime, &mut app);
    }
}

#[test]
fn a_full_cache_of_running_sessions_still_serves_a_history_reader() {
    let (mut runtime, mut app, _) = restored(9);
    for n in 1..=8 {
        let id = app.sessions()[n - 1].id;
        assert_eq!(loading(app.load_history(id)), n);
        history(&mut runtime, &mut app, n, "hello", "hi");
        assert!(app.sessions()[n - 1].latest().is_some());
        assert!(matches!(
            app.follow_up(id, "next".into(), None),
            Effect::Agent(Action::Submit(_))
        ));
    }
}

#[test]
fn failed_conversation_retries_on_enter() {
    let (mut runtime, mut app, _) = restored(2);
    let session = app.sessions()[0].id;
    assert_eq!(
        loading(run(&mut runtime, &mut app, Command::Focus(session))),
        1
    );
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::History {
            session,
            conversation: conversation(1),
            older: None,
            result: Err("missing\nthread".into()),
        }),
    );
    let panes = runtime.compose(&mut app, 120, 28);
    let (panel, view) = panes
        .iter()
        .find_map(|pane| {
            let view = pane.document()?;
            row_of(view, "status").map(|_| (pane.id, view))
        })
        .unwrap();
    let rows: Vec<String> = view
        .rows
        .iter()
        .map(|row| row.line.spans.iter().map(|s| s.text.as_str()).collect())
        .collect();
    assert_eq!(
        rows,
        [
            "Could not load history. Press Enter to retry.",
            "missing thread"
        ]
    );
    let generation = view.generation;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    let key = Command::ListKey(panel, "<CR>".into(), Some(generation));
    assert_eq!(loading(run(&mut runtime, &mut app, key)), 1);
}

#[test]
fn sync_command_reports_appends_noop_and_error() {
    let (mut rt, mut app, _) = restored(1);
    let id = app.current().unwrap().id;
    for (result, notice) in [
        (Ok(2), "Synced 2 turns"),
        (Ok(0), "Already up to date"),
        (Err("No history".into()), "No history"),
    ] {
        assert_eq!(command_line(&mut rt, &mut app, "sync"), Effect::Sync(id));
        rt.update(&mut app, Msg::HistorySynced(id, result));
        assert_eq!(notification(&rt).as_deref(), Some(notice));
    }
}

#[test]
fn focus_during_sync_resumes_the_deferred_history_load() {
    for result in [Ok(0), Ok(1), Err("offline".into())] {
        let (_, mut app, _) = restored(2);
        let id = app.sessions()[0].id;
        app.begin_sync(id).unwrap();
        assert!(!matches!(
            app.dispatch(Command::Focus(id)),
            Effect::Agent(Action::LoadHistory { .. })
        ));
        assert_eq!(
            loading(app.update(Msg::HistorySynced(id, result)).effect),
            1
        );
    }
}

#[test]
fn storage_failure_completes_pending_sync_and_unlocks_the_session() {
    let (mut rt, mut app, _) = restored(1);
    let id = app.current().unwrap().id;
    assert_eq!(command_line(&mut rt, &mut app, "sync"), Effect::Sync(id));
    app.begin_sync(id).unwrap();
    rt.update(&mut app, Msg::StorageFailed);
    assert!(!app.current().unwrap().busy());
    assert!(notification(&rt).unwrap().contains("storage"));
}

#[test]
fn daemon_backfill_dispatches_only_one_page_at_a_time() {
    let (mut rt, mut app, _) = restored(2);
    fn next(rt: &mut Runtime, app: &mut App) -> Effect {
        for _ in 0..10 {
            rt.expire_next_timer();
            let effect = rt.update(app, Msg::Timer).single();
            if effect != Effect::None {
                return effect;
            }
        }
        panic!("missing backfill request")
    }
    rt.storage_ready().unwrap();
    assert!(settle(&mut rt, &mut app).is_empty());
    assert_eq!(next(&mut rt, &mut app), Effect::Backfill(None));
    let sessions = app.sessions();
    let (first, second) = (sessions[0].id, sessions[1].id);
    let rows = vec![
        (sessions[0].uuid, "codex".into()),
        (sessions[1].uuid, "claude".into()),
    ];
    assert_eq!(
        rt.update(&mut app, Msg::Incomplete(Ok(rows))).single(),
        Effect::Backfill(Some(second))
    );
    assert_eq!(
        rt.update(&mut app, Msg::Backfilled(Err("missing".into())))
            .single(),
        Effect::None
    );
    assert_eq!(next(&mut rt, &mut app), Effect::Backfill(Some(first)));
}

#[test]
fn complete_literal_search_replies_without_loading_the_transcript() {
    let (mut rt, mut app, _) = restored(2);
    let caller = app.current().unwrap().id;
    let target = app.sessions()[0].uuid;
    app.dispatch(Command::SetDraft {
        session: caller,
        text: "search".into(),
    });
    assert!(matches!(app.dispatch(Command::Submit), Effect::Agent(_)));
    let args = serde_json::json!({"query":"old prompt","all_projects":true,"cursor": format!("{target}:47")});
    let crate::ToolReply::Later(read) = rt
        .call_tool(&mut app, caller, "search_sessions", args)
        .unwrap()
    else {
        panic!("expected search");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    rt.finish_tool(&mut app, read, move |reply| tx.send(reply).unwrap());
    let Effect::Search(token, query) = rt.update(&mut app, Msg::Wake).single() else {
        panic!("expected search")
    };
    assert_eq!(query.sessions, Some(vec![target]));
    let page = naive_client::SearchPage {
        matches: vec![naive_client::SearchHit {
            uuid: target,
            turn_uuid: naive_client::Uuid::now_v7(),
            seq: -43,
            offset: 47,
            match_in: "prompt".into(),
            snippet: "Old prompt".into(),
            history_complete: true,
        }],
        has_more: false,
    };
    assert_eq!(
        rt.update(&mut app, Msg::Searched(token, Ok(page))).single(),
        Effect::None
    );
    let result = rx.try_recv().unwrap().unwrap();
    assert_eq!(result["sessions"][0]["offset"], 47);
    assert_eq!(result["sessions"][0]["snippet"], "Old prompt");
    assert!(app.sessions()[0].turns.is_empty());
}

#[test]
fn a_followed_turn_with_another_provider_index_reports_its_end() {
    use naive_client::{Outcome, RunId, StoredPage, Turn};
    let (mut rt, mut app, _) = restored(2);
    rt.lua
        .load(
            r#"
            ended = {}
            local events = naive.sessions.events
            for name, stream in pairs({ ["session.finish"] = events.finished, ["session.idle"] = events.idle }) do
              stream:on(function(event) table.insert(ended, name .. " " .. event.turn_uuid) end)
            end
            "#,
        )
        .exec()
        .unwrap();
    let session = app.sessions()[0].id;
    assert_eq!(loading(run(&mut rt, &mut app, Command::Focus(session))), 1);
    let past = |index| {
        let turn = HistoricalTurn {
            prompt: "old".into(),
            outcome: Outcome::Completed,
            items: vec![],
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
        };
        Turn::historical(RunId { session, index }, turn)
    };
    let page = StoredPage {
        join_index: Some(5),
        recovered: None,
        session,
        turns: vec![past(0), past(1)],
        before: None,
        failed: None,
    };
    rt.update(&mut app, Msg::Stored(page));
    let followed = RunId { session, index: 5 };
    for change in [
        Change::Joined(conversation(1), "outside".into()),
        Change::Finished(Outcome::Completed),
    ] {
        rt.update(&mut app, Msg::Agent(AgentEvent::turn(followed, change)));
    }
    settle(&mut rt, &mut app);
    let turns = &app.sessions()[0].turns;
    let turn = turns.last().unwrap();
    assert_eq!((turns.len(), turn.id.index, turn.active()), (3, 2, false));
    assert_eq!(
        rt.lua.globals().get::<Vec<String>>("ended").unwrap(),
        ["session.finish", "session.idle"].map(|name| format!("{name} {}", turn.uuid))
    );
}

#[test]
fn turn_relations_reach_lua_and_fail_for_mounts_and_lost_storage() {
    use naive_client::{RelationDirection, RelationQuery, RelationRequest, TurnRelation, Uuid};
    let (mut rt, mut app, _) = restored(2);
    let globals = rt.lua.globals();
    let run = |rt: &mut Runtime, app: &mut App, code: &str| {
        let action = rt.lua.load(code).into_function().unwrap();
        rt.lua.globals().set("act", action).unwrap();
        rt.lua.load("naive.defer(0, act)").exec().unwrap();
        settle(rt, app)
    };
    let (from, to) = (Uuid::now_v7(), Uuid::now_v7());
    let save = format!(
        "naive.sessions.relate_turns({{ from = '{from}', to = '{to}', kind = 'x.y', data = {{ n = 1 }} }},
           function(saved, reason) result = saved and saved.data.n or reason end)"
    );
    let find = "local found, reason = naive.sessions.turn_relations({
          sessions = { 2 }, direction = 'incoming', kind = 'x.y', limit = 7, offset = 14 })
        result = found and #found .. ' ' .. found[1].to_session .. ' ' .. tostring(found[1].from_session) or reason";
    let effects = run(&mut rt, &mut app, &format!("{save}\n{find}"));
    let [
        Effect::Relations(saving, RelationRequest::Save(relation)),
        Effect::Relations(finding, RelationRequest::Find(query)),
    ] = &effects[..]
    else {
        panic!("{effects:?}")
    };
    assert_eq!((relation.from, relation.to), (from, to));
    assert_eq!(relation.data, Some(serde_json::json!({"n": 1})));
    let session = app.sessions()[1].uuid;
    let expected = RelationQuery {
        turns: vec![],
        sessions: vec![session],
        direction: RelationDirection::Incoming,
        kind: Some("x.y".into()),
        limit: 7,
        offset: 14,
    };
    assert_eq!(*query, expected);
    let row = TurnRelation {
        from_turn: from,
        from_session: Uuid::now_v7(),
        to_turn: to,
        to_session: session,
        kind: "x.y".into(),
        data: relation.data.clone(),
        created_at: 5,
    };
    rt.update(&mut app, Msg::Related(*saving, Ok(vec![row.clone()])));
    assert_eq!(globals.get::<i64>("result").unwrap(), 1);
    rt.update(&mut app, Msg::Related(*finding, Ok(vec![row])));
    assert_eq!(globals.get::<String>("result").unwrap(), "1 2 nil");

    for (data, expected) in [
        ("('x'):rep(65536)", "65536 bytes"),
        (
            "naive.json.decode(('['):rep(65) .. (']'):rep(65))",
            "64 levels",
        ),
    ] {
        let save = save.replace("{ n = 1 }", data);
        assert_eq!(run(&mut rt, &mut app, &save), []);
        let reason = globals.get::<String>("result").unwrap();
        assert!(reason.contains(expected), "{reason}");
    }

    app.workspace_mut()
        .restore_on_host(Some("studio".into()), "/work".into(), Default::default());
    assert_eq!(run(&mut rt, &mut app, &find.replace("{ 2 }", "{ 3 }")), []);
    let reason = globals.get::<String>("result").unwrap();
    assert!(reason.contains("local sessions"), "{reason}");

    assert_eq!(run(&mut rt, &mut app, find).len(), 1);
    for _ in 0..2 {
        rt.update(&mut app, Msg::StorageFailed);
        settle(&mut rt, &mut app);
        let reason = globals.get::<String>("result").unwrap();
        assert!(reason.contains("storage is unavailable"), "{reason}");
        globals.set("result", "").unwrap();
        assert_eq!(run(&mut rt, &mut app, find), []);
    }
}

#[test]
fn tools_can_read_turn_relations_but_not_write_them() {
    let mut rt = parse(
        r#"
        naive.tools.register("sources", {
          description = "Count the turns that led to this session",
          run = function(ctx)
            return naive.sessions.turn_relations({ sessions = { ctx.session } }, function(found)
              return { count = #found }
            end)
          end,
        })
        naive.tools.register("forge", {
          description = "Attempt a write",
          run = function(ctx)
            local turn = naive.sessions.turns(ctx.session, { last = 1 })[1].uuid
            return naive.sessions.relate_turns({ from = turn, to = turn, kind = "x" }, function() end)
          end,
        })
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    let id = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session: id,
        text: "go".into(),
    });
    app.dispatch(Command::Submit);
    let none = || serde_json::json!({});
    let error = rt.call_tool(&mut app, id, "forge", none()).unwrap_err();
    assert!(error.to_string().contains("only read"), "{error}");
    let crate::ToolReply::Later(read) = rt.call_tool(&mut app, id, "sources", none()).unwrap()
    else {
        panic!("expected a query")
    };
    let (tx, rx) = std::sync::mpsc::channel();
    rt.finish_tool(&mut app, read, move |reply| tx.send(reply).unwrap());
    let Effect::Relations(token, _) = rt.update(&mut app, Msg::Wake).single() else {
        panic!("expected a query")
    };
    rt.update(&mut app, Msg::Related(token, Ok(vec![])));
    assert_eq!(
        rx.try_recv().unwrap().unwrap(),
        serde_json::json!({"count": 0})
    );
}
