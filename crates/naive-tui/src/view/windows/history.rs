use super::*;
use naive_client::ItemStatus;

fn history(count: usize, older: Option<String>) -> App {
    use naive_client::{ConversationRef, HistoricalTurn, Outcome};
    let mut app = App::default();
    app.open("/a".into());
    let mut saved = app.saved_state();
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "thread".into(),
    };
    saved.sessions[0].conversation = Some(conversation.clone());
    let (mut app, focus) = App::restore(saved);
    assert!(matches!(
        app.dispatch(focus),
        Effect::Agent(Action::LoadHistory { limit: 1, .. })
    ));
    let session = app.current().unwrap().id;
    app.update(Msg::Agent(AgentEvent::History {
        session,
        conversation,
        older,
        result: Ok((0..count)
            .map(|n| HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt: n.to_string(),
                items: vec![],
                outcome: Outcome::Completed,
            })
            .collect()),
    }));
    app
}

#[tokio::test]
async fn fill_uses_the_rendered_height_and_stops_when_full() {
    use naive_client::{HistoricalTurn, Outcome};
    use ratatui::layout::Size;
    use tokio::sync::{mpsc, oneshot};
    use tokio::time::{Duration, timeout};

    let mut app = history(1, Some("older".into()));
    let session = app.current().unwrap().id;
    let conversation = app.current().unwrap().meta.conversation.clone().unwrap();
    let mut ui = Source::Bundled.load().unwrap().runtime;
    let (_tx, rx) = mpsc::channel(1);
    let mut tui = crate::Tui::new(rx);
    tui.screen.attach(
        1,
        crate::View {
            size: Size::new(100, 30),
            cell: None,
            directory: "/".into(),
            notice: None,
            clipboard: mpsc::channel(1).0,
            close: oneshot::channel().0,
        },
    );
    tui.draw(&mut app, &mut ui);
    let command = timeout(Duration::from_secs(1), tui.next_command(&mut app))
        .await
        .unwrap()
        .unwrap();
    let Effect::Agent(Action::LoadHistory { limit, cursor, .. }) = app.dispatch(command) else {
        panic!("expected a page to fill the transcript")
    };
    assert_eq!(cursor.as_deref(), Some("older"));
    assert!((1..10).contains(&limit));
    tui.draw(&mut app, &mut ui);
    assert!(tui.hits.fill_history.is_none());
    app.update(Msg::Agent(AgentEvent::History {
        session,
        conversation: conversation.clone(),
        older: Some("more".into()),
        result: Ok(vec![HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: "wrapped ".repeat(500),
            items: vec![],
            outcome: Outcome::Completed,
        }]),
    }));
    tui.draw(&mut app, &mut ui);
    assert!(tui.hits.fill_history.is_none());
    assert_eq!(app.anchor(session), None);

    tui.screen
        .accept(1, crossterm::event::Event::Resize(150, 90));
    tui.draw(&mut app, &mut ui);
    let command = timeout(Duration::from_secs(1), tui.next_command(&mut app))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(app.dispatch(command), Effect::Agent(Action::LoadHistory { cursor: Some(c), .. }) if c == "more")
    );
    app.update(Msg::Agent(AgentEvent::History {
        session,
        conversation,
        older: None,
        result: Err("unavailable".into()),
    }));
    tui.draw(&mut app, &mut ui);
    assert!(
        timeout(Duration::from_millis(20), tui.next_command(&mut app))
            .await
            .is_err()
    );
}

#[test]
fn older_images_fill_the_space_above_the_latest_turn() {
    use naive_client::{HistoricalTurn, ItemInfo, ItemSnapshot, Outcome};

    for height in [14, 50] {
        let mut app = history(1, Some("older".into()));
        let session = app.current().unwrap().id;
        let conversation = app.current().unwrap().meta.conversation.clone().unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, height)).unwrap();
        let mut ui = Source::Bundled.load().unwrap().runtime;
        let mut draw = |app: &mut App| {
            let mut hits = Hits::default();
            let frame = terminal
                .draw(|frame| {
                    hits = render(
                        frame,
                        app,
                        &mut Editors::default(),
                        Options::default(),
                        &mut ui,
                        &mut Default::default(),
                        &Default::default(),
                    );
                })
                .unwrap();
            let cells = frame.buffer.content();
            let prompt = cells.iter().position(|cell| cell.symbol() == "0").unwrap();
            let latest = hits
                .documents
                .iter()
                .find(|(_, r, _)| {
                    usize::from(r.y) == prompt / 80
                        && usize::from(r.x) <= prompt % 80
                        && prompt % 80 < usize::from(r.right())
                })
                .unwrap();
            if let Some(image) = cells.iter().position(|cell| cell.symbol() == "▀") {
                assert!(image < prompt);
            }
            let prompt = (latest.2.item.clone(), latest.2.line.clone(), latest.2.byte);
            (
                prompt,
                cells.iter().any(|cell| cell.symbol() == "▀"),
                hits.fill_history,
            )
        };
        let (before, false, Some(fill)) = draw(&mut app) else {
            panic!("expected a partial page")
        };
        assert!(matches!(
            app.dispatch(fill),
            Effect::Agent(Action::LoadHistory { .. })
        ));
        assert_eq!(draw(&mut app).0, before);
        let mut info = ItemInfo::message(ItemStatus::Completed);
        info.data = serde_json::json!({"images": [{"offset": 6,
            "thumbnail": {"columns": 1, "rows": 1, "width":1,"height":2,"rgba": "/wAA/w=="}}]})
        .into();
        app.update(Msg::Agent(AgentEvent::History {
            session,
            conversation,
            older: None,
            result: Ok(vec![HistoricalTurn {
                provider_change: None,
                native_turn_id: None,
                duration_ms: None,
                prompt: "Show the palette".into(),
                items: vec![ItemSnapshot {
                    id: "palette".into(),
                    info,
                    text: Some("Sample".into()),
                }],
                outcome: Outcome::Completed,
            }]),
        }));
        let (after, image, fill) = draw(&mut app);
        assert!(image && fill.is_none());
        assert_eq!(before, after);
        assert_eq!(draw(&mut app).0, before);
    }
}

#[test]
fn scrolling_up_requests_older_turns_even_when_the_page_fits() {
    let mut app = history(5, Some("before".into()));
    let mut ui = Source::Bundled.load().unwrap().runtime;
    let mut terminal = Terminal::new(TestBackend::new(80, 60)).unwrap();
    let mut hits = Hits::default();
    terminal
        .draw(|f| {
            hits = render(
                f,
                &mut app,
                &mut Editors::default(),
                Options::default(),
                &mut ui,
                &mut Default::default(),
                &Default::default(),
            )
        })
        .unwrap();
    let fill = hits.fill_history.unwrap();
    assert!(
        matches!(app.dispatch(fill),Effect::Agent(Action::LoadHistory{cursor:Some(c),..}) if c=="before")
    );
}

#[test]
fn live_preview_moves_between_tools_and_expires_without_a_reply() {
    for projection in [
        "",
        "naive.transcript.render=function(t,v) return naive.transcript.views.full(t,v) end",
    ] {
        let mut screen = projected_screen(projection);
        let run = screen.start("test");
        screen.confirm(run);
        for (change, expected) in [
            (
                super::positions::image_tool("a", "first", ItemStatus::Completed),
                Some("1:a"),
            ),
            (
                super::positions::image_tool("b", "second", ItemStatus::Completed),
                Some("1:b"),
            ),
            (Change::Finished(Outcome::Interrupted), None),
        ] {
            screen.change(run, change);
            let (hits, lines) = screen.render(120);
            let previews: Vec<_> = hits
                .documents
                .iter()
                .filter(|(id, rect, _)| {
                    *id == screen.app.panel() && lines[rect.y as usize].contains('▀')
                })
                .map(|(_, _, r)| r.item.as_ref())
                .collect();
            assert_eq!(!previews.is_empty(), expected.is_some(), "{lines:?}");
            if let Some(id) = expected {
                assert!(
                    previews.iter().all(|item| item.contains(id)),
                    "{previews:?}"
                );
            }
        }
    }
}
