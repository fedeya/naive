use super::*;
use crate::{Input, Tui, View, input};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use naive_client::Outcome;
use naive_client::{Action, AgentEvent, Change, Effect, Msg, PendingKeys};
use naive_runtime::{Runtime, config::Source};
use ratatui::{Terminal, backend::TestBackend};

mod history;
mod positions;

/// A position in a text.
fn cursor_row(runtime: &mut Runtime, app: &mut App, height: u16) -> usize {
    let panes = runtime.compose(app, 80, height);
    let view = panes
        .iter()
        .find(|p| p.id == app.panel())
        .unwrap()
        .document()
        .unwrap();
    view.top
        + view
            .rows
            .iter()
            .position(|row| row.cursor.is_some())
            .unwrap()
}

fn byte(anchor: naive_client::Anchor) -> usize {
    assert!(anchor.is_text());
    anchor.offset.try_into().unwrap()
}

struct Screen {
    app: App,
    runtime: Runtime,
}

impl Screen {
    fn new() -> Self {
        let config = Source::Bundled.load().unwrap();
        let mut app = App::default();
        app.keymap = config.keymap;
        app.open("/project".into());
        Self {
            app,
            runtime: config.runtime,
        }
    }

    fn without_sidebar() -> Self {
        let mut screen = Self::new();
        screen.lua("naive.g.hide_sidebar = true");
        screen
    }

    fn render(&mut self, width: u16) -> (Hits, Vec<String>) {
        self.render_with_editors(width, &mut Editors::default())
    }

    fn render_with_editors(&mut self, width: u16, editors: &mut Editors) -> (Hits, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, 18)).unwrap();
        let mut hits = Hits::default();
        term.draw(|frame| {
            hits = render(
                frame,
                &mut self.app,
                editors,
                Options::default(),
                &mut self.runtime,
                &mut Default::default(),
                &Default::default(),
            );
            let area = frame.area();
            let (views, delay) =
                self.runtime
                    .passive_floats(&mut self.app, area.width, area.height, None);
            if let Some(delay) = delay {
                hits.redraw_after(delay);
            }
            let palette = Palette(self.runtime.theme());
            for view in views {
                let layer = crate::float::draw(
                    frame,
                    crate::float::Layer::Passive(&mut hits.passive),
                    &view,
                    editors,
                    &palette,
                );
                hits.passive_views.push(layer);
            }
        })
        .unwrap();
        let lines = term
            .backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|c| c.symbol()).collect())
            .collect();
        (hits, lines)
    }

    fn event(&mut self, hits: &Hits, event: Event) {
        let cmd = input::command(&self.app, hits, &mut PendingKeys::default(), &event).unwrap();
        assert!(
            self.runtime
                .update(&mut self.app, Msg::Command(cmd))
                .effects
                .is_empty()
        );
    }

    fn item(&mut self) -> usize {
        self.render(120);
        self.lua("=naive.windows.current().anchor_item")
            .trim()
            .parse()
            .unwrap()
    }
    fn keys(&mut self, keys: &str) {
        let (hits, _) = self.render(120);
        let mut pending = PendingKeys::default();
        let mut handled = false;
        for token in naive_client::parse_keys(keys).unwrap() {
            let event = if let Some(ch) = naive_client::Keymap::control_chord(&token) {
                Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
            } else {
                Event::Key(KeyEvent::from(KeyCode::Char(token.chars().next().unwrap())))
            };
            if let Some(cmd) = input::command(&self.app, &hits, &mut pending, &event) {
                assert!(
                    self.runtime
                        .update(&mut self.app, Msg::Command(cmd))
                        .effects
                        .is_empty()
                );
                handled = true;
            }
        }
        assert!(handled, "missing mapping {keys}");
    }

    fn start(&mut self, text: &str) -> naive_client::RunId {
        let session = self.app.current().unwrap().id;
        self.runtime.update(
            &mut self.app,
            Msg::Command(Command::SetDraft {
                session,
                text: text.into(),
            }),
        );
        let [Effect::Agent(Action::Submit(submission))]: [Effect; 1] = self
            .runtime
            .update(&mut self.app, Msg::Command(Command::Submit))
            .effects
            .try_into()
            .unwrap()
        else {
            panic!("expected one submit")
        };
        submission.run
    }

    fn confirm(&mut self, run: naive_client::RunId) {
        self.runtime.update(
            &mut self.app,
            Msg::Agent(AgentEvent::turn(
                run,
                Change::Started(naive_client::ConversationRef {
                    provider: "codex".into(),
                    native_id: "local".into(),
                }),
            )),
        );
    }
}

#[test]
fn secondary_split_draft_reports_its_vim_mode_to_lua() {
    let mut screen = Screen::without_sidebar();
    screen.app.open("/second".into());
    let other = screen.app.current().unwrap().id;
    screen.render(120);
    screen.lua(
        "naive.windows.open(naive.sessions.list({ id = 1 })[1].conversation, { split = 'right' })",
    );
    let (hits, _) = screen.render(120);
    let app = &mut screen.app;
    let session = app.current().unwrap().id;
    assert_ne!(session, other);
    let draft = app.panels.prompt();
    app.dispatch(Command::SetDraft {
        session,
        text: "hello".into(),
    });
    for (key, label) in [('v', " VISUAL "), ('R', " REPLACE ")] {
        let app = &mut screen.app;
        app.dispatch(Command::Normal);
        app.panels.select_draft(other);
        app.dispatch(Command::FocusPanel(draft));
        assert_eq!(app.panel(), draft);
        assert_ne!(draft, app.panels.prompt());
        let mut editors = Editors::default();
        let event = Event::Key(KeyEvent::from(KeyCode::Char(key)));
        let editor = editors.vim_for(app, draft).unwrap();
        if let Some(crate::Edit::Changed(command)) = editor.handle(app, &hits, &event) {
            app.dispatch(command);
        }
        let (_, lines) = screen.render_with_editors(120, &mut editors);
        assert!(lines.last().unwrap().starts_with(label), "{lines:?}");
    }
}

#[test]
fn status_project_tracks_visible_path_and_opens_the_picker() {
    let mut screen = Screen::new();
    screen.app.open("/some/very/long/path/to/project".into());
    screen.app.dispatch(Command::Insert);
    let (hits, lines) = screen.render(24);
    let status = lines.last().unwrap();
    assert!(status.starts_with(" INSERT   …"), "{status}");
    assert!(status.ends_with("/project"), "{status}");
    let click = |app: &App, hits: &Hits, column| {
        let event = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 17,
            modifiers: KeyModifiers::NONE,
        });
        input::command(app, hits, &mut PendingKeys::default(), &event)
    };
    assert!(matches!(
        click(&screen.app, &hits, 10),
        Some(Command::Activate(..))
    ));
    assert!(matches!(
        click(&screen.app, &hits, 23),
        Some(Command::Activate(..))
    ));
    assert!(click(&screen.app, &hits, 3).is_none());
    let (hits, lines) = screen.render(100);
    assert_eq!(
        lines.last().unwrap().trim(),
        "INSERT   /some/very/long/path/to/project"
    );
    assert!(click(&screen.app, &hits, 99).is_none());
    let open = click(&screen.app, &hits, 11).unwrap();
    screen.runtime.update(&mut screen.app, Msg::Command(open));
    assert!(screen.app.float().is_some());
    screen.lua("naive.ui.close()");

    screen.app.notify("Saved".into());
    let (hits, lines) = screen.render(24);
    assert_eq!(lines.last().unwrap().trim(), "INSERT   Saved");
    assert!(click(&screen.app, &hits, 10).is_none());
    assert!(
        !hits
            .targets
            .iter()
            .any(|(_, cmd)| matches!(cmd, Command::Pick))
    );
}

#[test]
fn optional_header_owns_the_project_without_duplicating_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"require("naive.defaults").setup { header = require("naive.components.header") }"#,
    )
    .unwrap();
    let mut screen = Screen::new();
    screen.runtime = Source::Explicit(file).load().unwrap().runtime;
    let (hits, lines) = screen.render(100);
    assert!(lines[0].contains("naive  /project"));
    assert_eq!(lines.last().unwrap().trim(), "NORMAL");
    let open = input::command(
        &screen.app,
        &hits,
        &mut PendingKeys::default(),
        &Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }),
    )
    .unwrap();
    assert!(matches!(open, Command::Activate(..)));
    screen.runtime.update(&mut screen.app, Msg::Command(open));
    assert!(screen.app.float().is_some());
}

#[test]
fn transcript_pages_by_visible_height_and_arrows_move_one_row() {
    let mut screen = Screen::new();
    let run = screen.start("Inspect");
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Delta {
                item: "answer".into(),
                text: (0..90).map(|n| format!("line {n:02}\n")).collect(),
            },
        )),
    );
    let (hits, _) = screen.render(120);
    let panel = screen.app.panel();
    let page = usize::from(
        hits.scrolls
            .iter()
            .find(|(id, _)| *id == panel)
            .unwrap()
            .1
            .area
            .height,
    );
    let ctrl = |ch| Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
    let mut step = |event| {
        let (hits, _) = screen.render(120);
        screen.event(&hits, event);
        screen.render(120);
        Some(cursor_row(&mut screen.runtime, &mut screen.app, 18))
    };
    let row = 1;
    let first = step(Event::Key(KeyCode::Up.into())).unwrap();
    assert_eq!(step(ctrl('b')), Some(first - page * row));
    assert_eq!(
        step(Event::Key(KeyCode::Up.into())),
        Some(first - (page + 1) * row)
    );
    assert_eq!(
        step(Event::Key(KeyCode::Down.into())),
        Some(first - page * row)
    );
    assert_eq!(
        step(Event::Key(KeyCode::Down.into())),
        Some(first - (page - 1) * row)
    );
    assert_eq!(step(ctrl('f')), Some(first + 1));
}

#[test]
fn block_motion_crosses_turns_and_skips_wrapped_bodies() {
    let mut screen = Screen::new();
    let run = screen.start("First");
    for change in [
        Change::Final {
            item: "answer".into(),
            text: "long answer ".repeat(200),
        },
        Change::Finished(Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    screen.start("Second");
    let mut motion = |key: &str| {
        screen.keys(key);
        let item = screen.item();
        let turn: usize = screen
            .lua("=naive.windows.current().anchor_turn")
            .trim()
            .parse()
            .unwrap();
        (turn - 1, item)
    };
    assert_eq!(motion("{"), (0, 1));
    assert_eq!(motion("{"), (0, 0));
    assert_eq!(motion("}"), (0, 1));
    assert_eq!(motion("}"), (1, 0));
    assert_eq!(motion("gg"), (0, 0));
    assert!(screen.render(120).1.join("").contains("First"));
    screen.keys("G");
    screen.render(120);
    assert_eq!(
        screen.app.view_anchor(screen.app.panel(), run.session),
        None
    );
    assert!(screen.render(120).1.join("").contains("Second"));
}

#[test]
fn block_motion_reveals_a_prompt_when_only_its_padding_is_visible() {
    let mut screen = Screen::new();
    let run = screen.start("First");
    screen.confirm(run);
    for change in [
        Change::Final {
            item: "answer".into(),
            text: ["line"; 7].join("\n"),
        },
        Change::Finished(Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    screen.start("Second");
    screen.keys("gg");
    screen.keys("}");
    assert!(!screen.render(120).1.join("").contains("› Second"));
    screen.keys("}");
    let lines = screen.render(120).1;
    assert!(lines.join("").contains("› Second"), "{lines:?}");
}

#[test]
fn lua_can_restyle_the_same_terminal_without_replacing_the_editor() {
    let mut screen = Screen::new();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/theme.lua");
    screen.runtime = Source::Explicit(example).load().unwrap().runtime;
    screen.lua("naive.g.hide_sidebar = true");
    screen.app.default_backend = "codex".into();
    screen.app.open("/work".into());
    let run = screen.start("Check this");
    screen.confirm(run);
    for change in [
        Change::Final {
            item: "reply".into(),
            text: "```rust\nfn example() {}\n```".into(),
        },
        Change::Finished(Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    screen.app.dispatch(Command::SetDraft {
        session: run.session,
        text: "next".into(),
    });
    screen.app.dispatch(Command::Insert);
    let mut terminal = Terminal::new(TestBackend::new(40, 16)).unwrap();
    terminal
        .draw(|frame| {
            render(
                frame,
                &mut screen.app,
                &mut Editors::default(),
                Options::default(),
                &mut screen.runtime,
                &mut Default::default(),
                &Default::default(),
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let line = |y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    assert_eq!(line(0).trim_end(), "  You  Check this");
    assert_eq!(line(2).trim(), "fn example() {}");
    let keyword = &buffer[(3, 2)];
    assert_eq!(keyword.fg, Color::Rgb(121, 227, 219));
    assert_eq!(keyword.bg, Color::Rgb(22, 38, 41));
    assert!(keyword.modifier.contains(ratatui::style::Modifier::BOLD));
    assert_eq!(buffer[(0, 13)].bg, Color::Rgb(36, 53, 55));
    assert_eq!(line(14).trim_end(), " Codex");
    assert_eq!(line(13).trim_end(), " next");
    let cursor = terminal.get_cursor_position().unwrap();
    assert_eq!((cursor.x, cursor.y), (5, 13));
}

#[test]
fn streaming_replies_have_one_gap_after_the_prompt_and_no_speaker_labels() {
    let mut screen = Screen::without_sidebar();
    let run = screen.start("First line\nsecond line");
    screen.confirm(run);
    for (delta, reply) in [("He", "He"), ("llo", "Hello")] {
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::turn(
                run,
                Change::Delta {
                    item: "reply".into(),
                    text: delta.into(),
                },
            )),
        );
        let (_, lines) = screen.render(60);
        let visible: Vec<_> = lines[..6].iter().map(|s| s.trim_end()).collect();
        assert_eq!(
            visible,
            [
                "",
                "  › First line",
                "    second line",
                "",
                "",
                &format!("  {reply}")
            ]
        );
    }
}

#[test]
fn a_single_gap_separates_replies_from_consecutive_tools() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let mut screen = Screen::without_sidebar();
    let run = screen.start("Inspect");
    let read = |name: &str| {
        Change::Item(ItemSnapshot {
            id: name.into(),
            info: ItemInfo {
                kind: "command".into(),
                status: ItemStatus::Completed,
                title: format!("Read {name}"),
                data: serde_json::json!({}).into(),
            },
            text: None,
        })
    };
    for change in [
        Change::Final {
            item: "intro".into(),
            text: "Checking both files.".into(),
        },
        read("alpha"),
        read("beta"),
        Change::Final {
            item: "reply".into(),
            text: "Both match.".into(),
        },
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
        screen.render(60);
    }
    let (_, lines) = screen.render(60);
    let rows: Vec<_> = lines[4..10].iter().map(|s| s.trim()).collect();
    assert_eq!(
        rows,
        [
            "Checking both files.",
            "",
            "▸ Read alpha",
            "▸ Read beta",
            "",
            "Both match."
        ]
    );
}

#[test]
fn a_full_conversation_leaves_a_gap_above_the_quiet_composer() {
    let mut screen = Screen::without_sidebar();
    let run = screen.start("Inspect the output");
    for change in [
        Change::Final {
            item: "reply".into(),
            text: "line\n".repeat(40) + "Last line",
        },
        Change::Finished(Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    screen.app.dispatch(Command::Insert);
    let (hits, lines) = screen.render(60);
    let (_, area) = hits
        .panels
        .iter()
        .find(|(id, _)| *id == screen.app.panels.prompt())
        .unwrap();
    let gap = usize::from(area.y);
    assert_eq!(lines[gap - 1].trim(), "Last line");
    assert!(lines[gap].trim().is_empty());
    assert_eq!(
        lines[usize::from(area.bottom() - 2)].trim(),
        "Inspect the output"
    );
    assert_eq!(lines[usize::from(area.bottom() - 1)].trim(), "Agent");
}

#[test]
fn wheel_and_stream_target_distinct_windows_after_resizing() {
    let mut screen = Screen::new();
    let run = screen.start("Inspect the output");
    let delta = |text| {
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Delta {
                item: "answer".into(),
                text,
            },
        ))
    };
    screen.runtime.update(
        &mut screen.app,
        delta((0..40).map(|n| format!("line {n:02}\n")).collect()),
    );
    screen.keys("<C-w>v");
    let (hits, lines) = screen.render(120);
    assert_eq!(lines.join("").matches("line 39").count(), 2);
    let left = hits.panels[1].0;
    let right = screen.app.panel();
    assert_ne!(left, right);
    let control = |ch| Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
    screen.event(&hits, control('j'));
    assert_eq!(screen.app.panel(), screen.app.panels.prompt());
    screen.event(&hits, control('k'));
    assert_eq!(screen.app.panel(), right);
    let wheel = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: hits.panels[1].1.x + 5,
        row: 6,
        modifiers: KeyModifiers::NONE,
    });
    screen.event(&hits, wheel);
    screen.render(120);
    let anchored = screen.app.view_anchor(left, run.session).unwrap();
    assert_eq!(screen.app.panel(), right);
    assert_eq!(screen.app.view_anchor(right, run.session), None);
    let (_, lines) = screen.render(120);
    let first = lines[3].split("line ").nth(1).unwrap()[..2].to_string();
    screen.keys("<C-w>+");
    screen
        .runtime
        .update(&mut screen.app, delta("new content\nfinal line".into()));
    let (hits, lines) = screen.render(107);
    assert!(lines[3].contains(&format!("line {first}")));
    assert_eq!(lines.join("").matches("final line").count(), 1);
    assert_eq!(screen.app.view_anchor(left, run.session), Some(anchored));
    assert_eq!(screen.app.current().unwrap().turns.len(), 1);
    screen.event(
        &hits,
        Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL)),
    );
    assert_eq!(screen.app.panel(), left);
    screen.keys("G");
    screen.render(120);
    assert!(screen.app.view_anchor(left, run.session).is_none());
    assert_eq!(
        screen.render(120).1.join("").matches("final line").count(),
        2
    );
}

async fn scrolling_tui(height: u16) -> (App, Runtime, Tui, impl Fn(Event)) {
    let mut app = App::default();
    app.open("/app".into());
    let session = app.current().unwrap().id;
    let text = (0..200).map(|n| format!("line {n}\n")).collect();
    app.dispatch(Command::SetDraft { session, text });
    app.dispatch(Command::Submit);
    app.dispatch(Command::Normal);
    let source = naive_runtime::config::Source::Bundled;
    let config = source.load().unwrap();
    app.keymap = config.keymap;
    let mut runtime = config.runtime;
    let (inputs, rx) = tokio::sync::mpsc::channel(64);
    let mut tui = Tui::new(rx);
    let (close, _closed) = tokio::sync::oneshot::channel();
    let view = View {
        size: ratatui::layout::Size::new(80, height),
        cell: None,
        directory: "/".into(),
        notice: None,
        clipboard: tokio::sync::mpsc::channel(1).0,
        close,
    };
    inputs.try_send(Input::Attach(1, view)).ok().unwrap();
    assert!(tui.next_command(&mut app).await.is_none());
    tui.draw(&mut app, &mut runtime);
    let send = move |event| inputs.try_send(Input::Event(1, event)).ok().unwrap();
    (app, runtime, tui, send)
}

#[tokio::test]
async fn spinner_wakes_a_silent_turn_and_stops_when_it_finishes() {
    use tokio::time::{Duration, timeout};
    let (mut app, mut runtime, mut tui, _send) = scrolling_tui(24).await;
    let run = app.current().unwrap().active_turn().unwrap().id;
    assert!(tui.hits().redraw_at.is_some());
    assert_eq!(
        timeout(Duration::from_secs(1), tui.next_command(&mut app))
            .await
            .unwrap(),
        None
    );
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().redraw_at.is_some());
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed))),
    );
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().redraw_at.is_none());
}

#[tokio::test]
async fn spinner_keeps_redrawing_behind_an_open_dialog() {
    use tokio::time::{Duration, timeout};
    let (mut app, mut runtime, mut tui, send) = scrolling_tui(24).await;
    let run = app.current().unwrap().active_turn().unwrap().id;
    send(Event::Key(KeyEvent::new(
        KeyCode::Char(':'),
        KeyModifiers::NONE,
    )));
    let command = tui.next_command(&mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(command));
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().dialog.is_some());
    assert!(tui.hits().targets.is_empty());
    assert!(tui.hits().panels.is_empty());
    assert!(tui.hits().redraw_at.is_some());
    assert_eq!(
        timeout(Duration::from_secs(1), tui.next_command(&mut app))
            .await
            .unwrap(),
        None
    );
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().dialog.is_some());
    assert!(tui.hits().redraw_at.is_some());
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed))),
    );
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().dialog.is_some());
    assert!(tui.hits().redraw_at.is_none());
}

#[test]
fn enter_moves_the_prompt_to_the_transcript_before_confirmation() {
    let mut screen = Screen::without_sidebar();
    let session = screen.app.current().unwrap().id;
    screen.app.dispatch(Command::Insert);
    screen.app.dispatch(Command::SetDraft {
        session,
        text: "Inspect".into(),
    });
    let (hits, _) = screen.render(60);
    let enter = Event::Key(KeyEvent::from(KeyCode::Enter));
    let cmd = input::command(&screen.app, &hits, &mut PendingKeys::default(), &enter).unwrap();
    let update = screen.runtime.update(&mut screen.app, Msg::Command(cmd));
    assert!(update.redraw);
    let [Effect::Agent(Action::Submit(submission))]: [Effect; 1] =
        update.effects.try_into().unwrap()
    else {
        panic!()
    };
    let run = submission.run;
    let (_, lines) = screen.render(60);
    let prompt = lines
        .iter()
        .position(|row| row.contains("Inspect"))
        .unwrap();
    assert!(lines[prompt + 1].trim().is_empty(), "{lines:?}");
    let activity = lines
        .iter()
        .position(|row| row.contains("interrupt"))
        .unwrap();
    assert!(lines[activity].contains("Sending…"), "{lines:?}");
    assert_eq!(lines.join("").matches("Inspect").count(), 1);
    assert!(screen.app.current().unwrap().draft.is_empty());
    assert_eq!(screen.app.saved_state().sessions[0].draft, "Inspect");

    let event = |change| Msg::Agent(AgentEvent::turn(run, change));
    screen.confirm(run);
    let (_, lines) = screen.render(60);
    assert!(!lines.join("").contains("Sending…"));
    assert!(screen.app.saved_state().sessions[0].draft.is_empty());

    screen.app.update(Msg::BackendCapabilities(
        "codex".into(),
        naive_client::Capabilities {
            history: true,
            interrupt: true,
            steer: true,
            respond: true,
        },
    ));
    screen.app.dispatch(Command::SetDraft {
        session,
        text: "Check tests".into(),
    });
    assert!(matches!(
        screen.app.dispatch(Command::SubmitDraft(session)),
        Effect::Agent(Action::Steer { .. })
    ));
    let (_, lines) = screen.render(60);
    let follow = lines
        .iter()
        .position(|row| row.contains("Check tests"))
        .unwrap();
    assert!(lines[follow + 1].trim().is_empty());
    assert!(lines[activity].contains("Sending…"), "{lines:?}");
    screen.runtime.update(
        &mut screen.app,
        event(Change::Steered(Err("Rejected".into()))),
    );
    let (_, lines) = screen.render(60);
    assert!(!lines.join("").contains("Sending…"));
    assert!(lines[follow + 1].contains("Send failed"), "{lines:?}");
    assert_eq!(screen.app.current().unwrap().draft, "Check tests");

    assert!(matches!(
        screen.app.dispatch(Command::SubmitDraft(session)),
        Effect::Agent(Action::Steer { .. })
    ));
    let (_, lines) = screen.render(60);
    assert!(lines[activity].contains("Sending…"));
    screen
        .runtime
        .update(&mut screen.app, event(Change::Steered(Ok(()))));
    let (_, lines) = screen.render(60);
    assert!(!lines.join("").contains("Sending…"));
}

#[test]
fn projections_can_mix_preformatted_spans_with_wrapped_text() {
    let mut screen = projected_screen(
        r#"
        naive.g.hide_sidebar = true
        local ui = naive.ui
        naive.transcript.render = function(turn)
          return {
            ui.item(turn.prompt),
            ui.text({
              { ui.span("Tests ", "muted"), ui.span("passed", "accent", true) },
              string.rep("x", 100) .. "clipped",
            }, { key = "results" }),
            ui.text("Next step", { key = "next" }),
          }
        end
        "#,
    );
    let run = screen.start("Review");
    screen.confirm(run);
    for width in [60, 28] {
        let (_, rows) = screen.render(width);
        let i = rows
            .iter()
            .position(|row| row.trim() == "Tests passed")
            .unwrap();
        assert!(rows[i + 1].trim().starts_with("xxxx"));
        assert_eq!(rows[i + 2].trim(), "Next step");
        assert!(!rows.join("").contains("clipped"));
    }
}

#[test]
fn progress_reaches_the_activity_row_and_custom_projection_without_persisting() {
    let mut screen = projected_screen(
        r#"
        naive.g.hide_sidebar = true
        local ui = naive.ui
        naive.transcript.progress.sending = nil
        naive.transcript.progress.indexing = { ui.span("Building index", "info") }
        naive.transcript.render = function(turn)
          local blocks = { ui.item(turn.prompt) }
          if turn.progress then
            blocks[#blocks + 1] = ui.text("Phase: " .. turn.progress, { key = "phase" })
          end
          return blocks
        end
        "#,
    );
    let run = screen.start("Inspect");
    let text = screen.render(60).1.join("\n");
    assert!(
        text.contains("Phase: sending") && !text.contains("Sending…"),
        "{text}"
    );
    let indexing = || Msg::Agent(AgentEvent::turn(run, Change::Progress("indexing".into())));
    let update = screen.runtime.update(&mut screen.app, indexing());
    assert!(update.redraw && !update.persist);
    assert_eq!(screen.app.saved_state().sessions[0].draft, "Inspect");
    let (_, lines) = screen.render(60);
    assert!(lines.iter().any(|row| row.trim() == "› Inspect"));
    assert!(lines.iter().any(|row| row.trim() == "Phase: indexing"));
    let row = lines.iter().find(|row| row.contains("interrupt")).unwrap();
    assert!(
        row.chars()
            .skip(4)
            .collect::<String>()
            .starts_with("Building index"),
        "{row}"
    );
    assert_eq!(lines.join("").matches("Building index").count(), 1);
    screen.confirm(run);
    screen.runtime.update(&mut screen.app, indexing());
    let text = screen.render(60).1.join("\n");
    assert!(
        !text.contains("Phase:") && !text.contains("Building index"),
        "{text}"
    );
}

#[test]
fn activity_has_one_blank_row_above_it_when_history_fills_the_window() {
    let mut screen = Screen::without_sidebar();
    let run = screen.start("Inspect");
    screen.confirm(run);
    for i in 0..20 {
        add_call(&mut screen, run, &i.to_string());
    }
    let (_, lines) = screen.render(60);
    let activity = lines
        .iter()
        .position(|row| row.contains("interrupt"))
        .unwrap();
    assert!(lines[activity - 1].trim().is_empty(), "{lines:?}");
    assert!(lines[activity - 2].contains("Read 19"), "{lines:?}");
}

#[test]
fn broken_layout_keeps_the_latest_turn_visible_and_interruptible() {
    let mut screen = Screen::new();
    let run = screen.start("Inspect the workspace");
    screen.confirm(run);
    say(&mut screen, run, "Partial reply".into());
    screen.lua("saved = naive.ui.root(); naive.ui.root(function() error('boom') end)");
    let (hits, lines) = screen.render(80);
    let text = lines.join("\n");
    assert!(text.contains("Inspect the workspace"), "{text}");
    assert!(text.contains("Partial reply"), "{text}");
    assert!(
        text.contains("Running") && text.contains("Ctrl-a x interrupt"),
        "{text}"
    );
    assert_eq!(hits.interrupt, Some(Command::Interrupt(run)));
    assert!(hits.redraw_at.is_some());
    screen.app.keymap.prefix = Some('z');
    assert!(screen.render(80).1.join("").contains("Ctrl-z x interrupt"));
    screen.app.keymap.prefix = Some('a');
    say(
        &mut screen,
        run,
        format!("\n{}Latest line", "more\n".repeat(40)),
    );
    let text = screen.render(60).1.join("\n");
    assert!(
        text.contains("Latest line") && text.contains("interrupt"),
        "{text}"
    );
    screen.app.update(Msg::BackendCapabilities(
        "codex".into(),
        naive_client::Capabilities {
            history: true,
            interrupt: false,
            steer: false,
            respond: false,
        },
    ));
    let (hits, lines) = screen.render(60);
    assert_eq!(hits.interrupt, None);
    let text = lines.join("");
    assert!(
        text.contains("Running") && !text.contains("Ctrl-a x interrupt"),
        "{text}"
    );
    screen.change(run, Change::Finished(Outcome::Completed));
    let (hits, lines) = screen.render(60);
    assert_eq!(hits.interrupt, None);
    assert!(hits.redraw_at.is_none());
    assert!(!lines.join("").contains("Ctrl-a x interrupt"));
    screen.lua("naive.ui.root(saved)");
    assert!(screen.render(80).1.join("").contains("Latest line"));
}

#[tokio::test]
async fn broken_layout_still_routes_the_interrupt_chord() {
    let (mut app, mut runtime, mut tui, send) = scrolling_tui(14).await;
    let run = app.interrupt_target().unwrap();
    runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            "naive.ui.root(function() error('boom') end)",
        )
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    send(Event::Key(KeyEvent::new(
        KeyCode::Char('a'),
        KeyModifiers::CONTROL,
    )));
    send(Event::Key(KeyCode::Char('x').into()));
    let command = tui.next_command(&mut app).await.unwrap();
    let update = runtime.update(&mut app, Msg::Command(command));
    assert_eq!(update.effects, [Effect::Agent(Action::Interrupt(run))]);
}

#[test]
fn document_up_binding_uses_local_k_while_arrow_moves_one_row() {
    let mut screen = Screen::new();
    screen.lua(
        r#"
        local ui = naive.ui
        local owner = naive.resources.create { render = function() end }
        local buffer = naive.buffers.get_or_create(owner, "keys")
        buffer:replace { { id = "one", lines = { { id = "a", text = "one" }, { id = "b", text = "two" } } } }
        calls = 0
        naive.keymap.set("n", "k", function() calls = calls + 1 end, { buffer = buffer })
        ui.root(function() return ui.document { key = "keys", buffer = buffer } end)
    "#,
    );
    let hits = screen.render(80).0;
    screen.event(&hits, Event::Key(KeyCode::Down.into()));
    assert_eq!(cursor_row(&mut screen.runtime, &mut screen.app, 18), 1);
    let hits = screen.render(80).0;
    screen.lua("naive.panels.scroll('up')");
    assert_eq!(screen.lua("=calls").trim(), "1");
    let _ = hits;
    let hits = screen.render(80).0;
    screen.event(&hits, Event::Key(KeyCode::Up.into()));
    screen.render(80);
    assert_eq!(screen.lua("=calls").trim(), "1");
    assert_eq!(cursor_row(&mut screen.runtime, &mut screen.app, 18), 0);
}

#[test]
fn spinner_shares_the_interrupt_row_and_keeps_the_draft_clear() {
    let mut screen = Screen::without_sidebar();
    let run = screen.start("Inspect");
    let (_, lines) = screen.render(24);
    assert!(lines.join("").contains("Sending…"));
    screen.confirm(run);
    for width in [24, 60] {
        let (hits, lines) = screen.render(width);
        let label = if width < 40 { "stop" } else { "interrupt" };
        let y = lines.iter().position(|row| row.contains(label)).unwrap();
        let row = &lines[y];
        let (target, _) = hits
            .targets
            .iter()
            .find(|(rect, cmd)| usize::from(rect.y) == y && matches!(cmd, Command::Activate(..)))
            .unwrap();
        assert_eq!(hits.interrupt, Some(Command::Interrupt(run)));
        let prefix: String = row.chars().take(usize::from(target.x)).collect();
        assert_eq!(prefix.trim().chars().count(), 1);
        assert!(prefix.ends_with(' '));
        assert!(row.trim_end().ends_with(label), "{row}");
        assert!(!lines.join("").contains("working"));
    }
}

#[test]
fn input_footer_spans_run_their_action_and_leave_the_rest_for_editing() {
    let mut screen = projected_screen(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.column { require("naive.components.transcript")(ctx), ui.input {
            key = "draft", buffer = ctx.draft, vim = true, height = 2, on_submit = function() end,
            footer = function()
              return {
                left = { { text = "ab", on_click = function() naive.notify("left " .. ctx.width) end } },
                right = {
                  { text = "long long long ", on_click = function() naive.notify("long " .. ctx.width) end },
                  { text = "plain " },
                  { text = "界", on_click = function() naive.notify("wide " .. ctx.width) end },
                },
              }
            end,
          }, require("naive.components.statusline")(ctx) }
        end)
    "#,
    );
    for (width, cases) in [
        (40, [(1, "left"), (17, "long"), (31, "long"), (39, "wide")]),
        (24, [(1, "left"), (2, "long"), (15, "long"), (22, "wide")]),
    ] {
        let (hits, lines) = screen.render(width);
        assert!(lines.last().unwrap().starts_with(" NORMAL "), "{lines:?}");
        let y = lines.len() as u16 - 2;
        let at = |x| {
            hits.targets
                .iter()
                .find(|(rect, _)| rect.contains((x, y).into()))
                .map(|(_, cmd)| cmd.clone())
        };
        assert!(matches!(at(width - 4), Some(Command::EditField(_))));
        for (x, notice) in cases {
            screen.event(
                &hits,
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                }),
            );
            let text = super::view::passive_text(&mut screen.runtime, &mut screen.app);
            assert!(text.contains(&format!("{notice} {width}")), "{x}: {text}");
        }
    }
}

#[test]
fn footer_click_targets_the_displayed_turn_even_after_a_new_submission() {
    let mut screen = projected_screen(
        r#"
        naive.g.hide_sidebar = true
        naive.transcript.footer = function(ctx)
          return { { { text = "Cancel", on_click = ctx.interrupt } } }
        end
    "#,
    );
    let run = screen.start("First");
    screen.confirm(run);
    let (hits, lines) = screen.render(60);
    let row = lines.iter().position(|row| row.trim() == "Cancel").unwrap();
    let event = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    });
    let click = input::command(&screen.app, &hits, &mut PendingKeys::default(), &event).unwrap();
    let update = screen
        .runtime
        .update(&mut screen.app, Msg::Command(click.clone()));
    assert_eq!(update.effects, [Effect::Agent(Action::Interrupt(run))]);
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Finished(Outcome::Interrupted),
        )),
    );
    screen.start("Second");
    let update = screen.runtime.update(&mut screen.app, Msg::Command(click));
    assert!(update.effects.is_empty());
}

#[test]
fn hiding_the_footer_keeps_the_interrupt_binding() {
    let mut screen = projected_screen(r#"require("naive.defaults").setup { activity = false }"#);
    let run = screen.start("Inspect");
    let (hits, lines) = screen.render(60);
    assert!(!lines.join("").contains("interrupt"));
    assert!(hits.redraw_at.is_none());
    assert_eq!(hits.interrupt, Some(Command::Interrupt(run)));
}

#[test]
fn narrow_splits_keep_the_spinner_and_stop_action_while_sending() {
    let mut screen = Screen::without_sidebar();
    screen.start("Inspect");
    screen.keys("<C-w>v");
    let (hits, lines) = screen.render(36);
    for start in [0, 18] {
        assert!(
            lines.iter().any(|row| row
                .chars()
                .skip(start)
                .take(18)
                .collect::<String>()
                .contains("stop")),
            "{lines:?}"
        );
    }
    assert!(!lines.join("").contains("Sending…"));
    assert!(hits.redraw_at.is_some());
}

#[tokio::test]
async fn transcript_scroll_moves_a_half_page_per_keypress() {
    for height in [14, 24, 50] {
        let (mut app, mut runtime, mut tui, send) = scrolling_tui(height).await;
        let start = cursor_row(&mut runtime, &mut app, height);
        let page = tui
            .hits()
            .scrolls
            .iter()
            .find(|(id, _)| *id == app.panel())
            .unwrap()
            .1
            .area
            .height;
        let rows = usize::from(page / 2).max(1);
        let mut offsets = Vec::new();
        for key in ['u', 'u', 'd', 'd'] {
            send(Event::Key(KeyEvent::new(
                KeyCode::Char(key),
                KeyModifiers::CONTROL,
            )));
            let cmd = tui.next_command(&mut app).await.unwrap();
            runtime.update(&mut app, Msg::Command(cmd));
            tui.draw(&mut app, &mut runtime);
            offsets.push(cursor_row(&mut runtime, &mut app, height));
        }
        assert_eq!(
            offsets,
            [start - rows, start - 2 * rows, start - rows, start]
        );
    }
}

#[tokio::test]
async fn waiting_wheel_steps_share_one_frame_and_stop_at_other_input() {
    use futures_util::FutureExt;

    let (mut app, mut runtime, mut tui, send) = scrolling_tui(24).await;
    let session = app.current().unwrap().id;
    let wheel = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 60,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    let mut next = |app: &mut App| {
        let command = tui.next_command(app).now_or_never().flatten();
        if let Some(command) = command.clone() {
            runtime.update(app, Msg::Command(command));
        }
        tui.draw(app, &mut runtime);
        command
    };
    let history = app.panel();
    let top = |app: &App| byte(app.view_anchor(history, session).unwrap());

    for _ in 0..4 {
        send(wheel.clone());
        next(&mut app);
    }
    let expected = top(&app);
    send(Event::Key(KeyCode::Char('G').into()));
    next(&mut app);
    for _ in 0..4 {
        send(wheel.clone());
    }
    send(Event::Key(KeyCode::Char('i').into()));
    next(&mut app);
    assert_eq!(top(&app), expected);
    assert!(matches!(next(&mut app), Some(Command::ReaderAction(..))));
    assert_eq!(app.mode(), Mode::Insert);

    send(Event::Key(KeyCode::Esc.into()));
    next(&mut app);
    for _ in 0..40 {
        send(wheel.clone());
    }
    let before = top(&app);
    next(&mut app);
    let page = top(&app);
    assert!(page < before && before - page <= 24 * "line 100\n".len());
    next(&mut app);
    assert!(top(&app) < page);
}

#[test]
fn turn_cursor_and_selection_stay_with_the_window() {
    let mut screen = Screen::new();
    for prompt in ["first", "second", "third"] {
        let run = screen.start(prompt);
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed))),
        );
    }
    screen.render(120);
    let left = screen.app.panel();
    screen.keys("[t");
    screen.keys("V");
    screen.keys("[t");
    let (_, lines) = screen.render(120);
    assert!(lines.last().unwrap().contains("V-LINE"));
    assert!(lines.last().unwrap().contains("turns 1–2"), "{lines:?}");
    assert!(!lines[0].contains("Transcript"));
    screen.lua("naive.windows.split('right')");
    let (_, lines) = screen.render(120);
    let right = screen.app.panel();
    assert_ne!(left, right);
    assert!(lines.join("").contains("turns 1–2"), "{lines:?}");
    assert!(lines.last().unwrap().contains("NORMAL"));
    screen.lua(&format!("local s=naive.ui.document_state('@window:{}:naive.history'); assert(s.anchor and s.anchor.item~=s.cursor.item)",left.get()));
    screen.lua(&format!(
        "local s=assert(naive.ui.document_state('@window:{}:naive.history')); assert(not s.anchor)",
        right.get()
    ));
    screen.keys("<C-w>c");
    let (hits, _) = screen.render(120);
    assert_eq!(screen.app.panel(), left);
    screen.event(&hits, Event::Key(KeyEvent::from(KeyCode::Esc)));
    screen.render(120);
    screen.lua(&format!(
        "local s=assert(naive.ui.document_state('@window:{}:naive.history')); assert(not s.anchor)",
        left.get()
    ));
}

#[test]
fn terminal_capture_translates_mouse_coordinates_and_preserves_agent_updates() {
    use naive_client::{TerminalSpec, TerminalSplit};
    let mut screen = Screen::new();
    let run = screen.start("Read this");
    screen.render(120);
    let transcript = screen.app.panel();
    let split = TerminalSplit {
        target: transcript,
        side_by_side: true,
    };
    screen
        .app
        .show_terminal(
            TerminalSpec {
                host: None,
                cwd: "/other/checkout".into(),
                argv: vec![],
            },
            naive_client::TerminalPlacement::Split(split),
        )
        .unwrap();
    let terminal = screen.app.panel();
    let update = screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Delta {
                item: "answer".into(),
                text: "still streaming".into(),
            },
        )),
    );
    assert!(update.redraw);
    let (hits, lines) = screen.render(120);
    assert!(lines.join("").contains("still streaming"));
    assert!(lines.last().unwrap().contains("/other/checkout"));
    let rect = hits
        .panels
        .iter()
        .find(|(id, _)| *id == terminal)
        .unwrap()
        .1;
    let click = |x, y| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        })
    };
    let naive_client::ResourceId::Terminal(source) = screen.app.terminals()[0].resource else {
        panic!()
    };
    assert!(hits.controls_window(&screen.app, source));
    assert!(!hits.controls_window(&screen.app, source + 1));
    assert!(!Hits::default().controls_window(&screen.app, source));
    let mut inside = click(rect.x + 3, rect.y + 4);
    assert_eq!(
        hits.terminal_event(&screen.app, &mut inside, &mut None),
        Some(terminal)
    );
    assert_eq!(inside, click(3, 4));
    let mut outside = click(rect.x - 1, rect.y + 3);
    assert_eq!(
        hits.terminal_event(&screen.app, &mut outside, &mut None),
        None
    );
    assert_eq!(outside, click(rect.x - 1, rect.y + 3));
    let mut key = Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
    assert_eq!(
        hits.terminal_event(&screen.app, &mut key, &mut None),
        Some(terminal)
    );
    screen.app.dispatch(Command::Normal);
    assert!(!hits.controls_window(&screen.app, source));
    assert_eq!(hits.terminal_event(&screen.app, &mut key, &mut None), None);
    screen.event(&hits, key);
    assert_eq!(screen.app.panel(), transcript);
    screen.event(
        &hits,
        Event::Key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL)),
    );
    assert_eq!(screen.app.panel(), terminal);
    assert!(hits.controls_window(&screen.app, source));
    screen.app.dispatch(Command::ToggleTerminal);
    assert!(hits.controls_window(&screen.app, source));
    screen.app.dispatch(Command::FocusPanel(transcript));
    screen.event(&hits, click(rect.x + 2, rect.y + 3));
    assert_eq!(screen.app.panel(), terminal);
    assert_eq!(screen.app.mode(), Mode::Terminal);
    screen.app.dispatch(Command::Normal);
    screen.keys("i");
    assert_eq!(screen.app.mode(), Mode::Terminal);
    assert_eq!(screen.app.panel(), terminal);
}

#[test]
fn lua_requests_share_one_list_across_splits_and_target_the_displayed_action() {
    use naive_client::{Request, RequestAction};
    for input in ["key", "click", "enter"] {
        let mut screen = Screen::new();
        let run = screen.start("Review");
        screen.keys("<C-w>v");
        let request = Request {
            data: Default::default(),
            id: "check".into(),
            kind: "review".into(),
            title: "Review".into(),
            description: "Inspect changes".into(),
            actions: vec![
                RequestAction {
                    id: "inspect".into(),
                    detail: None,
                    label: "Inspect".into(),
                },
                RequestAction {
                    id: "decline".into(),
                    detail: None,
                    label: "Decline".into(),
                },
            ],
            responding: false,
        };
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::turn(run, Change::Requested(request))),
        );
        let (hits, lines) = screen.render(120);
        assert!(hits.redraw_at.is_none());
        let text = lines.join("");
        assert_eq!(text.matches("Review · Inspect changes").count(), 1);
        assert_eq!(text.matches("n Decline").count(), 1);
        let &(id, area) = hits
            .panels
            .iter()
            .find(|(id, _)| screen.app.panels.get(*id).unwrap().title == "Requests")
            .unwrap();
        let (event, expected) = match input {
            "key" => {
                screen
                    .runtime
                    .update(&mut screen.app, Msg::Command(Command::FocusPanel(id)));
                (Event::Key(KeyEvent::from(KeyCode::Char('n'))), "decline")
            }
            "click" => (
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: area.x + 1,
                    row: area.y,
                    modifiers: KeyModifiers::NONE,
                }),
                "inspect",
            ),
            _ => {
                screen
                    .runtime
                    .update(&mut screen.app, Msg::Command(Command::FocusPanel(id)));
                (Event::Key(KeyEvent::from(KeyCode::Enter)), "inspect")
            }
        };
        let cmd = input::command(&screen.app, &hits, &mut PendingKeys::default(), &event).unwrap();
        let [Effect::Agent(Action::Respond(reply))]: [Effect; 1] = screen
            .runtime
            .update(&mut screen.app, Msg::Command(cmd))
            .effects
            .try_into()
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(reply.run, run);
        assert_eq!(reply.request, "check");
        assert_eq!(reply.action, expected);
        assert!(screen.render(120).1.join("").contains("Responding"));
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::turn(run, Change::Resolved("check".into()))),
        );
        let (hits, lines) = screen.render(120);
        assert!(hits.redraw_at.is_some());
        assert!(!lines.join("").contains("Inspect changes"));
    }
}

#[test]
fn floating_picker_keeps_streaming_splits_and_the_original_focus() {
    let mut screen = Screen::new();
    let run = screen.start("Test the dialog");
    screen.keys("<C-w>v");
    let (base, _) = screen.render(190);
    let focused = screen.app.panel();
    let saved = screen.app.saved_state();
    screen.lua(
        r#"naive.ui.select({"Item 1", "Item 2", "Item 3"},
        {prompt = "Choose project", action = "create"},
        function(item) naive.notify("chose " .. tostring(item)) end)"#,
    );
    let update = screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Delta {
                item: "answer".into(),
                text: format!("{}Visible stream", "streaming\n".repeat(8)),
            },
        )),
    );
    assert!(update.redraw);
    let (hits, lines) = screen.render(190);
    let dialog = hits.dialog.as_ref().unwrap().area;
    assert!(dialog.x > 0 && dialog.y > 0 && dialog.right() < 190 && dialog.bottom() < 18);
    assert!(lines.last().unwrap().contains("/project"));
    let text = lines.join("\n");
    assert!(text.contains("Visible stream"), "{text}");
    assert_eq!(text.matches("Item").count(), 3);
    assert!(text.contains("Test the dialog"));
    assert!(hits.panels.is_empty() && hits.interrupt.is_none());
    assert!(hits.redraw_at.is_some());
    let click = |column, row| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    for (event, open) in [
        (click(dialog.x + 3, dialog.y + 1), true),
        (click(2, 2), false),
    ] {
        super::view::float_event(
            &mut screen.app,
            &mut screen.runtime,
            &mut Editors::default(),
            &mut Default::default(),
            &hits,
            event,
        );
        assert_eq!(screen.app.float().is_some(), open);
    }
    assert!(screen.app.float().is_none());
    assert_eq!(screen.app.panel(), focused);
    assert_eq!(screen.app.saved_state(), saved);
    let (after, lines) = screen.render(190);
    assert_eq!(base.panels, after.panels);
    assert_eq!(lines.join("\n").matches("Visible stream").count(), 2);
}

#[test]
fn thinking_blocks_can_be_selected_before_the_summary_arrives() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let mut screen = Screen::new();
    let run = screen.start("Inspect");
    for text in ["", "Checking the files\nsecond\nlast"] {
        let change = Change::Item(ItemSnapshot {
            id: "thought".into(),
            info: ItemInfo {
                kind: "thinking".into(),
                status: ItemStatus::Running,
                title: "Thinking…".into(),
                data: Default::default(),
            },
            text: Some(text.into()),
        });
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
        screen.keys("gg");
        screen.keys("}");
        assert_eq!(screen.item(), 1);
        screen.keys("za");
        let drawn = screen.render(120).1.join("");
        assert_eq!(
            drawn.contains("Checking the files"),
            !text.is_empty(),
            "{drawn}"
        );
        if !text.is_empty() {
            screen.keys("za");
            let preview = screen.render(120).1.join("");
            assert!(!preview.contains("Checking the files"));
            assert!(preview.contains("second") && preview.contains("last"));
        } else {
            assert!(drawn.contains("· Thinking…"), "{drawn}");
        }
    }
}

#[test]
fn folding_by_keyboard_and_mouse_stays_local_to_the_target_window() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Outcome};
    let mut screen = Screen::new();
    let run = screen.start("Inspect");
    for id in ["alpha", "beta"] {
        let change = Change::Item(ItemSnapshot {
            id: id.into(),
            info: ItemInfo {
                kind: "command".into(),
                status: ItemStatus::Completed,
                title: format!("Read {id}"),
                data: Default::default(),
            },
            text: Some(format!("body-{id}")),
        });
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed))),
    );
    screen.keys("<C-w>v");
    screen.render(120);
    let right = screen.app.panel();
    screen.keys("[i");
    screen.keys("za");
    screen.keys("]i");
    assert_eq!(screen.item(), 2);
    screen.keys("[i");
    assert_eq!(screen.item(), 1);
    let (hits, lines) = screen.render(121);
    let left = hits.panels[1].0;
    assert_ne!(left, right);
    assert_eq!(lines.join("").matches("body-alpha").count(), 1);
    assert!(screen.app.view_anchor(left, run.session).is_none());
    let rect = hits
        .documents
        .iter()
        .find(|(id, r, _)| *id == left && lines[r.y as usize].contains("Read beta"))
        .unwrap()
        .1;
    screen.event(
        &hits,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(screen.app.panel(), left);
    let (_, lines) = screen.render(121);
    assert_eq!(lines.join("").matches("body-alpha").count(), 1);
    assert_eq!(lines.join("").matches("body-beta").count(), 1);
    assert_eq!(screen.item(), 2);
    screen.keys("za");
    let (_, lines) = screen.render(94);
    assert!(!lines.join("").contains("body-beta"), "{lines:?}");
    assert_eq!(lines.join("").matches("body-alpha").count(), 1);
    screen.keys("G");
    screen.render(120);
    assert_eq!(screen.app.view_anchor(left, run.session), None);
}

#[test]
fn expanded_search_shows_grouped_hits_and_collapses_to_one_header() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let mut screen = Screen::without_sidebar();
    let run = screen.start("Find calls");
    let change = Change::Item(ItemSnapshot {
        id: "grep".into(),
        info: ItemInfo {
            kind: "command".into(),
            status: ItemStatus::Completed,
            title: "Search  send in src".into(),
            data: serde_json::json!({
                "actions": [{"type": "search", "query":"send"}],
                "command": "rg -n send src", "duration_ms": 42,
            })
            .into(),
        },
        text: Some("src/lib.rs:4:fn send() {}\nsrc/lib.rs:15:send();\n".into()),
    });
    screen
        .runtime
        .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    screen.keys("gg");
    screen.keys("j");
    screen.keys("za");
    let expanded = screen.render(64).1.join("\n");
    assert!(expanded.contains("▾ Search  rg -n send src"));
    assert_eq!(expanded.matches("src/lib.rs").count(), 1);
    assert!(expanded.contains("│    4  fn send() {}"));
    assert!(expanded.contains("╰   15  send();"));
    screen.keys("za");
    let folded = screen.render(64).1.join("\n");
    assert!(folded.contains("▸ Search  send in src"));
    assert!(folded.contains("42ms"));
    assert!(!folded.contains("src/lib.rs"));
}

fn projected_screen(source: &str) -> Screen {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(&file, source).unwrap();
    let config = Source::Explicit(file).load().unwrap();
    let mut screen = Screen::new();
    screen.runtime = config.runtime;
    screen.app.keymap = config.keymap;
    screen
}

fn add_call(screen: &mut Screen, run: naive_client::RunId, id: &str) {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let change = Change::Item(ItemSnapshot {
        id: id.into(),
        info: ItemInfo {
            kind: "command".into(),
            status: ItemStatus::Completed,
            title: format!("Read {id}"),
            data: Default::default(),
        },
        text: Some(format!("body-{id}")),
    });
    screen
        .runtime
        .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
}

#[test]
fn an_item_composed_by_lua_works_in_every_view_until_its_delivery_fails() {
    use naive_client::{Origin, Outcome};
    let source = "
        naive.transcript.origins.build = function(item, view)
          local ui, blocks = naive.ui, {}
          for name, log in view.text():gmatch('(%w+)=([^;]+)') do
            blocks[#blocks + 1] = ui.fold {
              key = name, summary = 'built ' .. name,
              children = { ui.text(log, { key = name .. ':log', guide = 'accent' }) },
            }
          end
          return blocks
        end
        naive.transcript.origins.broken = function() error('no renderer today') end
    ";
    let send = |screen: &mut Screen, kind: &str, text: &str| {
        let session = screen.app.current().unwrap().id;
        let origin = Origin(serde_json::json!({ "kind": kind }));
        let effect = screen.app.follow_up(session, text.into(), Some(origin));
        let Effect::Agent(Action::Submit(submission)) = effect else {
            panic!("expected a prompt");
        };
        submission.run
    };
    for view in ["full", "compact", "summary", "minimal"] {
        let mut screen = projected_screen(&format!(
            "{source}\nnaive.transcript.render = naive.transcript.views.{view}"
        ));
        let finish = |screen: &mut Screen, run, outcome| {
            let change = Change::Finished(outcome);
            screen
                .runtime
                .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
        };
        let text = |screen: &mut Screen| screen.render(120).1.join("\n");
        let first = screen.start("Ordinary prompt");
        screen.confirm(first);
        finish(&mut screen, first, Outcome::Completed);
        let run = send(&mut screen, "build", "app=one\ntwo;docs=three");
        let folded = text(&mut screen);
        assert!(folded.contains("› Ordinary prompt"), "{folded}");
        assert!(folded.contains("▸ built app") && folded.contains("▸ built docs"));
        assert!(!folded.contains("app=") && !folded.contains("three"));

        screen.keys("G");
        screen.keys("k");
        screen.keys("za");
        let open = text(&mut screen);
        assert!(open.contains(" │ one") && open.contains(" ╰ two"), "{open}");
        assert!(open.contains("▾ built app") && !open.contains("three"));

        finish(&mut screen, run, Outcome::Failed("offline".into()));
        let failed = text(&mut screen);
        assert!(failed.contains("› app=one"), "{failed}");
        assert!(failed.contains("two;docs=three") && failed.contains("Send failed"));

        send(&mut screen, "broken", "Still readable");
        let broken = text(&mut screen);
        assert!(broken.contains("no renderer today"), "{broken}");
        assert!(broken.contains("› Still readable"), "{broken}");
    }
}

#[test]
fn the_previous_tool_can_be_far_above_the_formatted_turns() {
    for view in ["full", "compact"] {
        let mut screen = projected_screen(&format!(
            "naive.transcript.render = naive.transcript.views.{view}"
        ));
        for turn in 0..60 {
            let run = screen.start(&format!("Prompt {turn}"));
            screen.confirm(run);
            if turn == 1 {
                add_call(&mut screen, run, "far");
            }
            let change = Change::Finished(naive_client::Outcome::Completed);
            screen
                .runtime
                .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
        }
        screen.keys("G");
        screen.keys("[i");
        let text = screen.render(120).1.join("\n");
        assert!(text.contains("› Prompt 2 "), "{text}");
        let row = if view == "full" {
            "▸ Read far"
        } else {
            "▸ 1 tool call"
        };
        assert!(text.contains(row), "{text}");
        assert!(!text.contains("Prompt 59"), "{text}");
    }
}

#[test]
fn tools_appear_and_remain_navigable_after_a_queued_prompt() {
    for config in [
        "",
        "naive.transcript.render = naive.transcript.views.compact",
    ] {
        let mut screen = projected_screen(config);
        let mut saved = screen.app.saved_state();
        saved.sessions[0].pending = true;
        saved.sessions[0].draft = "Inspect".into();
        let (mut app, focus) = App::restore(saved);
        app.dispatch(focus);
        let session = app.current().unwrap().id;
        app.dispatch(Command::SubmitDraft(session));
        screen.app = app;
        assert!(screen.app.current().unwrap().queued());
        let queued = screen.render(120).1.join("");
        assert!(queued.contains("Inspect"), "{queued}");

        let Effect::Open(id, path) = screen.app.place(session, "/tree".into(), None).unwrap()
        else {
            panic!("expected checkout resolution")
        };
        let Effect::Agent(Action::Submit(submit)) =
            screen.app.update(Msg::Resolved(id, Ok(path))).effect
        else {
            panic!("expected queued submission")
        };
        screen.confirm(submit.run);
        add_call(&mut screen, submit.run, "alpha");
        assert!(screen.render(120).1.join("").contains("Read alpha"));
        screen.keys("gg");
        screen.keys("]i");
        screen.keys("za");
        if !config.is_empty() {
            screen.keys("j");
            screen.keys("za");
        }
        assert!(screen.render(120).1.join("").contains("body-alpha"));
    }
}

#[test]
fn example_cycles_projections_while_streaming_and_keeps_source_folds() {
    let mut screen = projected_screen(include_str!("../../../../examples/transcript.lua"));
    let run = screen.start("Inspect");
    add_call(&mut screen, run, "alpha");
    assert!(screen.render(120).1.join("").contains("Read alpha"));
    add_call(&mut screen, run, "beta");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("▸ 2 tool calls") && !text.contains("Read alpha"),
        "{text}"
    );
    screen.keys("gg");
    screen.keys("]i");
    screen.keys("za");
    screen.keys("j");
    screen.keys("za");
    add_call(&mut screen, run, "gamma");
    let text = screen.render(96).1.join("");
    assert!(
        text.contains("▾ 3 tool calls") && text.contains("body-alpha"),
        "{text}"
    );
    screen.keys("k");
    screen.keys("za");
    let text = screen.render(120).1.join("");
    assert!(text.contains("▸ 3 tool calls") && !text.contains("body-alpha"));
    screen.keys(" v");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("▸ 3 tool calls") && !text.contains("body-alpha"),
        "{text}"
    );
    screen.keys(" v");
    let text = screen.render(120).1.join("");
    assert!(text.contains("Inspect") && !text.contains("alpha") && !text.contains("tool calls"));
    screen.keys(" v");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("body-alpha") && text.contains("Read beta"),
        "{text}"
    );
    screen.confirm(run);
    screen.keys(" v");
    screen.keys(" v");
    for change in [
        Change::Final {
            item: "answer".into(),
            text: "Inspection complete".into(),
        },
        Change::Finished(naive_client::Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
    }
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("▸ Worked for ") && text.contains(" · 3 tool calls"),
        "{text}"
    );
    assert!(
        text.contains("Inspection complete") && !text.contains("Read alpha"),
        "{text}"
    );
}

#[test]
fn compact_shows_a_pending_diff_until_the_request_is_resolved() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, Request};
    let mut screen = projected_screen("naive.transcript.render = naive.transcript.views.compact");
    let run = screen.start("Inspect");
    let send = |screen: &mut Screen, change| {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
        screen.render(120).1.join("\n")
    };
    let text = send(
        &mut screen,
        Change::Item(ItemSnapshot {
            id: "edit".into(),
            info: ItemInfo {
                kind: "edit".into(),
                status: ItemStatus::Running,
                title: "Edit    a.rs".into(),
                data: Default::default(),
            },
            text: Some("@@ -1 +1 @@\n-before\n+after\n".into()),
        }),
    );
    assert!(
        text.contains("▸ 1 edit") && !text.contains("after"),
        "{text}"
    );
    let text = send(
        &mut screen,
        Change::Requested(Request {
            id: "ask".into(),
            kind: "approval".into(),
            title: "Approval".into(),
            description: String::new(),
            data: serde_json::json!({ "item": "edit" }),
            actions: Vec::new(),
            responding: false,
        }),
    );
    assert!(text.contains("after") && !text.contains("1 edit"), "{text}");
    let text = send(&mut screen, Change::Resolved("ask".into()));
    assert!(
        text.contains("▸ 1 edit") && !text.contains("after"),
        "{text}"
    );
}

#[test]
fn custom_conversations_bind_projection_and_live_actions_to_each_split() {
    let mut screen = projected_screen(
        r#"
        local ui = naive.ui
        local function outline(turn)
          return { ui.text("Summary", {key = "label"}), ui.item(turn.prompt) }
        end
        local function live(turn)
          local _, _, bytes = turn.latest_item("message")
          return { { { text = "Stop " .. (bytes or 0), on_click = turn.interrupt } } }, 100
        end
        require("naive.defaults").setup {
          sidebar = false,
          conversation = function(ctx)
            return ui.column {
              ctx.owns_draft and ctx.activity { render = live } or nil,
              ctx.history { render = not ctx.owns_draft and outline or nil },
              ctx.requests(),
              ctx.composer(),
            }
          end,
        }
        "#,
    );
    let run = screen.start("Inspect");
    screen.confirm(run);
    add_call(&mut screen, run, "alpha");
    screen.keys("<C-w>v");
    let (hits, lines) = screen.render(120);
    let text = lines.join("\n");
    assert!(hits.redraw_at.is_some());
    assert_eq!(text.matches("Summary").count(), 1, "{text}");
    assert_eq!(text.matches("Inspect").count(), 2, "{text}");
    assert_eq!(text.matches("Read alpha").count(), 1, "{text}");
    assert!(!text.contains("interrupt"), "{text}");
    assert!(lines[0].contains("Stop 0"), "{text}");

    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Delta {
                item: "reply".into(),
                text: "sí".into(),
            },
        )),
    );
    let (hits, lines) = screen.render(120);
    let column = lines[0]
        .split_once("Stop 3")
        .map(|(left, _)| left.chars().count())
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert!(column >= 60);
    let event = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: column as u16,
        row: 0,
        modifiers: KeyModifiers::NONE,
    });
    let click = input::command(&screen.app, &hits, &mut PendingKeys::default(), &event).unwrap();
    let update = screen.runtime.update(&mut screen.app, Msg::Command(click));
    assert_eq!(update.effects, [Effect::Agent(Action::Interrupt(run))]);
}

#[test]
fn equal_splits_project_independently_and_reordered_items_keep_their_identity() {
    let mut screen = projected_screen(
        r#"
        local ui = naive.ui
        local calls = 0
        local function custom(turn, view)
          calls = calls + 1
          assert(turn.items[1].text == nil)
          return {
            ui.text("Projection " .. calls, {key = "note"}),
            ui.fold { key = "outer", summary = {ui.span("Outer")}, children = {
              ui.fold { key = "inner", summary = "Inner", children = {
                ui.item(turn.items[2]), ui.item(turn.items[1]),
              }},
            }},
          }
        end
        naive.keymap.set("n", "<leader>v", naive.transcript.invalidate)
        require("naive.defaults").setup {
          sidebar = false,
          transcript = function(ctx)
            if not ctx.session then return nil end
            return ui.row {
              ui.windows {key = "summary", resource = ctx.session.conversation, projection = custom},
              ui.windows {key = "full", resource = ctx.session.conversation},
            }
          end,
        }
    "#,
    );
    let run = screen.start("Inspect");
    add_call(&mut screen, run, "alpha");
    add_call(&mut screen, run, "beta");
    let (hits, lines) = screen.render(120);
    let text = lines.join("");
    assert_eq!(text.matches("Read alpha").count(), 1, "{text}");
    assert_eq!(text.matches("Inspect").count(), 1);
    let rect = hits
        .documents
        .iter()
        .find(|(_, r, _)| r.x < 60 && lines[r.y as usize].contains("Outer"))
        .unwrap()
        .1;
    screen.event(
        &hits,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    screen.keys("j");
    screen.keys("za");
    screen.keys("j");
    screen.keys("za");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("Projection 1") && text.contains("▾ Inner"),
        "{text}"
    );
    assert!(
        text.contains("body-beta") && !text.contains("body-alpha"),
        "{text}"
    );
    assert_eq!(text.matches("Read alpha").count(), 2);
    screen.keys(" v");
    assert!(screen.render(120).1.join("").contains("Projection 2"));
}

#[test]
fn empty_and_invalid_projections_are_local_to_a_turn() {
    let mut screen = projected_screen(
        r#"
        require("naive.defaults").setup { sidebar = false }
        local ui = naive.ui
        naive.transcript.render = function(turn)
          if #turn.items == 0 then return {} end
          if #turn.items == 2 then return ui.item(turn.prompt) end
          if #turn.items == 3 then error("Projection failed") end
          return {ui.item(turn.prompt), ui.item(turn.prompt)}
        end
    "#,
    );
    let run = screen.start("Inspect");
    assert!(!screen.render(120).1.join("").contains("Inspect"));
    add_call(&mut screen, run, "alpha");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("Duplicate transcript") && text.contains("Read alpha"),
        "{text}"
    );
    assert_eq!(text.matches("Inspect").count(), 1);
    add_call(&mut screen, run, "beta");
    assert!(screen.render(120).1.join("").contains("Expected an array"));
    add_call(&mut screen, run, "gamma");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("Projection failed") && text.contains("Read gamma"),
        "{text}"
    );
}

#[test]
fn scrolling_to_a_display_key_survives_expansion_and_updates_to_a_later_turn() {
    let mut screen = projected_screen(
        &[r#"
        local ui = naive.ui
        local finished = 0
        naive.transcript.render = function(turn)
          if turn.index == 1 and turn.status == "done" then
            finished = finished + 1
            return {
              ui.item(turn.prompt),
              ui.fold { key = "history", summary = "History " .. finished,
                        children = { ui.item(turn.items[1]) } },
            }
          end
          return { ui.item(turn.prompt), ui.text(("line\n"):rep(50), {key = "tail"}) }
        end
    "#]
        .join("\n"),
    );
    let run = screen.start("First");
    screen.confirm(run);
    add_call(&mut screen, run, "alpha");
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Finished(naive_client::Outcome::Completed),
        )),
    );
    screen.render(120);
    let later = screen.start("Second");
    screen.keys("gg");
    let panel = screen.app.panel();
    screen.keys("}");
    screen.render(120);
    let top = screen.app.view_anchor(panel, run.session).unwrap();
    assert_eq!(screen.app.saved_state().sessions[0].anchor, Some(top));
    assert!(
        screen
            .lua("=naive.ui.document_state(naive.ui.cursor().list).cursor.item")
            .contains("history")
    );
    let row = |lines: &[String]| {
        lines
            .iter()
            .position(|line| line.contains("History "))
            .unwrap()
    };
    let before = row(&screen.render(120).1);
    screen.keys("za");
    add_call(&mut screen, later, "beta");
    let lines = screen.render(120).1;
    assert_eq!(row(&lines), before);
    assert!(lines[before + 1].contains("Read alpha"));
    assert_eq!(screen.app.view_anchor(panel, run.session), Some(top));
    screen.keys("za");
    let lines = screen.render(120).1;
    assert_eq!(row(&lines), before);
    assert!(!lines.join("").contains("Read alpha"));
}

#[tokio::test]
async fn draft_placeholder_wraps_and_local_insert_keys_leave_the_draft_editable() {
    use futures_util::FutureExt;
    let source = r#"
        require("naive.defaults").setup {
          composer = function(ctx)
            if not ctx.active then return end
            local sample = "A long entry from the history of this conversation"
            return naive.ui.input {
              key = "history", buffer = ctx.draft, vim = true, max_rows = 3,
              placeholder = sample, on_submit = function() end,
              insert_keys = {
                ["<Tab>"] = function(text)
                  naive.sessions.set_draft(ctx.active, text .. sample, { undo = true })
                end,
                ["<Esc>"] = function() naive.notify("dismissed") end,
              },
            }
          end,
        }
    "#;
    let mut screen = projected_screen(source);
    let (_, lines) = screen.render(30);
    assert!(lines.join("").contains("conversation"), "{lines:?}");
    let (mut app, _, mut tui, send) = scrolling_tui(24).await;
    let runtime = &mut screen.runtime;
    tui.draw(&mut app, runtime);
    let panel = app.panels.prompt();
    runtime.update(&mut app, Msg::Command(Command::EditField(panel)));
    tui.draw(&mut app, runtime);
    for key in [KeyCode::Esc, KeyCode::Tab] {
        send(Event::Key(KeyEvent::from(key)));
        let cmd = tui.next_command(&mut app).now_or_never().unwrap().unwrap();
        assert!(matches!(cmd, Command::Input(..)));
        runtime.update(&mut app, Msg::Command(cmd));
        assert_eq!(app.mode(), Mode::Insert);
        tui.draw(&mut app, runtime);
    }
    assert!(app.current().unwrap().draft.ends_with("conversation"));
}

#[tokio::test]
async fn slash_menu_completes_the_draft_before_running_a_command() {
    use KeyCode::*;
    use futures_util::FutureExt;

    let (mut app, mut runtime, mut tui, send) = scrolling_tui(24).await;
    runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            r#"
            naive.slash.add("settle", require("naive.sessions").settle, "Settle session")
            naive.slash.add("sessions", require("naive.pickers").sessions, "Find session")
            "#,
        )
        .unwrap();
    let panel = app.panels.prompt();
    runtime.update(&mut app, Msg::Command(Command::EditField(panel)));
    tui.draw(&mut app, &mut runtime);
    let mut press = |app: &mut App, event: Event| {
        send(event);
        if let Some(cmd) = tui.next_command(app).now_or_never().unwrap() {
            let update = runtime.update(app, Msg::Command(cmd));
            assert!(update.effects.is_empty());
        }
        tui.draw(app, &mut runtime);
        !tui.hits().passive_views.is_empty()
            && tui
                .hits()
                .passive_views
                .iter()
                .any(|v| v.click_at(Position::new(v.area.x, v.area.y)).is_some())
    };
    let key = |code| Event::Key(KeyEvent::from(code));
    let ctrl = |ch| Event::Key(KeyEvent::new(Char(ch), KeyModifiers::CONTROL));
    assert!(!press(&mut app, ctrl('n')));
    assert_eq!(app.current().unwrap().draft, "\n");
    press(&mut app, key(Backspace));
    assert!(press(&mut app, key(Char('/'))));
    assert!(press(&mut app, key(Down)));
    assert_eq!(app.current().unwrap().draft, "/");
    assert!(press(&mut app, ctrl('p')));
    assert!(!press(&mut app, key(Tab)));
    assert_eq!(app.current().unwrap().draft, "/side ");
    assert!(!press(&mut app, key(Esc)));
    assert_eq!(app.mode(), Mode::Normal);
    press(&mut app, key(Char('u')));
    assert_eq!(app.current().unwrap().draft, "/");
    assert!(press(&mut app, key(Char('A'))));
    assert!(press(&mut app, key(Char('s'))));
    assert!(press(&mut app, key(Char('e'))));
    assert!(press(&mut app, key(Down)));
    assert!(press(&mut app, key(Up)));
    assert!(press(&mut app, ctrl('n')));
    press(&mut app, key(Enter));
    assert_eq!(app.current().unwrap().draft, "/sessions");
    assert!(app.float().is_none());
    assert!(!press(&mut app, key(Enter)));
    assert!(app.float().is_some());
    assert!(app.current().unwrap().draft.is_empty());
}

#[tokio::test]
async fn slash_menu_mouse_scroll_and_click_route_through_tui() {
    use futures_util::FutureExt;

    let (mut app, mut runtime, mut tui, send) = scrolling_tui(24).await;
    let panel = app.panels.prompt();
    runtime.update(&mut app, Msg::Command(Command::EditField(panel)));
    tui.draw(&mut app, &mut runtime);
    let mut step = |app: &mut App, event: Event| {
        send(event);
        let cmd = tui
            .next_command(app)
            .now_or_never()
            .unwrap()
            .expect("expected command from Tui::next_command");
        let update = runtime.update(app, Msg::Command(cmd));
        assert!(update.effects.is_empty());
        tui.draw(app, &mut runtime);
        tui.hits()
            .passive_views
            .iter()
            .find(|v| v.click_at(Position::new(v.area.x, v.area.y)).is_some())
            .map(|v| v.area)
    };
    let area = step(&mut app, Event::Key(KeyEvent::from(KeyCode::Char('/'))))
        .expect("visible completion popup");
    let mouse = |kind, row| {
        Event::Mouse(MouseEvent {
            kind,
            column: area.x + 2,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    assert!(step(&mut app, mouse(MouseEventKind::ScrollDown, area.y)).is_some());
    assert_eq!(app.current().unwrap().draft, "/");
    assert!(step(&mut app, Event::Key(KeyEvent::from(KeyCode::Tab))).is_some());
    assert_eq!(app.current().unwrap().draft, "/spawn ");

    assert!(step(&mut app, Event::Key(KeyEvent::from(KeyCode::Esc))).is_none());
    assert!(step(&mut app, Event::Key(KeyEvent::from(KeyCode::Char('u')))).is_none());
    let area = step(&mut app, Event::Key(KeyEvent::from(KeyCode::Char('A'))))
        .expect("visible completion popup");
    assert!(
        step(
            &mut app,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: area.x + 2,
                row: area.y,
                modifiers: KeyModifiers::NONE,
            })
        )
        .is_none()
    );
    assert_eq!(app.current().unwrap().draft, "/side ");
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn empty_completion_hint_uses_the_margin_without_capturing_input() {
    let mut screen = projected_screen(
        r#"table.insert(require("naive.defaults.completion").sources, {
            name = "test", trigger = "!",
            complete = function() return {}, "Searching" end,
        })"#,
    );
    screen.render(90);
    let panel = screen.app.panels.prompt();
    screen.app.dispatch(Command::EditField(panel));
    let session = screen.app.current().unwrap().id;
    screen.runtime.update(
        &mut screen.app,
        Msg::Command(Command::SetDraft {
            session,
            text: "Find !".into(),
        }),
    );
    let (hits, lines) = screen.render(90);
    let area = hits.panels.iter().find(|(id, _)| *id == panel).unwrap().1;
    assert!(
        lines[area.y as usize].contains("Searching"),
        "{}",
        lines.join("\n")
    );
    assert!(
        hits.passive_views
            .iter()
            .all(|v| v.click_at(Position::new(v.area.x, v.area.y)).is_none())
    );
    screen.app.dispatch(Command::Normal);
    assert!(!screen.render(90).1.join("").contains("Searching"));
}

#[test]
fn slash_menu_renders_clickable_rows_above_the_prompt() {
    let mut screen = Screen::new();
    screen.render(90);
    let panel = screen.app.panels.prompt();
    let session = screen.app.current().unwrap().id;
    screen.app.dispatch(Command::EditField(panel));
    screen.runtime.update(
        &mut screen.app,
        Msg::Command(Command::SetDraft {
            session,
            text: "/si".into(),
        }),
    );
    let (hits, lines) = screen.render(90);
    let row = lines
        .iter()
        .position(|line| line.contains("Open a side chat"))
        .unwrap();
    assert!(lines[row].contains("/side"));
    assert!(row < hits.panels.iter().find(|(id, _)| *id == panel).unwrap().1.y as usize);
    let mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 34,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    };
    let cmd = hits.passive_mouse(mouse).expect("clickable menu row");
    screen.runtime.update(&mut screen.app, Msg::Command(cmd));
    assert_eq!(screen.app.current().unwrap().draft, "/side ");
}

#[tokio::test]
async fn passive_views_block_covered_clicks_and_keep_the_keyboard_focus() {
    let (mut app, mut runtime, mut tui, send) = scrolling_tui(24).await;
    let panels = tui.hits().panels.clone();
    let focus = app.panel();
    runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            r#"
            naive.ui.float { focusable = false, x = 0, y = 1, width = 24, height = 1, view = naive.ui.text("Hint") }
    "#,
        )
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    assert_eq!(panels, tui.hits().panels);
    assert_eq!(tui.hits().passive.len(), 1);
    assert_eq!(tui.hits().passive[0].area, Rect::new(0, 1, 24, 1));
    send(Event::Mouse(MouseEvent {
        column: 5,
        row: 1,
        kind: MouseEventKind::Down(MouseButton::Left),
        modifiers: KeyModifiers::NONE,
    }));
    send(Event::Key(KeyEvent::from(KeyCode::Char('i'))));
    let command = tui.next_command(&mut app).await.unwrap();
    assert!(matches!(command,Command::ReaderAction(id,..) if id==focus));
    assert_eq!(app.panel(), focus);
    runtime.update(&mut app, Msg::Command(command));
    assert_eq!(app.panel(), app.panels.prompt());
    assert_eq!(app.mode(), Mode::Insert);
}

fn say(screen: &mut Screen, run: naive_client::RunId, text: String) {
    let change = Change::Delta {
        item: "answer".into(),
        text,
    };
    screen
        .runtime
        .update(&mut screen.app, Msg::Agent(AgentEvent::turn(run, change)));
}

#[test]
fn explicit_navigation_pauses_following_until_end() {
    let mut screen = Screen::new();
    let run = screen.start("Inspect");
    say(&mut screen, run, "line\n".repeat(40));
    add_call(&mut screen, run, "alpha");
    add_call(&mut screen, run, "beta");
    screen.render(120);
    let panel = screen.app.panel();
    for key in ["k", "j", "k"] {
        screen.keys(key);
    }
    let selected = screen.item();
    assert!(screen.app.view_anchor(panel, run.session).is_some());
    add_call(&mut screen, run, "later");
    assert_eq!(screen.item(), selected);
    let text = screen.render(120).1.join("");
    assert!(!text.contains("Read later"), "{text}");
    screen.keys("G");
    add_call(&mut screen, run, "gamma");
    let text = screen.render(120).1.join("");
    assert!(
        text.contains("Read gamma") && !text.contains("New messages"),
        "{text}"
    );
    assert_eq!(screen.app.view_anchor(panel, run.session), None);
}

#[test]
fn reaching_the_end_without_scrolling_resumes_following() {
    let mut screen = Screen::new();
    let run = screen.start("Inspect");
    say(&mut screen, run, "Short reply\n".into());
    add_call(&mut screen, run, "alpha");
    screen.render(120);
    let panel = screen.app.panel();
    let anchor = |screen: &Screen| screen.app.view_anchor(panel, run.session);

    screen.keys("za");
    assert!(screen.render(120).1.join("").contains("body-alpha"));
    assert_eq!(anchor(&screen), None);
    say(&mut screen, run, "More\n".into());
    assert!(!screen.render(120).1.join("").contains("New messages"));

    say(&mut screen, run, "word ".repeat(150));
    screen.render(40);
    let (hits, _) = screen.render(40);
    let scroll = &hits.scrolls.iter().find(|(id, _)| *id == panel).unwrap().1;
    screen
        .runtime
        .update(&mut screen.app, Msg::Command(scroll.wheel_up[0].clone()));
    say(&mut screen, run, "unread ".into());
    screen.render(40);
    say(&mut screen, run, "unread ".into());
    assert!(screen.render(40).1.join("").contains("New messages"));
    assert!(anchor(&screen).is_some());
    let (hits, _) = screen.render(160);
    screen.render(160);
    assert_eq!(anchor(&screen), None);
    assert!(hits.redraw_at.is_some());
    assert!(!screen.render(160).1.join("").contains("New messages"));
}

#[test]
fn a_window_opened_at_the_first_turn_stays_there_until_the_user_moves() {
    let mut screen = projected_screen(
        r#"
        naive.transcript.footer = require("naive.components.activity")
        naive.ui.root(function(ctx)
          return naive.ui.windows { key = "plan", resource = ctx.session.conversation, follow = false }
        end)
    "#,
    );
    let run = screen.start("First prompt");
    say(&mut screen, run, "Short\n".into());
    for _ in 0..2 {
        say(&mut screen, run, "More\n".into());
        let text = screen.render(120).1.join("");
        assert!(!text.contains("New messages"), "{text}");
    }
    say(&mut screen, run, "line\n".repeat(60));
    screen.render(120);
    say(&mut screen, run, "Last line".into());
    screen.render(120);
    let text = screen.render(120).1.join("");
    assert!(text.contains("First prompt"), "{text}");
    assert!(!text.contains("Last line"), "{text}");
}

/// Two windows on one conversation. `finder` makes a function whose targets say
/// which call found them. `calls` counts the bundled one without replacing it,
/// by a pattern that it matches once per text.
fn linked_screen(setup: &str) -> Screen {
    let source = r#"
        local ui = naive.ui
        local custom, gmatch = 0, string.gmatch
        calls = 0
        function string.gmatch(text, pattern)
          if pattern:find("%b()", 1, true) then calls = calls + 1 end
          return gmatch(text, pattern)
        end
        function finder(name)
          return function(kind, text)
            if kind ~= "message" then return {} end
            custom = custom + 1
            local call, ranges = custom, {}
            if swap then swap(call) end
            for first, last in gmatch(text, "()#%d+()") do
              ranges[#ranges + 1] = {
                first = first, last = last - 1, underline = true,
                value = name .. call .. text:sub(first, last - 1),
              }
            end
            return ranges
          end
        end
        function outline(turn)
          local blocks = { ui.text("Outline", { key = "label" }) }
          for _, item in ipairs(turn.items) do blocks[#blocks + 1] = ui.item(item) end
          return blocks
        end
        require("naive.links").register(function(link, position)
          opened = ("%s %d %d"):format(link, position.line, position.column)
          return true
        end)
        local open = naive.transcript.on_click
        naive.transcript.on_click = function(value)
          if recording then clicked=value else open(value) end
        end
        right = {}
        SETUP
        require("naive.defaults").setup {
          sidebar = false,
          transcript = function(ctx)
            if not ctx.session then return nil end
            local resource = ctx.session.conversation
            return ui.row {
              ui.windows { key = "left", resource = resource, width = 50 },
              ui.windows { key = "right", resource = resource, projection = right.projection },
            }
          end,
        }
    "#;
    projected_screen(&source.replace("SETUP", setup))
}

impl Screen {
    fn change(&mut self, run: naive_client::RunId, change: Change) {
        let event = AgentEvent::turn(run, change);
        self.runtime.update(&mut self.app, Msg::Agent(event));
    }

    fn delta(&mut self, run: naive_client::RunId, item: &str, text: &str) {
        let (item, text) = (item.into(), text.into());
        self.change(run, Change::Delta { item, text });
    }

    fn lua(&mut self, code: &str) -> String {
        let app = &mut self.app;
        let result = self.runtime.run_action(app, "naive.eval", "run", code);
        result.unwrap().1
    }

    /// The targets on screen, in the window on the left and on the right.
    fn links(&mut self) -> [Vec<String>; 2] {
        self.places().map(|side| {
            let values = side.into_iter().map(|(_, value)| value);
            values.collect()
        })
    }

    fn places(&mut self) -> [Vec<(Rect, String)>; 2] {
        let hits = self.render(120).0;
        let mut found = [vec![], vec![]];
        self.lua("recording=true");
        for (id, rect, _) in hits.documents {
            let Some((_, Command::Activate(_, Some(key)))) =
                hits.targets.iter().find(|(r, _)| *r == rect)
            else {
                continue;
            };
            let side = usize::from(rect.x >= 50);
            let mut previous = String::new();
            for x in 0..rect.width {
                self.runtime.update(
                    &mut self.app,
                    Msg::Command(Command::ClickItem(id, key.clone(), x)),
                );
                let value = self.lua("if clicked then print(clicked) clicked=nil end");
                if !value.is_empty() && value != previous {
                    found[side].push((Rect::new(rect.x + x, rect.y, 1, 1), value.clone()));
                }
                previous = value;
            }
        }
        self.lua("recording=false");
        found
    }

    /// What a click on a target gives to the handler of links.
    fn open_link(&mut self, at: Rect) -> String {
        self.lua("opened = nil");
        let (hits, _) = self.render(120);
        let event = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: at.x,
            row: at.y,
            modifiers: KeyModifiers::NONE,
        });
        self.event(&hits, event);
        self.lua("=opened")
    }

    /// Calls of the bundled function since the last time.
    fn calls(&mut self) -> String {
        let calls = self.lua("=calls");
        self.lua("calls = 0");
        calls
    }
}

#[test]
fn windows_find_the_links_of_a_message_once_per_change() {
    let mut screen = linked_screen("");
    let run = screen.start("Look");
    let shown = |links: [Vec<String>; 2], expected: &[&str]| {
        assert_eq!(links, [expected, expected]);
    };
    screen.delta(run, "one", "See src/a.rs:1");
    shown(screen.links(), &["./src/a.rs\n1"]);
    assert_eq!(screen.calls(), "1");
    shown(screen.links(), &["./src/a.rs\n1"]);
    assert_eq!(screen.calls(), "0");
    screen.delta(run, "one", " and b/c.rs:2:3");
    shown(screen.links(), &["./src/a.rs\n1", "./b/c.rs\n2:3"]);
    assert_eq!(screen.calls(), "1");

    let last = |item: &str, text: &str| Change::Final {
        item: item.into(),
        text: text.into(),
    };
    screen.change(run, last("one", "See src/a.rs:1 and b/c.rs:2:3"));
    shown(screen.links(), &["./src/a.rs\n1", "./b/c.rs\n2:3"]);
    screen.delta(run, "two", "See src/a.rs:4");
    screen.links();
    screen.calls();
    screen.change(run, last("two", "src/b.rs:5 See"));
    shown(
        screen.links(),
        &["./src/a.rs\n1", "./b/c.rs\n2:3", "./src/b.rs\n5"],
    );
    assert_eq!(screen.calls(), "1");
}

#[test]
fn windows_accept_a_group_projection_table() {
    let mut screen = linked_screen("right.projection = naive.transcript.views.summary");
    let run = screen.start("Look");
    add_call(&mut screen, run, "alpha");
    screen.delta(run, "reply", "Final answer");
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Finished(naive_client::Outcome::Completed),
        )),
    );
    let (_, lines) = screen.render(120);
    let text = lines.join("\n");
    assert!(text.contains("Read alpha"), "{text}");
    assert!(text.contains("Worked"), "{text}");
    assert!(text.contains("Final answer"), "{text}");
}

#[test]
fn equal_messages_and_other_projections_find_their_own_links() {
    let mut screen = linked_screen("");
    let run = screen.start("Look");
    screen.delta(run, "one", "See src/a.rs:1");
    screen.delta(run, "two", "See src/a.rs:1");
    let both = ["./src/a.rs\n1", "./src/a.rs\n1"];
    assert_eq!(screen.links(), [both, both]);
    assert_eq!(screen.calls(), "2");

    let mut screen = linked_screen("right.projection = outline");
    let run = screen.start("Look");
    screen.delta(run, "one", "See src/a.rs:1");
    assert_eq!(screen.links(), [["./src/a.rs\n1"], ["./src/a.rs\n1"]]);
    assert_eq!(screen.calls(), "2");
}

#[test]
fn a_function_of_a_plugin_runs_for_each_window() {
    let mut screen = linked_screen(
        "local bundled = naive.transcript.actions
        function wrap(name)
          return function(kind, text)
            local found = bundled(kind, text)
            for _, range in ipairs(found) do range.value = name .. panel end
            return found
          end
        end
        naive.transcript.actions = wrap('w')
        naive.transcript.render = function(turn, view)
          panel = view.width
          local blocks = { naive.ui.item(turn.prompt) }
          for _, item in ipairs(turn.items) do blocks[#blocks + 1] = naive.ui.item(item) end
          return blocks
        end",
    );
    let run = screen.start("Look");
    screen.delta(run, "one", "See src/a.rs:1");
    assert_eq!(screen.links(), [["w50"], ["w70"]]);
    assert_eq!(screen.calls(), "2");
    screen.lua("naive.transcript.actions = wrap('x')");
    assert_eq!(screen.links(), [["x50"], ["x70"]]);
}

#[test]
fn another_finder_never_leaves_old_targets() {
    let mut screen = linked_screen("bundled = naive.transcript.actions");
    let run = screen.start("Look");
    screen.delta(run, "one", "See src/a.rs:1 #1");
    let links = [["./src/a.rs\n1"], ["./src/a.rs\n1"]];
    assert_eq!(screen.links(), links);
    let mut after = |code: &str| {
        screen.lua(code);
        screen.links()
    };
    assert_eq!(
        after("naive.transcript.actions = finder('b')"),
        [["b1#1"], ["b2#1"]]
    );
    assert_eq!(after("naive.transcript.invalidate()"), [["b3#1"], ["b4#1"]]);
    let none: [Vec<String>; 2] = [vec![], vec![]];
    assert_eq!(after("naive.transcript.actions = nil"), none);
    assert_eq!(after("naive.transcript.actions = bundled"), links);
    assert_eq!(after("naive.transcript.actions = error"), none);
    assert_eq!(after("naive.transcript.actions = bundled"), links);
}

#[test]
fn a_finder_that_changes_during_a_frame_is_not_shared() {
    let setup = "local bundled = naive.transcript.actions
        local other = finder('b')
        naive.transcript.render = function(turn, view)
          if #turn.items > 0 then
            naive.transcript.actions = view.width == 50 and FIRST or SECOND
          end
          local blocks = { naive.ui.item(turn.prompt) }
          for _, item in ipairs(turn.items) do blocks[#blocks + 1] = naive.ui.item(item) end
          return blocks
        end";
    for (first, second, found) in [
        ("bundled", "other", ["./src/a.rs\n1", "b1#1"]),
        ("other", "bundled", ["b1#1", "./src/a.rs\n1"]),
    ] {
        let setup = setup.replace("FIRST", first).replace("SECOND", second);
        let mut screen = linked_screen(&setup);
        let run = screen.start("Look");
        screen.delta(run, "one", "See src/a.rs:1 #1");
        let [left, right] = screen.links();
        assert_eq!([&left[0], &right[0]], found);
    }
}

#[test]
fn another_lua_state_finds_the_targets_again() {
    let mut screen = linked_screen("naive.transcript.actions = finder('a')");
    let run = screen.start("Look");
    screen.delta(run, "one", "See #1");
    assert_eq!(screen.links(), [["a1#1"], ["a2#1"]]);
    screen.runtime = linked_screen("naive.transcript.actions = finder('n')").runtime;
    assert_eq!(screen.links(), [["n1#1"], ["n2#1"]]);
}

#[test]
fn links_follow_their_message_when_older_turns_arrive() {
    use naive_client::{ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus};
    let turn = |id: &str, line: usize| HistoricalTurn {
        provider_change: None,
        native_turn_id: None,
        duration_ms: None,
        prompt: "Look".into(),
        items: vec![ItemSnapshot {
            id: id.into(),
            info: ItemInfo::message(ItemStatus::Completed),
            text: Some(format!("See src/a.rs:{line}:7")),
        }],
        outcome: Outcome::Completed,
    };
    let mut screen = linked_screen("");
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "local".into(),
    };
    let mut saved = screen.app.saved_state();
    saved.sessions[0].conversation = Some(conversation.clone());
    let (app, focus) = App::restore(saved);
    let keymap = std::mem::replace(&mut screen.app, app).keymap;
    screen.app.keymap = keymap;
    screen.app.dispatch(focus);
    let session = screen.app.current().unwrap().id;
    let page = |screen: &mut Screen, older: Option<&str>, turns| {
        let event = AgentEvent::History {
            session,
            conversation: conversation.clone(),
            older: older.map(Into::into),
            result: Ok(turns),
        };
        screen.runtime.update(&mut screen.app, Msg::Agent(event));
    };
    page(&mut screen, Some("older"), vec![turn("last", 1)]);
    assert_eq!(screen.links(), [["./src/a.rs\n1:7"], ["./src/a.rs\n1:7"]]);
    assert_eq!(screen.calls(), "1");

    assert_ne!(screen.app.load_older(session, 1), Effect::None);
    page(&mut screen, None, vec![turn("first", 2)]);
    let links = ["./src/a.rs\n2:7", "./src/a.rs\n1:7"];
    let places = screen.places();
    assert_eq!(screen.calls(), "1");
    for side in places {
        assert_eq!(side.iter().map(|(_, v)| v).collect::<Vec<_>>(), links);
        for ((at, _), line) in side.iter().zip([2, 1]) {
            let expected = format!("\"./src/a.rs {line} 7\"");
            assert_eq!(screen.open_link(*at), expected);
        }
    }
}

#[test]
fn native_history_prepend_keeps_the_visible_source_and_selection() {
    prepend_selection(false)
}

#[test]
fn native_history_prepend_keeps_the_turn_export() {
    prepend_selection(true)
}

fn prepend_selection(whole: bool) {
    use naive_client::{ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus};
    let mut screen = projected_screen("require('naive.defaults').setup {sidebar=false}");
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "reader".into(),
    };
    let mut saved = screen.app.saved_state();
    saved.sessions[0].conversation = Some(conversation.clone());
    let (app, focus) = App::restore(saved);
    let keymap = std::mem::replace(&mut screen.app, app).keymap;
    screen.app.keymap = keymap;
    screen.app.dispatch(focus);
    let session = screen.app.current().unwrap().id;
    let page = |screen: &mut Screen, prompt: &str, older: Option<&str>| {
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::History {
                session,
                conversation: conversation.clone(),
                older: older.map(Into::into),
                result: Ok(vec![HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    prompt: prompt.into(),
                    duration_ms: None,
                    outcome: Outcome::Completed,
                    items: vec![ItemSnapshot {
                        id: "body".into(),
                        info: ItemInfo::message(ItemStatus::Completed),
                        text: Some((1..=60).map(|i| format!("{prompt} line {i}\n")).collect()),
                    }],
                }]),
            }),
        );
    };
    page(&mut screen, "latest", Some("previous"));
    screen.app.dispatch(Command::Normal);
    screen.render(120);
    screen.keys("gg");
    screen.keys("20j");
    screen.keys("v");
    if whole {
        screen.keys("it");
    }
    let visible = |screen: &mut Screen| {
        screen
            .render(120)
            .1
            .into_iter()
            .enumerate()
            .filter(|(_, s)| s.contains("latest line"))
            .collect::<Vec<_>>()
    };
    let before = visible(&mut screen);
    assert!(
        before.len() > 5
            && before.iter().any(|(_, s)| s.contains(if whole {
                "latest line 60"
            } else {
                "latest line 20"
            }))
    );
    assert_ne!(screen.app.load_older(session, 1), Effect::None);
    page(&mut screen, "earlier", None);
    assert_eq!(visible(&mut screen), before);
    assert!(
        screen
            .render(120)
            .1
            .join("")
            .contains(if whole { "V-LINE" } else { "VISUAL" })
    );
    screen.keys("y");
    if whole {
        assert!(
            screen
                .lua("=naive.registers.get().text")
                .contains("User: latest")
        );
    }
    screen.keys("gg");
    assert!(screen.render(120).1.join("").contains("earlier line 1"));
}

#[test]
#[ignore = "measures native conversation frames on an idle machine"]
fn native_history_latency() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let measure = |name: &str, mut f: Box<dyn FnMut(usize) + '_>| {
        let mut times = Vec::new();
        for i in 0..21 {
            let start = std::time::Instant::now();
            f(i);
            times.push(start.elapsed());
        }
        times.sort();
        eprintln!("{name} median {:?} p95 {:?}", times[10], times[19]);
        times[19]
    };
    let new = || projected_screen("require('naive.defaults').setup {sidebar=false}");
    let mut s = new();
    for _ in 0..99 {
        let turn = s.start("Inspect");
        s.confirm(turn);
        for i in 0..10 {
            add_call(&mut s, turn, &format!("tool{i}"));
        }
        s.change(turn, Change::Finished(Outcome::Completed));
    }
    let turn = s.start("Last");
    s.confirm(turn);
    for i in 0..10 {
        add_call(&mut s, turn, &format!("tool{i}"));
    }
    s.delta(turn, "answer", "tail");
    assert!(s.render(120).1.join("").contains("tail"));
    measure(
        "resize",
        Box::new(|i| assert!(s.render(90 + i as u16).1.join("").contains("tail"))),
    );
    measure(
        "delta",
        Box::new(|i| {
            s.delta(turn, "answer", "x");
            assert!(
                s.render(110)
                    .1
                    .join("")
                    .contains(&format!("tail{}", "x".repeat(i + 1)))
            );
        }),
    );
    let mut s = new();
    let run = s.start("Review");
    s.confirm(run);
    s.change(
        run,
        Change::Item(ItemSnapshot {
            id: "patch".into(),
            info: ItemInfo {
                kind: "edit".into(),
                status: ItemStatus::Running,
                title: "Edit  main.go".into(),
                data: Default::default(),
            },
            text: Some(format!(
                "@@ -0,0 +1,10000 @@\n{}",
                "+1234567890123456789012345678\n".repeat(10_000)
            )),
        }),
    );
    assert!(s.render(120).1.join("").contains("9985 more lines"));
    let mut worst = measure(
        "reply delta with 300 KB running edit",
        Box::new(|i| {
            s.delta(run, "answer", "x");
            assert!(s.render(120).1.join("").contains(&"x".repeat(i + 1)));
        }),
    );
    for bytes in [500_000, 2_000_000] {
        let mut s = new();
        let run = s.start("Inspect");
        s.confirm(run);
        s.change(
            run,
            Change::Item(ItemSnapshot {
                id: "log".into(),
                info: ItemInfo {
                    kind: "command".into(),
                    status: ItemStatus::Running,
                    title: "Build".into(),
                    data: Default::default(),
                },
                text: Some("123456789\n".repeat(bytes / 10)),
            }),
        );
        assert!(s.render(120).1.join("").contains("Build"));
        let time = measure(
            &format!("folded {bytes}"),
            Box::new(|_| {
                s.delta(run, "log", "more\n");
                assert!(s.render(120).1.join("").contains("Build"));
            }),
        );
        assert!(
            s.app.current().unwrap().latest().unwrap().items[0]
                .text
                .ends_with("more\n")
        );
        worst = worst.max(time);
    }
    assert!(worst < std::time::Duration::from_millis(2));
}

#[test]
fn native_history_saves_reading_position() {
    reading_position(false)
}

#[test]
fn native_history_restores_an_anchor_while_markdown_is_loading() {
    reading_position(true)
}

fn reading_position(large: bool) {
    let mut s = projected_screen("require('naive.defaults').setup {sidebar=false}");
    let run = s.start("Read");
    s.confirm(run);
    say(
        &mut s,
        run,
        (1..=75).map(|i| format!("answer {i}\n")).collect(),
    );
    s.app.dispatch(Command::Normal);
    s.keys("gg");
    s.keys("20j");
    let before = s.render(120).1;
    let saved = s.app.saved_state().sessions.remove(0);
    assert!(saved.anchor.is_some());
    assert_eq!(saved.anchor_item_id.as_deref(), Some("answer"));
    let mut reader = projected_screen("require('naive.defaults').setup {sidebar=false}");
    let mut state = reader.app.saved_state();
    state.sessions[0] = saved;
    let (app, focus) = App::restore(state);
    let keymap = std::mem::replace(&mut reader.app, app).keymap;
    reader.app.keymap = keymap;
    reader.app.dispatch(focus);
    let session = reader.app.current().unwrap();
    let event = AgentEvent::History {
        session: session.id,
        conversation: session.meta.conversation.clone().unwrap(),
        older: None,
        result: Ok(vec![naive_client::HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            prompt: "Read".into(),
            duration_ms: None,
            outcome: Outcome::Completed,
            items: vec![naive_client::ItemSnapshot {
                id: "answer".into(),
                info: naive_client::ItemInfo::message(naive_client::ItemStatus::Completed),
                text: Some(
                    (1..=if large { 1500 } else { 75 })
                        .map(|i| format!("answer {i}\n"))
                        .collect(),
                ),
            }],
        }]),
    };
    reader.runtime.update(&mut reader.app, Msg::Agent(event));
    reader.app.dispatch(Command::Normal);
    let mut after = reader.render(120).1;
    if large {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !after.iter().any(|line| line.contains("answer "))
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(12));
            reader.runtime.update(&mut reader.app, Msg::Timer);
            after = reader.render(120).1;
        }
    }
    assert_eq!(
        before.iter().find(|s| s.contains("answer ")),
        after.iter().find(|s| s.contains("answer "))
    );
    reader.keys("G");
    reader.render(120);
    assert!(reader.app.saved_state().sessions[0].anchor.is_none());
}

#[test]
fn native_history_expands_searchable_output_once_across_widths() {
    let mut screen = projected_screen(
        r#"
        require("naive.defaults").setup {sidebar=false}
        local shell=naive.syntax.shell
        formatted=0
        naive.syntax.shell=function(text,width)
          if not width then formatted=formatted+1 end
          return shell(text,width)
        end
    "#,
    );
    let run = screen.start("Inspect");
    screen.confirm(run);
    add_call(&mut screen, run, "cache");
    say(&mut screen, run, "answer\n".repeat(50));
    screen.app.dispatch(Command::Normal);
    assert!(!screen.render(120).1.join("").contains("Read cache"));
    screen.keys("gg");
    screen.keys("]i");
    let collapsed = screen.render(120).1.join("");
    assert!(collapsed.contains("▸ Read cache") && !collapsed.contains("body-cache"));
    assert_eq!(screen.lua("=formatted").trim(), "0");
    screen.keys("za");
    for width in [120, 44, 80, 120] {
        let text = screen.render(width).1.join("");
        assert!(
            text.contains("▾ Read cache") && text.contains("body-cache"),
            "{text}"
        );
    }
    assert_eq!(screen.lua("=formatted").trim(), "1");
    screen.keys("za");
    assert!(!screen.render(120).1.join("").contains("body-cache"));
    screen.keys("G");
    screen.render(120);
    assert!(!screen.render(120).1.join("").contains("Read cache"));
}

#[test]
fn document_link_cells_keep_underlines_across_wraps() {
    let mut screen = Screen::new();
    let run = screen.start("Check");
    screen.confirm(run);
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            run,
            Change::Final {
                item: "reply".into(),
                text: "See src/main.rs and https://example.com".into(),
            },
        )),
    );
    for width in [30, 82] {
        let mut terminal = Terminal::new(TestBackend::new(width, 22)).unwrap();
        terminal
            .draw(|frame| {
                render(
                    frame,
                    &mut screen.app,
                    &mut Editors::default(),
                    Options::default(),
                    &mut screen.runtime,
                    &mut Default::default(),
                    &Default::default(),
                );
            })
            .unwrap();
        let links: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|c| c.modifier.contains(ratatui::style::Modifier::UNDERLINED))
            .map(|c| c.symbol())
            .collect();
        assert_eq!(links, "src/main.rshttps://example.com");
    }
}

#[test]
fn unconfirmed_prompts_keep_the_delivery_label_inside_the_box() {
    for (outcome, label) in [
        (Outcome::Interrupted, "Not confirmed"),
        (Outcome::Failed("offline".into()), "Send failed"),
    ] {
        let mut screen = Screen::without_sidebar();
        let run = screen.start("Check");
        screen.runtime.update(
            &mut screen.app,
            Msg::Agent(AgentEvent::turn(run, Change::Finished(outcome))),
        );
        let lines = screen.render(70).1;
        let prompt = lines
            .iter()
            .position(|line| line.contains("› Check"))
            .unwrap();
        assert_eq!(lines[prompt + 1].trim_end(), format!("    {label}"));
    }
}

fn paged_screen(turns: usize) -> (Screen, impl Fn(&mut Screen, Option<&str>, usize)) {
    use naive_client::{ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus};
    let mut screen = Screen::new();
    let conversation = ConversationRef {
        provider: "codex".into(),
        native_id: "local".into(),
    };
    let mut saved = screen.app.saved_state();
    saved.sessions[0].conversation = Some(conversation.clone());
    let (app, focus) = App::restore(saved);
    let keymap = std::mem::replace(&mut screen.app, app).keymap;
    screen.app.keymap = keymap;
    screen.app.dispatch(focus);
    let session = screen.app.current().unwrap().id;
    let page = move |screen: &mut Screen, older: Option<&str>, turns: usize| {
        let turn = |i: usize| HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: format!(
                "{} {i:03}",
                if older.is_some() { "Question" } else { "Older" }
            ),
            items: vec![ItemSnapshot {
                id: format!("answer-{older:?}-{i}"),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some("Answer\n".repeat(3)),
            }],
            outcome: Outcome::Completed,
        };
        let event = AgentEvent::History {
            session,
            conversation: conversation.clone(),
            older: older.map(Into::into),
            result: Ok((1..=turns).map(turn).collect()),
        };
        screen.runtime.update(&mut screen.app, Msg::Agent(event));
    };
    page(&mut screen, Some("older"), turns);
    screen.app.dispatch(Command::Normal);
    screen.render(120);
    (screen, page)
}

#[test]
fn motions_and_searches_stay_put_while_a_conversation_loads() {
    let mut screen = Screen::new();
    let mut saved = screen.app.saved_state();
    saved.sessions[0].conversation = Some(naive_client::ConversationRef {
        provider: "codex".into(),
        native_id: "local".into(),
    });
    let (app, focus) = App::restore(saved);
    let keymap = std::mem::replace(&mut screen.app, app).keymap;
    screen.app.keymap = keymap;
    screen.app.dispatch(focus);
    screen.app.dispatch(Command::Normal);
    let before = screen.render(120).1;
    assert!(
        before.join("\n").contains("Loading history…"),
        "{before:#?}"
    );
    for keys in [
        "[i", "]i", "[t", "]t", "{", "}", "yit", "/x<CR>", "n", "gg", "G",
    ] {
        screen.keys(keys);
        assert_eq!(screen.app.notice(), None, "{keys}");
        screen.render(120);
    }
}

fn fling(screen: &mut Screen, up: bool, steps: usize) {
    let (hits, _) = screen.render(120);
    let panel = screen.app.panel();
    let scroll = &hits.scrolls.iter().find(|(id, _)| *id == panel).unwrap().1;
    let steps = vec![
        if up {
            &scroll.wheel_up
        } else {
            &scroll.wheel_down
        }
        .last();
        steps
    ];
    for command in steps.into_iter().flatten() {
        let command = Msg::Command(command.clone());
        screen.runtime.update(&mut screen.app, command);
    }
}

#[test]
fn flings_cross_every_deferred_page_in_both_directions() {
    let (mut screen, _) = paged_screen(60);
    let question = |screen: &mut Screen| {
        let text = screen.render(120).1.join("\n");
        let numbers = text.split("› Question ").skip(1);
        let numbers: Vec<usize> = numbers.map(|s| s[..3].parse().unwrap()).collect();
        numbers
    };
    for steps in [1, 6, 12] {
        for up in [true, false] {
            let end = if up { 1 } else { 60 };
            let mut before = question(&mut screen);
            for _ in 0..200 {
                fling(&mut screen, up, steps);
                let after = question(&mut screen);
                if let (Some(a), Some(b)) = (before.first(), after.first()) {
                    assert!(
                        if up { b <= a } else { b >= a },
                        "{steps} {before:?} {after:?}"
                    );
                }
                before = after;
                if before.contains(&end) {
                    break;
                }
            }
            assert!(before.contains(&end), "{steps} {up} stalls at {before:?}");
        }
    }
}

#[test]
fn every_way_to_the_first_turn_asks_for_older_ones() {
    for keys in ["gg", "k", "gk", "[t", "{", "u", "b", "wheel"] {
        let (mut screen, page) = paged_screen(12);
        assert!(screen.render(120).0.fill_history.is_none());
        for _ in 0..200 {
            match keys {
                "wheel" => fling(&mut screen, true, 1),
                "u" | "b" => {
                    let (hits, _) = screen.render(120);
                    let key = KeyEvent::new(
                        KeyCode::Char(keys.chars().next().unwrap()),
                        KeyModifiers::CONTROL,
                    );
                    screen.event(&hits, Event::Key(key));
                }
                _ => screen.keys(keys),
            }
            if screen.render(120).0.fill_history.is_some() {
                break;
            }
        }
        let (hits, lines) = screen.render(120);
        let text = lines.join("\n");
        assert!(
            lines[1].contains("› Question 001"),
            "{keys}: the top row is cut\n{text}"
        );
        let Some(command @ Command::FillHistory { .. }) = hits.fill_history else {
            panic!("{keys}: no request\n{text}");
        };
        let update = screen
            .runtime
            .update(&mut screen.app, Msg::Command(command));
        assert!(
            matches!(
                update.effects.as_slice(),
                [Effect::Agent(Action::LoadHistory { .. })]
            ),
            "{keys}"
        );
        page(&mut screen, None, 5);
        let (hits, after) = screen.render(120);
        assert!(hits.fill_history.is_none());
        let pane = |lines: &[String]| -> Vec<String> {
            let rows = lines[..12].iter();
            rows.map(|line| line.chars().skip(31).collect()).collect()
        };
        assert_eq!(
            pane(&after),
            pane(&lines),
            "{keys}: older turns move the text"
        );
        screen.keys("gg");
        assert!(screen.render(120).1[1].contains("› Older 001"));
    }
}

#[test]
fn replaced_history_does_not_fail_with_invalid_item_offset() {
    let mut screen = Screen::new();
    let session = screen.app.current().unwrap().id;
    let reply = |text: &str| naive_client::ItemSnapshot {
        id: "answer".into(),
        info: naive_client::ItemInfo::message(naive_client::ItemStatus::Completed),
        text: Some(text.into()),
    };
    let turn = |prompt: &str, text: &str| naive_client::HistoricalTurn {
        provider_change: None,
        native_turn_id: None,
        duration_ms: None,
        prompt: prompt.into(),
        items: vec![reply(text)],
        outcome: Outcome::Completed,
    };
    screen.app.workspace_mut().replace_history(
        session,
        vec![turn("First", &"long response ".repeat(20))],
        false,
    );
    let (_, initial) = screen.render(100);
    assert!(initial.join("\n").contains("long response"));

    screen
        .app
        .workspace_mut()
        .replace_history(session, vec![turn("Reloaded", "short")], false);
    let (hits, lines) = screen.render(100);
    let rendered = lines.join("\n");
    assert!(
        !rendered.contains("invalid item offset"),
        "unexpected error:\n{rendered}"
    );
    assert!(rendered.contains("Reloaded"), "{rendered}");
    assert!(rendered.contains("short"), "{rendered}");

    let click = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 40,
        row: 2,
        modifiers: KeyModifiers::NONE,
    });
    if let Some(cmd) = input::command(&screen.app, &hits, &mut PendingKeys::default(), &click) {
        screen.runtime.update(&mut screen.app, Msg::Command(cmd));
    }
    let (_, after_click) = screen.render(100);
    let after = after_click.join("\n");
    assert!(
        !after.contains("invalid item offset"),
        "error on click:\n{after}"
    );
    assert!(after.contains("short"), "{after}");
}

#[test]
fn history_reload_behind_live_turn_keeps_streaming_without_offset_error() {
    let mut screen = Screen::new();
    let session = screen.app.current().unwrap().id;
    let first = screen.start("Earlier");
    screen.confirm(first);
    for change in [
        Change::Final {
            item: "answer".into(),
            text: "first answer".into(),
        },
        Change::Finished(Outcome::Completed),
    ] {
        screen
            .runtime
            .update(&mut screen.app, Msg::Agent(AgentEvent::turn(first, change)));
    }
    let live = screen.start("Streaming");
    screen.confirm(live);
    screen.runtime.update(
        &mut screen.app,
        Msg::Agent(AgentEvent::turn(
            live,
            Change::Delta {
                item: "answer".into(),
                text: "part1".into(),
            },
        )),
    );
    screen.render(100);

    let reply = |text: &str| naive_client::ItemSnapshot {
        id: "answer".into(),
        info: naive_client::ItemInfo::message(naive_client::ItemStatus::Completed),
        text: Some(text.into()),
    };
    let hist = |prompt: &str, text: &str| naive_client::HistoricalTurn {
        provider_change: None,
        native_turn_id: None,
        duration_ms: None,
        prompt: prompt.into(),
        items: vec![reply(text)],
        outcome: Outcome::Completed,
    };
    screen.app.workspace_mut().replace_history(
        session,
        vec![
            hist("Older", &"very long historical body ".repeat(20)),
            hist("Earlier", "first answer"),
        ],
        false,
    );
    let (_, lines) = screen.render(100);
    let rendered = lines.join("\n");
    assert!(
        !rendered.contains("invalid item offset"),
        "unexpected error:\n{rendered}"
    );
    assert!(rendered.contains("first answer"), "{rendered}");
}

#[test]
fn layout_overlay_routes_clicks_and_wheel_only_to_the_top_layer_below_dialogs() {
    let mut screen = Screen::new();
    screen.lua(
        r#"
        local ui=naive.ui
        local function list(key)
          return ui.text((key.."\n"):rep(60), {key=key, scroll=true})
        end
        ui.root(function()
          return ui.overlay {list("base"),ui.overlay {list("middle"),list("front")}}
        end)
    "#,
    );
    let (hits, lines) = screen.render(100);
    assert!(
        lines[0].contains("base") && lines[1].contains("middle") && lines[2].contains("front"),
        "{lines:?}"
    );
    let event = |column, row, kind| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let click = MouseEventKind::Down(MouseButton::Left);
    let wheel = MouseEventKind::ScrollDown;
    let front = hits.panel_at((20, 3).into()).unwrap();
    assert_eq!(
        screen.app.panels.get(front).unwrap().local_key(),
        Some("front")
    );
    assert_eq!(
        input::command(
            &screen.app,
            &hits,
            &mut PendingKeys::default(),
            &event(20, 3, click)
        ),
        Some(Command::FocusPanel(front))
    );
    assert!(
        matches!(hits.wheel(&event(20,3,wheel)).unwrap().first(),Some(Command::ScrollPanel{panel,..}) if *panel==front)
    );
    for kind in [click, wheel] {
        assert!(
            input::command(
                &screen.app,
                &hits,
                &mut PendingKeys::default(),
                &event(17, 3, kind)
            )
            .is_none()
        );
    }
    screen.lua(r#"naive.ui.select({"One","Two"},{prompt="Choose"},function() end)"#);
    let (modal, lines) = screen.render(100);
    assert!(modal.dialog.is_some() && lines.join("").contains("Choose"));
    assert!(modal.panel_at((20, 3).into()).is_none());
    assert!(modal.wheel(&event(20, 3, wheel)).is_none());
}

#[test]
fn layout_overlay_hides_only_covered_terminal_cursors() {
    let mut screen = Screen::new();
    screen
        .app
        .show_terminal(
            naive_client::TerminalSpec {
                host: None,
                cwd: "/work".into(),
                argv: vec![],
            },
            naive_client::TerminalPlacement::Reuse,
        )
        .unwrap();
    screen.lua(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.overlay {
            ui.windows { key = "shell", resource = ctx.terminals[1].resource },
            ui.text("Front") }
        end)
        naive.windows.focus_group("shell")
    "#,
    );
    let resource = screen.app.terminals()[0].resource;
    let grid = crate::terminal::content_size(ratatui::layout::Size::new(80, 20), false, None);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let child = crate::terminal::Terminal::shared(1, grid, tx, &[]).unwrap();
    let mut children =
        std::collections::HashMap::from([(resource, child.bind(&mut screen.app, resource))]);
    let mut tui = Terminal::new(TestBackend::new(80, 20)).unwrap();
    for (column, visible) in [(7, true), (9, false), (8, false), (75, true)] {
        children
            .get_mut(&resource)
            .unwrap()
            .borrow_mut()
            .process(format!("\x1b[5;{column}H\x1b[6 q").as_bytes(), true);
        let mut hits = Hits::default();
        tui.draw(|frame| {
            hits = render(
                frame,
                &mut screen.app,
                &mut Editors::default(),
                Options::default(),
                &mut screen.runtime,
                &mut children,
                &Default::default(),
            );
        })
        .unwrap();
        assert_eq!(screen.app.mode(), Mode::Terminal);
        assert_eq!(hits.overlays.len(), 1);
        assert_eq!(tui.backend().cursor_visible(), visible, "column {column}");
        assert_eq!(hits.cursor_shape.is_some(), visible);
        if visible {
            tui.backend_mut().assert_cursor_position((column - 1, 4));
        }
    }
}

fn check_overlay_input_cursor(vim: bool) {
    let mut screen = Screen::new();
    screen.lua(&format!("use_vim = {vim}"));
    screen.lua(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          local base = ui.input { key = "draft", buffer = ctx.draft, vim = use_vim,
            top = 4, on_submit = function() end }
          return ui.overlay { base, ui.text("Front") }
        end)
    "#,
    );
    let mut tui = Terminal::new(TestBackend::new(80, 20)).unwrap();
    let mut editors = Editors::default();
    screen.runtime.compose(&mut screen.app, 80, 20);
    let panel = screen.app.panels.prompt();
    screen.app.dispatch(Command::EditField(panel));
    let session = screen.app.current().unwrap().id;
    for (column, visible) in [(6, true), (8, false), (7, false), (74, true)] {
        screen.runtime.update(
            &mut screen.app,
            Msg::Command(Command::SetDraft {
                session,
                text: "x".repeat(column),
            }),
        );
        tui.draw(|frame| {
            let hits = render(
                frame,
                &mut screen.app,
                &mut editors,
                Options::default(),
                &mut screen.runtime,
                &mut Default::default(),
                &Default::default(),
            );
            assert_eq!(hits.overlays.len(), 1);
            assert_eq!(hits.vim, vim.then_some(panel).as_slice());
        })
        .unwrap();
        assert_eq!(
            (screen.app.panel(), screen.app.mode()),
            (panel, Mode::Insert)
        );
        assert_eq!(tui.backend().cursor_visible(), visible, "column {column}");
        if visible {
            tui.backend_mut().assert_cursor_position((column as u16, 4));
        }
    }
}

#[test]
fn layout_overlay_hides_only_covered_field_cursors() {
    check_overlay_input_cursor(false);
}

#[test]
fn layout_overlay_hides_only_covered_vim_cursors() {
    check_overlay_input_cursor(true);
}

#[test]
fn failing_layout_renders_the_core_notice_in_the_emergency_row() {
    let mut screen = projected_screen(r#"naive.ui.root(function() error("broken layout") end)"#);
    let (_, lines) = screen.render(100);
    let row = lines.last().unwrap();
    assert!(
        row.starts_with("Lua · ") && row.contains("broken layout"),
        "{row}"
    );
    assert!(lines.join("").contains("Prompt"));
}

#[test]
fn plugin_vim_input_edits_its_local_buffer_and_leaves_the_draft_alone() {
    let (mut screen, mut tui, panel) = notes_editor("");
    assert_ne!(panel, screen.app.panels.prompt());
    assert!(tui.hits().vim.contains(&panel));
    assert!(tui.hits().vim.contains(&screen.app.panels.prompt()));
    notes_keys(&mut screen, &mut tui, "界b\x1bx");
    assert_eq!(screen.app.mode(), Mode::Normal);
    assert_eq!(screen.app.current().unwrap().draft, "");
    assert!(
        matches!(&screen.app.panels.get(panel).unwrap().input(), Some(naive_client::InputBuffer::Local(text)) if text == "界")
    );
}

fn notes_editor(draft: &str) -> (Screen, Tui, PanelId) {
    let mut screen = Screen::new();
    screen.app.dispatch(Command::SetDraft {
        session: screen.app.current().unwrap().id,
        text: draft.into(),
    });
    screen.lua(
        r#"
        local ui = naive.ui
        naive.bo.concealcursor = "ni"
        ui.root(function(ctx)
          return ui.column {
            ui.input { key = "notes", vim = true, height = 5, border = true,
              label = "Notes-" .. naive.mode(), on_submit = function() end },
            ui.input { key = "draft", buffer = ctx.draft, vim = true, max_rows = 3,
              conceal = function(text)
                if #text > 0 then return {{start=0, finish=#text, text="mention"}} end
              end, on_submit = function() end }
          }
        end)
    "#,
    );
    let mut tui = Tui::new(tokio::sync::mpsc::channel(1).1);
    let hits = screen.render_with_editors(80, tui.editors()).0;
    tui.set_hits(hits);
    let panel = tui
        .hits()
        .panels
        .iter()
        .map(|p| p.0)
        .find(|&id| {
            matches!(
                screen.app.panels.get(id).and_then(|p| p.input()),
                Some(naive_client::InputBuffer::Local(_))
            )
        })
        .unwrap();
    screen
        .runtime
        .update(&mut screen.app, Msg::Command(Command::EditField(panel)));
    (screen, tui, panel)
}

fn notes_keys(screen: &mut Screen, tui: &mut Tui, keys: &str) -> String {
    let panel = screen.app.panel();
    let mut frame = String::new();
    for ch in keys.chars() {
        let code = if ch == '\x1b' {
            KeyCode::Esc
        } else {
            KeyCode::Char(ch)
        };
        if let crate::Dispatch::Return(Some(cmd)) =
            tui.dispatch_key(&mut screen.app, Event::Key(KeyEvent::from(code)))
        {
            screen.runtime.update(&mut screen.app, Msg::Command(cmd));
        }
        let (hits, lines) = screen.render_with_editors(80, tui.editors());
        tui.set_hits(hits);
        assert_eq!(screen.app.panel(), panel);
        frame = lines.join("\n");
    }
    frame
}

#[test]
fn local_cursor_never_measures_the_concealed_session_draft() {
    let (mut screen, mut tui, _) = notes_editor("@[é](url)");
    let frame = notes_keys(&mut screen, &mut tui, "abc");
    assert!(frame.contains("mention"), "{frame}");
    assert_eq!(screen.lua("=naive.ui.draft_cursor() == nil"), "true");
}

#[test]
fn local_failed_find_does_not_dispatch_the_argument_as_a_shortcut() {
    let (mut screen, mut tui, panel) = notes_editor("");
    notes_keys(&mut screen, &mut tui, "abc\x1bf:");
    assert!(screen.app.float().is_none());
    assert_eq!(screen.app.panel(), panel);
    assert_eq!(screen.app.mode(), Mode::Normal);
}

#[test]
fn local_repeat_replays_multiline_edits() {
    let (mut screen, mut tui, _) = notes_editor("");
    notes_keys(&mut screen, &mut tui, "first\x1boabc\x1b.");
    assert_eq!(
        tui.editors().vim(&screen.app).unwrap().text(),
        "first\nabc\nabc"
    );
}

#[test]
fn local_mode_transitions_refresh_the_root() {
    let (mut screen, mut tui, _) = notes_editor("");
    for (keys, label) in [
        ("abc", "Notes-insert"),
        ("\x1b", "Notes-normal"),
        ("i", "Notes-insert"),
        ("\x1b", "Notes-normal"),
        ("o", "Notes-insert"),
        ("\x1b", "Notes-normal"),
        ("k0cw", "Notes-insert"),
    ] {
        let frame = notes_keys(&mut screen, &mut tui, keys);
        assert!(frame.contains(label), "{frame}");
    }
}

#[test]
fn local_vim_normal_mapping_overrides_delete_without_editing_the_draft() {
    let (mut screen, mut tui, panel) = notes_editor("keep draft");
    screen.lua(
        r#"
        calls = 0
        naive.keymap.set("n", "x", function(ctx)
          calls = calls + 1
          mapped_text = ctx.text
        end)
    "#,
    );
    notes_keys(&mut screen, &mut tui, "notes\x1bx");
    assert_eq!(screen.lua("=calls"), "1");
    assert_eq!(screen.lua("=mapped_text"), "\"notes\"");
    assert!(matches!(&screen.app.panels.get(panel).unwrap().input(),
        Some(naive_client::InputBuffer::Local(text)) if text == "notes"));
    assert_eq!(screen.app.current().unwrap().draft, "keep draft");
}

#[test]
fn local_vim_mapping_expands_keys_into_the_focused_panel() {
    let (mut screen, mut tui, _) = notes_editor("keep draft");
    screen.lua(r#"naive.keymap.set("n", "Q", "ciwnew")"#);
    let frame = notes_keys(&mut screen, &mut tui, "old\x1bQ");
    assert!(frame.contains("Notes-insert"), "{frame}");
    assert_eq!(tui.editors().vim(&screen.app).unwrap().text(), "new");
    notes_keys(&mut screen, &mut tui, "\x1bu");
    assert_eq!(tui.editors().vim(&screen.app).unwrap().text(), "old");
    assert_eq!(screen.app.current().unwrap().draft, "keep draft");
}

#[test]
fn named_mapping_precedes_local_vim_motion() {
    let (mut screen, mut tui, _) = notes_editor("keep draft");
    screen.lua(r#"naive.keymap.set("n", "<Up>", "<Cmd>quit<CR>")"#);
    notes_keys(&mut screen, &mut tui, "notes\x1b");
    let crate::Dispatch::Return(Some(cmd)) =
        tui.dispatch_key(&mut screen.app, Event::Key(KeyEvent::from(KeyCode::Up)))
    else {
        panic!("expected command from <Up> mapping");
    };
    assert!(
        screen
            .runtime
            .update(&mut screen.app, Msg::Command(cmd))
            .effects
            .contains(&naive_client::Effect::Quit)
    );
}
