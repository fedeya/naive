use super::*;
use crossterm::event::KeyEvent;
use naive_client::{Msg, TerminalSplit};
use naive_runtime::{Runtime, config::Source};
use tokio::time::timeout;

fn setup() -> (App, Runtime, Tui, mpsc::Sender<Input>) {
    setup_with(Source::Bundled)
}

fn setup_with(source: Source) -> (App, Runtime, Tui, mpsc::Sender<Input>) {
    let config = source.load().unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    app.open("/one".into());
    app.open("/two".into());
    let (tx, rx) = mpsc::channel(32);
    let mut tui = Tui::new(rx);
    tui.attach_view(
        1,
        View {
            size: ratatui::layout::Size::new(110, 30),
            cell: None,
            directory: "/".into(),
            notice: None,
            clipboard: mpsc::channel(1).0,
            close: tokio::sync::oneshot::channel().0,
        },
    );
    let mut runtime = config.runtime;
    tui.draw(&mut app, &mut runtime);
    (app, runtime, tui, tx)
}

fn press(tx: &mpsc::Sender<Input>, code: KeyCode, modifiers: KeyModifiers) {
    let event = Event::Key(KeyEvent::new(code, modifiers));
    tx.try_send(Input::Event(1, event)).ok().unwrap();
}

fn prefix(tx: &mpsc::Sender<Input>) {
    press(tx, KeyCode::Char('a'), KeyModifiers::CONTROL);
}

fn key(tx: &mpsc::Sender<Input>, code: KeyCode) {
    press(tx, code, KeyModifiers::NONE);
}

async fn next(tui: &mut Tui, app: &mut App) -> Option<Command> {
    timeout(Duration::from_secs(2), tui.next_command(app))
        .await
        .unwrap()
}

#[tokio::test]
async fn repeatable_prefix_keys_expire_and_forward_the_next_character() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    prefix(&tx);
    key(&tx, KeyCode::Char('h'));
    let first = next(&mut tui, &mut app).await.unwrap();
    tui.draw(&mut app, &mut runtime);
    key(&tx, KeyCode::Char('h'));
    assert_eq!(next(&mut tui, &mut app).await, Some(first));
    *tui.repeat_until() = Some(Instant::now());
    key(&tx, KeyCode::Char('h'));
    let edit = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(edit));
    assert_eq!(app.current().unwrap().draft, "h");
}

#[tokio::test]
async fn control_chord_ends_prefix_repeat_and_runs_its_own_mapping() {
    let (mut app, _runtime, mut tui, tx) = setup();
    app.keymap
        .set_binding("<C-h>", Some(naive_client::Binding::Callback(999)))
        .unwrap();
    prefix(&tx);
    press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL);
    let first = next(&mut tui, &mut app).await.unwrap();
    key(&tx, KeyCode::Char('h'));
    assert_eq!(next(&mut tui, &mut app).await, Some(first));
    press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL);
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Callback(999)));
    assert!(tui.repeat_until().is_none());
}

#[tokio::test]
async fn ctrl_c_cancels_editing_before_running_a_custom_normal_binding() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    app.keymap
        .set_binding("<C-c>", Some(naive_client::Binding::Callback(999)))
        .unwrap();
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    press(&tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Normal));
    app.dispatch(Command::Normal);
    tui.draw(&mut app, &mut runtime);
    press(&tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Callback(999)));
}

#[tokio::test]
async fn global_prefix_uses_its_own_map_and_preserves_insert_on_cancel() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    app.keymap = naive_client::Keymap::new(',');
    app.keymap.prefix = Some('g');
    app.keymap
        .set_binding("<leader>ab", Some(naive_client::Binding::Callback(1)))
        .unwrap();
    app.keymap
        .set_binding("<prefix>ab", Some(naive_client::Binding::Callback(2)))
        .unwrap();
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    press(&tx, KeyCode::Char('g'), KeyModifiers::CONTROL);
    key(&tx, KeyCode::Char('a'));
    key(&tx, KeyCode::Esc);
    key(&tx, KeyCode::Char('x'));
    let edit = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(edit));
    assert_eq!(app.mode(), Mode::Insert);
    assert_eq!(app.current().unwrap().draft, "x");
    press(&tx, KeyCode::Char('g'), KeyModifiers::CONTROL);
    key(&tx, KeyCode::Char('a'));
    key(&tx, KeyCode::Char('b'));
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Callback(2)));
}

#[cfg(unix)]
#[tokio::test]
async fn tab_previews_and_pickers_return_to_the_same_pty() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, mut rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: ["/bin/sh", "-c", "stty raw -echo; printf R; exec cat"]
            .map(Into::into)
            .into(),
    };
    tui.open_terminal(
        &mut app,
        spec.clone(),
        TerminalPlacement::Reuse,
        None,
        output,
    );
    let ready = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.bytes(), b"R");
    tui.terminal_output(&mut app, ready);
    tui.draw(&mut app, &mut runtime);
    tui.appearance.key_preview_delay = Duration::ZERO;
    prefix(&tx);
    assert_eq!(next(&mut tui, &mut app).await, None);
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().prefix_visible);
    assert!(tui.pictures().borrow().terminal_keys);
    key(&tx, KeyCode::Char('s'));
    let open = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(open));
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits().dialog.is_some());
    assert!(!tui.pictures().borrow().terminal_keys);
    tui.appearance.key_preview_delay = Duration::from_millis(300);
    prefix(&tx);
    key(&tx, KeyCode::Esc);
    for _ in 0..2 {
        key(&tx, KeyCode::Esc);
        let esc = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(esc));
        tui.draw(&mut app, &mut runtime);
    }
    assert!(app.float().is_none());
    assert_eq!(app.focused_terminal().map(|t| &t.spec), Some(&spec));
    assert!(tui.pictures().borrow().terminal_keys);

    press(&tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
    prefix(&tx);
    key(&tx, KeyCode::Char('?'));
    prefix(&tx);
    prefix(&tx);
    key(&tx, KeyCode::Char('x'));
    prefix(&tx);
    key(&tx, KeyCode::Char(' '));
    let alt = next(&mut tui, &mut app).await.unwrap();
    assert!(matches!(alt, Command::Callback(_)));
    runtime.update(&mut app, Msg::Command(alt));
    tui.draw(&mut app, &mut runtime);
    assert!(app.focused_terminal().is_none());
    assert_eq!(app.terminals()[0].spec, spec);

    let mut bytes = Vec::new();
    while bytes.len() < 3 {
        let chunk = timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!chunk.bytes().is_empty());
        bytes.extend(chunk.into_bytes());
    }
    assert_eq!(bytes, b"\x03\x01x");
}

#[cfg(unix)]
#[tokio::test]
async fn captured_split_uses_the_last_row_and_only_routes_chords_with_neighbors() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, mut rx) = mpsc::channel(8);
    let chat = app.panel();
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: ["/bin/sh", "-c", "stty raw -echo; printf R; exec cat"]
            .map(Into::into)
            .into(),
    };
    let split = TerminalSplit {
        target: chat,
        side_by_side: true,
    };
    tui.open_terminal(
        &mut app,
        spec,
        TerminalPlacement::Split(split),
        None,
        output,
    );
    tui.draw(&mut app, &mut runtime);
    let terminal = app.panel();
    let area = tui
        .hits()
        .panels
        .iter()
        .find(|(id, _)| *id == terminal)
        .unwrap()
        .1;
    let mut ready = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.bytes(), b"R");
    ready = TerminalOutput::new(ready.id(), b"\x1b[999;1HX".to_vec());
    tui.terminal_output(&mut app, ready);
    tui.draw(&mut app, &mut runtime);
    let last = (area.x, area.bottom() - 1);
    assert_eq!(tui.pictures().borrow().buffer()[last].symbol(), "X");

    press(&tx, KeyCode::Char('l'), KeyModifiers::CONTROL);
    press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL);
    let cmd = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(cmd));
    assert_eq!(app.panel(), chat);
    tui.draw(&mut app, &mut runtime);
    assert_eq!(tui.pictures().borrow().buffer()[last].symbol(), "X");
    let echo = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echo.bytes(), b"\x0c");

    press(&tx, KeyCode::Char('l'), KeyModifiers::CONTROL);
    let enter = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(enter));
    assert_eq!(app.panel(), terminal);
    assert_eq!(app.mode(), Mode::Terminal);
}

#[cfg(unix)]
#[tokio::test]
async fn zoom_from_a_captured_split_keeps_typing_in_the_terminal() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, _rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: vec!["/bin/cat".into()],
    };
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: true,
    };
    tui.open_terminal(
        &mut app,
        spec,
        TerminalPlacement::Split(split),
        None,
        output,
    );
    tui.draw(&mut app, &mut runtime);
    let id = app.panel();
    let width = |tui: &Tui| {
        tui.hits()
            .panels
            .iter()
            .find(|(panel, _)| *panel == id)
            .unwrap()
            .1
            .width
    };
    let before = width(&tui);
    prefix(&tx);
    key(&tx, KeyCode::Char('w'));
    key(&tx, KeyCode::Char('z'));
    let zoom = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(zoom));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.mode(), Mode::Terminal);
    assert_eq!(app.panel(), id);
    assert!(width(&tui) > before);
}

#[cfg(unix)]
#[tokio::test]
async fn identical_shell_tabs_route_input_output_and_exit_by_resource() {
    use naive_client::Effect;
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, mut rx) = mpsc::channel(16);
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    for code in [KeyCode::Char('a'), KeyCode::Char('b'), KeyCode::Left] {
        key(&tx, code);
        if let Some(edit) = next(&mut tui, &mut app).await {
            runtime.update(&mut app, Msg::Command(edit));
        }
        tui.draw(&mut app, &mut runtime);
    }
    let mut ids = Vec::new();
    for _ in 0..2 {
        prefix(&tx);
        key(&tx, KeyCode::Char('c'));
        let cmd = next(&mut tui, &mut app).await.unwrap();
        let [effect]: [Effect; 1] = runtime
            .update(&mut app, Msg::Command(cmd))
            .effects
            .try_into()
            .unwrap();
        let effect = match effect {
            Effect::Open(serial, path) => {
                let [resolved]: [Effect; 1] = runtime
                    .update(&mut app, Msg::Resolved(serial, Ok(path)))
                    .effects
                    .try_into()
                    .unwrap();
                resolved
            }
            other => other,
        };
        let Effect::Terminal(mut spec, TerminalPlacement::Window) = effect else {
            panic!("unexpected effect {effect:?}")
        };
        assert_eq!(spec.cwd.to_str(), Some("/two"));
        spec.cwd = std::env::temp_dir();
        spec.argv = ["/bin/sh", "-c", "stty raw -echo; printf R; exec cat"]
            .map(Into::into)
            .into();
        tui.open_terminal(
            &mut app,
            spec,
            TerminalPlacement::Window,
            None,
            output.clone(),
        );
        tui.draw(&mut app, &mut runtime);
        assert!(tui.pictures().borrow().terminal_keys);
        let ready = timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ready.bytes(), b"R");
        ids.push(ready.id());
        assert!(tui.terminal_output(&mut app, ready));
    }
    assert_ne!(ids[0], ids[1]);
    assert_eq!(tui.terminal_children().len(), 2);
    for (index, ch) in [(1, 'x'), (0, 'y')] {
        key(&tx, KeyCode::Char(ch));
        prefix(&tx);
        key(&tx, KeyCode::Char('L'));
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        tui.draw(&mut app, &mut runtime);
        let chunk = timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(chunk.id(), ids[index]);
        assert_eq!(chunk.bytes(), [ch as u8]);
        assert!(!tui.terminal_output(&mut app, chunk));
    }
    let rect = tui.hits()
        .targets
        .iter()
        .find(|(_, command)| matches!(command, Command::Activate(id, Some(naive_client::ItemId::Integer(0))) if app.panels.get(*id).is_some_and(|panel| panel.local_key() == Some("tabs"))))
        .unwrap()
        .0;
    tx.try_send(Input::Event(
        1,
        Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }),
    ))
    .ok()
    .unwrap();
    let cmd = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(cmd));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.mode(), Mode::Insert);
    assert!(!tui.pictures().borrow().terminal_keys);
    key(&tx, KeyCode::Char('x'));
    let edit = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(edit));
    assert_eq!(app.current().unwrap().draft, "axb");
    tui.terminal_output(&mut app, TerminalOutput::new(ids[0], vec![]));
    assert_eq!(tui.terminal_children().len(), 1);
    assert_eq!(app.terminal_windows().count(), 1);
    assert!(
        tui.terminal_children()
            .contains_key(&ResourceId::Terminal(ids[1]))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn creating_a_tab_from_a_reusable_shell_keeps_the_existing_shell_one_switch_away() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, _rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: vec!["/bin/cat".into()],
    };
    for placement in [TerminalPlacement::Reuse, TerminalPlacement::Window] {
        tui.open_terminal(&mut app, spec.clone(), placement, None, output.clone());
        tui.draw(&mut app, &mut runtime);
    }
    assert_eq!(app.terminal_windows().count(), 2);
    assert_eq!(app.terminals().len(), 2);
    let original = app.terminals()[1].resource;
    prefix(&tx);
    key(&tx, KeyCode::Char('L'));
    let cmd = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(cmd));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, original);
    assert_eq!(app.mode(), Mode::Terminal);
    runtime
        .run_action(&mut app, "naive.eval", "run", "naive.terminals.toggle()")
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    assert!(app.terminal_layout());
    assert_ne!(app.window_terminal(app.panel()).unwrap().resource, original);
    runtime
        .run_action(&mut app, "naive.eval", "run", "naive.terminals.toggle()")
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    assert!(app.terminal_layout());
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, original);
}

#[tokio::test]
async fn insert_sequences_preserve_literal_input_and_use_vim_escape() {
    let (mut app, _, mut tui, tx) = setup();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
        naive.keymap.set("i", "jk", "<Esc>")
        naive.keymap.set("i", "zz", "<Esc>")
        naive.keymap.del("i", "zz")
        naive.keymap.set("i", "界x", function() naive.notify("matched") end)
    "#,
    )
    .unwrap();
    let config = Source::Explicit(file).load().unwrap();
    app.keymap = config.keymap;
    let mut runtime = config.runtime;
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    tx.try_send(Input::Event(1, Event::Paste("jk".into())))
        .ok()
        .unwrap();
    for ch in "zz界xjajjk".chars() {
        key(&tx, KeyCode::Char(ch));
    }
    for expected in ["jk", "jkz", "jkzz", "matched", "jkzzj", "jkzzja", "jkzzjaj"] {
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        assert_eq!(app.mode(), Mode::Insert);
        tui.draw(&mut app, &mut runtime);
        if expected == "matched" {
            let screen: String = tui
                .pictures()
                .borrow()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(screen.contains("matched"));
        } else {
            assert_eq!(app.current().unwrap().draft, expected);
        }
    }
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Normal));
    app.dispatch(Command::Normal);
    key(&tx, KeyCode::Char('u'));
    let undo = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(undo));
    assert!(app.current().unwrap().draft.is_empty());
}

#[tokio::test]
async fn pending_insert_text_flushes_on_timeout_and_before_an_edit() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    app.keymap
        .set_insert("jk", Some(naive_client::InsertAction::Escape))
        .unwrap();
    app.keymap.insert_timeout = Duration::from_millis(20);
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    key(&tx, KeyCode::Char('j'));
    let cmd = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(cmd));
    assert_eq!(app.current().unwrap().draft, "j");
    key(&tx, KeyCode::Char('k'));
    key(&tx, KeyCode::Char('j'));
    key(&tx, KeyCode::Backspace);
    for expected in ["jk", "jkj", "jk"] {
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        assert_eq!(app.current().unwrap().draft, expected);
        assert_eq!(app.mode(), Mode::Insert);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_split_learns_about_focus_and_drags_and_scrolls_from_the_keyboard() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, mut rx) = mpsc::channel(8);
    let modes = r"stty raw -echo; printf '\033[?1004h\033[?1002h\033[?1006h'; exec cat";
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: ["/bin/sh", "-c", modes].map(Into::into).into(),
    };
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: true,
    };
    let placement = TerminalPlacement::Split(split);
    tui.open_terminal(&mut app, spec, placement, None, output);
    tui.draw(&mut app, &mut runtime);
    let ready = rx.recv().await.unwrap();
    let id = ready.id();
    tui.terminal_output(&mut app, ready);

    let panel = app.panel();
    let area = tui
        .hits()
        .panels
        .iter()
        .find(|(p, _)| *p == panel)
        .unwrap()
        .1;
    let mouse = |kind, column, row| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let left = MouseButton::Left;
    for (event, expected) in [
        (Event::FocusLost, "\x1b[O"),
        (Event::FocusGained, "\x1b[I"),
        (
            mouse(MouseEventKind::Down(left), area.x + 2, area.y + 1),
            "\x1b[<0;3;2M",
        ),
        (
            mouse(MouseEventKind::Up(left), 0, area.y + 1),
            "\x1b[<0;1;2m",
        ),
    ] {
        let focus_change = matches!(event, Event::FocusLost | Event::FocusGained);
        tx.try_send(Input::Event(1, event)).ok().unwrap();
        if focus_change {
            assert!(next(&mut tui, &mut app).await.is_none());
            tui.draw(&mut app, &mut runtime);
        }
        let echo = tokio::select! {
            echo = rx.recv() => echo.unwrap(),
            command = tui.next_command(&mut app) => panic!("unexpected {command:?}"),
        };
        assert_eq!(String::from_utf8(echo.into_bytes()).unwrap(), expected);
    }
    tx.try_send(Input::Event(1, Event::FocusLost)).ok().unwrap();
    assert!(next(&mut tui, &mut app).await.is_none());
    tui.draw(&mut app, &mut runtime);
    key(&tx, KeyCode::Char('x'));
    let mut echo = Vec::new();
    while !echo.ends_with(b"x") {
        tokio::select! {
            chunk = rx.recv() => echo.extend(chunk.unwrap().into_bytes()),
            command = tui.next_command(&mut app) => {
                assert!(command.is_none());
                tui.draw(&mut app, &mut runtime);
            }
        }
    }
    assert_eq!(echo, b"\x1b[O\x1b[Ix");

    press(&tx, KeyCode::Char('\\'), KeyModifiers::CONTROL);
    press(&tx, KeyCode::Char('n'), KeyModifiers::CONTROL);
    let leave = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(leave));
    let lines: String = (1..100).map(|n| format!("line {n}\r\n")).collect();
    let bytes = lines.into_bytes();
    tui.terminal_output(&mut app, TerminalOutput::new(id, bytes));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(rx.recv().await.unwrap().bytes(), b"\x1b[O");
    let first = |tui: &Tui| -> String {
        let pictures = tui.pictures();
        let picture = pictures.borrow();
        (area.x..area.x + 8)
            .map(|x| picture.buffer()[(x, area.y)].symbol().to_owned())
            .collect()
    };
    let live = first(&tui);
    for (keys, expected) in [("gg", "line 1  "), ("j", "line 2  "), ("G", &live)] {
        for ch in keys.chars() {
            let modifiers = if ch == 'G' {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            press(&tx, KeyCode::Char(ch), modifiers);
        }
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        for (id, scroll) in runtime.take_terminal_scrolls() {
            tui.scroll_terminal(&app, id, scroll);
        }
        tui.draw(&mut app, &mut runtime);
        assert_eq!(first(&tui), expected);
    }
    for (code, expected) in [
        (KeyCode::Home, "line 1  "),
        (KeyCode::Down, "line 2  "),
        (KeyCode::End, &live),
    ] {
        key(&tx, code);
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        for (id, scroll) in runtime.take_terminal_scrolls() {
            tui.scroll_terminal(&app, id, scroll);
        }
        tui.draw(&mut app, &mut runtime);
        assert_eq!(first(&tui), expected);
    }
    tui.terminal_output(&mut app, TerminalOutput::new(id, b"\x1b[?1002l".to_vec()));
    for kind in [MouseEventKind::ScrollUp, MouseEventKind::ScrollDown] {
        tx.try_send(Input::Event(1, mouse(kind, area.x, area.y)))
            .ok()
            .unwrap();
        assert!(next(&mut tui, &mut app).await.is_none());
        tui.draw(&mut app, &mut runtime);
        assert_eq!(first(&tui) == live, kind == MouseEventKind::ScrollDown);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn dragging_over_a_program_without_mouse_support_selects_its_unwrapped_lines() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, _rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: vec!["/bin/cat".into()],
    };
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: true,
    };
    let left = MouseButton::Left;
    for placement in [TerminalPlacement::Split(split), TerminalPlacement::Window] {
        tui.open_terminal(&mut app, spec.clone(), placement, None, output.clone());
        tui.draw(&mut app, &mut runtime);
        let ResourceId::Terminal(id) = app.terminals()[0].resource else {
            unreachable!()
        };
        let panel = app.panel();
        let area = tui
            .hits()
            .panels
            .iter()
            .find(|(p, _)| *p == panel)
            .unwrap()
            .1;
        let width = usize::from(area.width);
        let long = format!("{}  {}界tail", "x".repeat(width - 2), "y".repeat(width - 1));
        let bytes = format!("\x1b[H\x1b[2J{long}\r\nnext\r\n").into_bytes();
        tui.terminal_output(&mut app, TerminalOutput::new(id, bytes));
        tui.draw(&mut app, &mut runtime);
        let mouse = |kind, column, row| {
            let event = MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            tx.try_send(Input::Event(1, Event::Mouse(event)))
                .ok()
                .unwrap();
        };
        mouse(MouseEventKind::Down(left), area.x, area.y);
        mouse(MouseEventKind::Drag(left), area.x + 3, area.y + 3);
        assert_eq!(next(&mut tui, &mut app).await, None);
        tui.draw(&mut app, &mut runtime);
        mouse(MouseEventKind::Up(left), area.x + 3, area.y + 3);
        let text = format!("{long}\nnext");
        let selected = next(&mut tui, &mut app).await;
        assert_eq!(selected, Some(Command::SelectText(text)));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn expression_mappings_follow_the_foreground_program_of_the_same_pty() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    let mapping = r#"
        naive.keymap.set("t", "<C-h>", function()
          if naive.terminals.current().process ~= "head" then
            return function() naive.panels.focus("left") end
          end
        end, { expr = true })
    "#;
    std::fs::write(&file, mapping).unwrap();
    let (mut app, mut runtime, mut tui, tx) = setup_with(Source::Explicit(file));
    let chat = app.panel();
    let (output, mut rx) = mpsc::channel(8);
    let script = "stty raw -echo; set -m; head -c 1; cat";
    let spec = TerminalSpec {
        host: None,
        cwd: std::env::temp_dir(),
        argv: ["/bin/sh", "-c", script].map(Into::into).into(),
    };
    let split = TerminalSplit {
        target: chat,
        side_by_side: true,
    };
    let placement = TerminalPlacement::Split(split);
    tui.open_terminal(&mut app, spec, placement, None, output);
    tui.draw(&mut app, &mut runtime);

    async fn running(app: &App, name: &str) {
        let process = || app.focused_terminal().unwrap().process();
        let wait = async {
            while process().as_deref() != Some(name) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let done = timeout(Duration::from_secs(5), wait).await;
        assert!(done.is_ok(), "expected {name}, found {:?}", process());
    }
    running(&app, "head").await;
    let terminal = app.panel();
    let resource = app.focused_terminal().unwrap().resource;
    runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            "naive.windows.open(naive.sessions.list({active=true})[1].conversation, {tab=true})",
        )
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    assert!(!app.terminal_visible(resource));
    assert_eq!(app.terminals().len(), 1);
    runtime
        .run_action(&mut app, "naive.eval", "run", "naive.tabs.select(1)")
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.panel(), terminal);
    assert!(app.terminal_visible(resource));
    assert_eq!(app.mode(), Mode::Terminal);
    running(&app, "head").await;
    press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL);
    let idle = timeout(Duration::from_millis(50), tui.next_command(&mut app)).await;
    assert!(idle.is_err(), "Naive took the key: {idle:?}");
    let echo = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert_eq!(echo.unwrap().bytes(), b"\x08");

    running(&app, "cat").await;
    press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL);
    let move_left = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(move_left));
    assert_eq!(app.panel(), chat);
}

#[tokio::test]
async fn f12_restores_a_window_opened_maximized() {
    check_maximized_tab(false).await;
}

#[tokio::test]
async fn f12_restores_a_window_placed_maximized() {
    check_maximized_tab(true).await;
}

async fn check_maximized_tab(place: bool) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
        local W = naive.windows
        naive.keymap.set("n", "O", function() W.open(W.current().resource, { maximized = true }) end)
        naive.keymap.set("n", "S", function() W.split("right") end)
        naive.keymap.set("n", "M", function() W.place(W.current().id, { maximized = true }) end)
    "#,
    )
    .unwrap();
    let (mut app, mut runtime, mut tui, tx) = setup_with(Source::Explicit(file));
    app.dispatch(Command::Normal);
    tui.draw(&mut app, &mut runtime);
    let chat = app.panel();
    let visible = |tui: &Tui| tui.hits().panels.iter().any(|(id, _)| *id == chat);
    assert!(visible(&tui));
    for ch in if place { "SM" } else { "O" }.chars() {
        key(&tx, KeyCode::Char(ch));
        let cmd = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(cmd));
        tui.draw(&mut app, &mut runtime);
    }
    let view = app.panel();
    assert_ne!(view, chat);
    assert!(!visible(&tui));
    show_shell_tab(&mut app, &mut runtime, &mut tui);
    key(&tx, KeyCode::F(12));
    let toggle = next(&mut tui, &mut app).await.unwrap();
    assert!(matches!(toggle, Command::Callback(_)));
    runtime.update(&mut app, Msg::Command(toggle));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.panel(), view);
    assert!(!visible(&tui), "F12 exposed the hidden sibling");
    prefix(&tx);
    key(&tx, KeyCode::Char('z'));
    let zoom = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(zoom));
    tui.draw(&mut app, &mut runtime);
    assert!(visible(&tui));
}

fn show_shell_tab(app: &mut App, runtime: &mut Runtime, tui: &mut Tui) {
    app.show_new_terminal(
        14,
        TerminalSpec {
            host: Some("studio".into()),
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Window,
    )
    .unwrap();
    runtime.update(app, Msg::Wake);
    tui.draw(app, runtime);
    assert_eq!(app.mode(), Mode::Terminal);
}

fn attaching_terminal() -> (App, Runtime, Tui, mpsc::Sender<Input>) {
    let (mut app, mut runtime, mut tui, tx) = setup();
    show_shell_tab(&mut app, &mut runtime, &mut tui);
    assert!(app.focused_terminal().is_some());
    assert!(!tui.awaiting_terminal(&app));
    tui.begin_terminal_attach(14);
    (app, runtime, tui, tx)
}

#[tokio::test]
async fn attaching_mount_keeps_input_in_order_and_runs_global_bindings_immediately() {
    let (mut app, _runtime, mut tui, tx) = attaching_terminal();
    app.keymap
        .set_binding("<prefix>x", Some(naive_client::Binding::Callback(999)))
        .unwrap();
    for ch in "echo ".chars() {
        key(&tx, KeyCode::Char(ch));
    }
    tx.try_send(Input::Event(1, Event::Paste("one ".into())))
        .ok()
        .unwrap();
    prefix(&tx);
    key(&tx, KeyCode::Char('x'));
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Callback(999)));
    let (commands, mut rx) = mpsc::unbounded_channel();
    tui.attach_terminal(&mut app, 15, tui.terminal_size(), commands.clone(), &[])
        .unwrap();
    assert!(rx.is_empty());
    tui.attach_terminal(&mut app, 14, tui.terminal_size(), commands, &[])
        .unwrap();
    for ch in "two".chars() {
        key(&tx, KeyCode::Char(ch));
    }
    key(&tx, KeyCode::Enter);
    key(&tx, KeyCode::F(12));
    assert!(matches!(
        next(&mut tui, &mut app).await,
        Some(Command::Callback(_))
    ));
    let mut input = Vec::new();
    while let Ok(command) = rx.try_recv() {
        let TerminalCommand::Write(14, bytes) = command else {
            panic!()
        };
        input.extend(bytes);
    }
    assert_eq!(input, b"echo one two\r");
}

#[tokio::test]
async fn stalled_mount_discards_terminal_input_on_detach_but_accepts_navigation() {
    for end in ["failure", "exit", "detach"] {
        let (mut app, _runtime, mut tui, tx) = attaching_terminal();
        key(&tx, KeyCode::Char('i'));
        tx.try_send(Input::Event(1, Event::Paste("private".into())))
            .ok()
            .unwrap();
        key(&tx, KeyCode::Enter);
        key(&tx, KeyCode::F(12));
        assert!(matches!(
            next(&mut tui, &mut app).await,
            Some(Command::Callback(_))
        ));
        let (commands, rx) = mpsc::unbounded_channel();
        match end {
            "failure" => assert!(
                tui.attach_terminal(
                    &mut app,
                    14,
                    tui.terminal_size(),
                    commands.clone(),
                    b"bad snapshot"
                )
                .is_err()
            ),
            "exit" => {
                tui.feed_terminal(&mut app, 14, vec![]);
            }
            _ => tui.detach_terminal(14),
        }
        tui.attach_terminal(&mut app, 14, tui.terminal_size(), commands, &[])
            .unwrap();
        assert!(rx.is_empty());
        assert!(app.current().unwrap().draft.is_empty());
    }
}

#[tokio::test]
async fn terminal_sequences_resolve_or_replay_the_original_bytes() {
    for first in ['4', '\\'] {
        let (mut app, mut runtime, mut tui, tx) = attaching_terminal();
        press(&tx, KeyCode::Char(first), KeyModifiers::CONTROL);
        press(&tx, KeyCode::Char('n'), KeyModifiers::CONTROL);
        let normal = next(&mut tui, &mut app).await.unwrap();
        runtime.update(&mut app, Msg::Command(normal));
        assert_eq!(app.mode(), Mode::Normal);
        app.dispatch(Command::EnterTerminal(app.panel()));
        press(&tx, KeyCode::Char(first), KeyModifiers::CONTROL);
        press(&tx, KeyCode::Char('5'), KeyModifiers::CONTROL);
        key(&tx, KeyCode::F(12));
        assert!(matches!(
            next(&mut tui, &mut app).await,
            Some(Command::Callback(_))
        ));
        let (commands, mut rx) = mpsc::unbounded_channel();
        tui.attach_terminal(&mut app, 14, tui.terminal_size(), commands, &[])
            .unwrap();
        let mut bytes = vec![];
        while let Ok(TerminalCommand::Write(14, data)) = rx.try_recv() {
            bytes.extend(data);
        }
        assert_eq!(bytes, [28, 29]);
    }
}

#[tokio::test]
async fn modified_control_keys_do_not_trigger_normal_or_terminal_bindings() {
    let (mut app, _runtime, mut tui, tx) = attaching_terminal();
    app.keymap
        .set_terminal("<C-h>", Some(naive_client::Binding::Callback(999)))
        .unwrap();
    app.keymap
        .set_binding("<C-h>", Some(naive_client::Binding::Callback(999)))
        .unwrap();
    for extra in [KeyModifiers::SHIFT, KeyModifiers::SUPER] {
        press(&tx, KeyCode::Char('h'), KeyModifiers::CONTROL | extra);
    }
    key(&tx, KeyCode::F(12));
    assert!(matches!(
        next(&mut tui, &mut app).await,
        Some(Command::Callback(_))
    ));
    assert_eq!(tui.attaching()[&ResourceId::Terminal(14)].len(), 2);
    app.dispatch(Command::Normal);
    assert_eq!(app.mode(), Mode::Normal);
    for extra in [KeyModifiers::SHIFT, KeyModifiers::SUPER] {
        let event = Event::Key(KeyEvent::new(
            KeyCode::Char('h'),
            KeyModifiers::CONTROL | extra,
        ));
        assert_eq!(
            input::command(&app, tui.hits(), &mut Default::default(), &event),
            None
        );
    }
}

#[tokio::test]
async fn terminal_control_six_and_caret_are_aliases() {
    let (mut app, _runtime, mut tui, tx) = attaching_terminal();
    for (binding, ch) in [("<C-^>", '6'), ("<C-6>", '^')] {
        app.keymap
            .set_terminal(binding, Some(naive_client::Binding::Callback(777)))
            .unwrap();
        press(&tx, KeyCode::Char(ch), KeyModifiers::CONTROL);
        key(&tx, KeyCode::F(12));
        assert_eq!(next(&mut tui, &mut app).await, Some(Command::Callback(777)));
        assert!(matches!(
            next(&mut tui, &mut app).await,
            Some(Command::Callback(_))
        ));
        app.keymap.set_terminal(binding, None).unwrap();
    }
}

#[tokio::test]
async fn terminal_mismatch_replays_only_the_prefix_and_retries_the_key() {
    let (mut app, mut runtime, mut tui, tx) = attaching_terminal();
    press(&tx, KeyCode::Char('\\'), KeyModifiers::CONTROL);
    key(&tx, KeyCode::F(12));
    assert!(matches!(
        next(&mut tui, &mut app).await,
        Some(Command::Callback(_))
    ));
    let (commands, mut rx) = mpsc::unbounded_channel();
    tui.attach_terminal(&mut app, 14, tui.terminal_size(), commands, &[])
        .unwrap();
    press(&tx, KeyCode::Char('\\'), KeyModifiers::CONTROL);
    press(&tx, KeyCode::Char('\\'), KeyModifiers::CONTROL);
    press(&tx, KeyCode::Char('n'), KeyModifiers::CONTROL);
    let normal = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(normal));
    assert_eq!(app.mode(), Mode::Normal);
    let mut bytes = vec![];
    while let Ok(TerminalCommand::Write(14, data)) = rx.try_recv() {
        bytes.extend(data);
    }
    assert_eq!(bytes, [28, 28]);
}

#[tokio::test]
async fn named_mappings_precede_vim_motions_in_a_nonempty_draft() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
        for _, key in ipairs({"<Up>", "<Down>", "<Home>", "<End>", "<C-Left>", "<Left>x"}) do
            naive.keymap.set("n", key, "<Cmd>quit<CR>")
        end
    "#,
    )
    .unwrap();
    let (mut app, mut runtime, mut tui, tx) = setup_with(Source::Explicit(file));
    let draft = "first\nsecond";
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: draft.into(),
    });
    app.dispatch(Command::Insert);
    tui.draw(&mut app, &mut runtime);
    key(&tx, KeyCode::Esc);
    let normal = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(normal));
    tui.draw(&mut app, &mut runtime);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(app.panel(), app.panels.prompt());
    assert!(tui.hits().vim.contains(&app.panel()));
    let cursor = tui.editors().vim(&app).unwrap().cursor();
    for code in [KeyCode::Up, KeyCode::Down, KeyCode::Home, KeyCode::End] {
        key(&tx, code);
        let cmd = next(&mut tui, &mut app).await.unwrap();
        assert!(
            runtime
                .update(&mut app, Msg::Command(cmd))
                .effects
                .contains(&naive_client::Effect::Quit),
            "{code:?}"
        );
    }
    press(&tx, KeyCode::Left, KeyModifiers::CONTROL);
    let cmd = next(&mut tui, &mut app).await.unwrap();
    assert!(
        runtime
            .update(&mut app, Msg::Command(cmd))
            .effects
            .contains(&naive_client::Effect::Quit)
    );
    tui.appearance.key_preview_delay = Duration::from_millis(300);
    key(&tx, KeyCode::Left);
    key(&tx, KeyCode::Char('x'));
    let cmd = next(&mut tui, &mut app).await.unwrap();
    assert!(
        runtime
            .update(&mut app, Msg::Command(cmd))
            .effects
            .contains(&naive_client::Effect::Quit)
    );
    assert_eq!(tui.editors().vim(&app).unwrap().cursor(), cursor);
    assert_eq!(app.current().unwrap().draft, draft);
    key(&tx, KeyCode::Char('d'));
    assert_eq!(next(&mut tui, &mut app).await, None);
    key(&tx, KeyCode::Up);
    assert!(
        matches!(next(&mut tui, &mut app).await, Some(Command::SetDraft { text, .. }) if text.is_empty())
    );
}
