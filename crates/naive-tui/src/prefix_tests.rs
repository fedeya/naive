use super::*;
use crossterm::event::KeyEvent;
use naive_client::Msg;
use naive_runtime::{Runtime, config::Source};
use tokio::time::timeout;

fn setup() -> (App, Runtime, Tui, mpsc::Sender<Input>) {
    let config = Source::Bundled.load().unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    app.open("/one".into());
    app.open("/two".into());
    let (tx, rx) = mpsc::channel(32);
    let mut tui = Tui::new(rx);
    tui.screen.attach(
        1,
        View {
            size: ratatui::layout::Size::new(110, 30),
            directory: "/".into(),
            notice: None,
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
async fn global_prefix_uses_the_configured_leader_and_preserves_insert_on_cancel() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    app.keymap = naive_client::Keymap::new(',');
    app.keymap.prefix = Some('g');
    app.keymap.set("<leader>ab", Some("projects.pick")).unwrap();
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
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Pick));
}

#[cfg(unix)]
#[tokio::test]
async fn fullscreen_previews_and_pickers_return_to_the_same_pty() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, mut rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        cwd: std::env::temp_dir(),
        argv: ["/bin/sh", "-c", "stty raw -echo; printf R; exec cat"]
            .map(Into::into)
            .into(),
    };
    tui.open_terminal(&mut app, spec.clone(), None, None, output);
    let ready = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.bytes, b"R");
    tui.terminal_output(&mut app, ready);
    tui.draw(&mut app, &mut runtime);
    tui.appearance.key_preview_delay = Duration::ZERO;
    prefix(&tx);
    assert_eq!(next(&mut tui, &mut app).await, None);
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits.overlay.is_some());
    assert!(tui.pictures().borrow().terminal_keys);
    key(&tx, KeyCode::Char('s'));
    let open = next(&mut tui, &mut app).await.unwrap();
    runtime.update(&mut app, Msg::Command(open));
    tui.draw(&mut app, &mut runtime);
    assert!(tui.hits.dialog.is_some());
    assert!(!tui.pictures().borrow().terminal_keys);
    // The prefix also owns its Escape inside a picker.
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
    assert_eq!(app.terminal(), Some(&spec));
    assert!(tui.pictures().borrow().terminal_keys);

    prefix(&tx);
    key(&tx, KeyCode::Char('?'));
    prefix(&tx);
    prefix(&tx);
    key(&tx, KeyCode::Char('x'));
    prefix(&tx);
    key(&tx, KeyCode::Char(' '));
    assert_eq!(next(&mut tui, &mut app).await, Some(Command::Alternate));
    app.dispatch(Command::Alternate);
    assert!(app.terminal().is_none());
    assert_eq!(app.terminals()[0].spec, spec);

    let mut bytes = Vec::new();
    while bytes.len() < 2 {
        let chunk = timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!chunk.bytes.is_empty());
        bytes.extend(chunk.bytes);
    }
    assert_eq!(bytes, b"\x01x");
}

#[cfg(unix)]
#[tokio::test]
async fn zoom_from_a_captured_split_keeps_typing_in_the_terminal() {
    let (mut app, mut runtime, mut tui, tx) = setup();
    let (output, _rx) = mpsc::channel(8);
    let spec = TerminalSpec {
        cwd: std::env::temp_dir(),
        argv: vec!["/bin/cat".into()],
    };
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: true,
    };
    tui.open_terminal(&mut app, spec, Some(split), None, output);
    tui.draw(&mut app, &mut runtime);
    let id = app.panel();
    let width = |tui: &Tui| {
        tui.hits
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
