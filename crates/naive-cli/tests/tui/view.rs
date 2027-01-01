use super::*;

use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

use naive_client::Binding;
use naive_runtime::{Runtime, config::Source};

fn bundled() -> Runtime {
    Source::Bundled.load().unwrap().runtime
}

/// The bundled workspace with every session in one project, so that the
/// sidebar lists them all.
fn one_project() -> naive_runtime::config::Config {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    let group = "local s = require('naive.sessions'); s.group = function() return 'work', 'work' end; s.older_limit = 30";
    std::fs::write(&file, group).unwrap();
    Source::Explicit(file).load().unwrap()
}

fn draw(frame: &mut Frame, app: &mut App, appearance: Appearance, runtime: &mut Runtime) -> Hits {
    let mut editors = Editors::default();
    render(
        frame,
        app,
        &mut editors,
        Options {
            appearance,
            ..Default::default()
        },
        runtime,
        &mut Default::default(),
        &Default::default(),
    )
}

pub(super) fn passive_text(runtime: &mut Runtime, app: &mut App) -> String {
    let (views, _) = runtime.passive_floats(app, 90, 24, None);
    let mut text = String::new();
    for (_, node) in views.into_iter().flat_map(|v| v.views) {
        if let FloatNode::Text { lines, .. } = node {
            text.extend(lines.into_iter().flat_map(|l| l.spans).map(|s| s.text));
        }
    }
    text
}

/// A picker with this many items, opened by a Lua callback.
pub(super) fn show_picker(app: &mut App, count: usize) -> Runtime {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    let source = format!(
        r#"naive.keymap.set("n", "P", function()
              local items = {{}}
              for i = 1, {count} do items[i] = "Item " .. i end
              naive.ui.select(items, {{ prompt = "Choose project", action = "create" }},
                function(item) naive.notify("chose " .. tostring(item)) end)
            end)"#
    );
    std::fs::write(&file, source).unwrap();
    let mut config = Source::Explicit(file).load().unwrap();
    let mut keys = naive_client::PendingKeys::default();
    let Some(Binding::Callback(id)) = keys.push(&config.keymap, 'P') else {
        panic!("missing mapping")
    };
    app.keymap = config.keymap;
    let open = naive_client::Msg::Command(Command::Callback(id));
    config.runtime.update(app, open);
    config.runtime
}

/// Send an event to the dialog and apply what it asks for.
pub(super) fn float_event(
    app: &mut App,
    runtime: &mut Runtime,
    editors: &mut Editors,
    keys: &mut crate::float::Pending,
    hits: &Hits,
    event: Event,
) {
    let float = app.float().expect("an open dialog");
    if let crate::float::Reply::Command(command) = crate::float::event(
        &app.keymap,
        float,
        hits.dialog.as_ref(),
        keys,
        editors,
        &event,
    ) {
        runtime.update(app, naive_client::Msg::Command(command));
    }
}

#[test]
fn composer_keeps_neutral_padding_and_aligns_the_cursor_across_modes() {
    let palette = &Palette(bundled().theme());
    let mut app = App::default();
    app.open("/project".into());
    let mut runtime = bundled();
    let mut editors = Editors::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    app.dispatch(Command::Insert);
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: "x".into(),
    });
    let mut hits = Hits::default();
    for expected in [
        palette.fg("accent"),
        palette.fg("info"),
        palette.fg("special"),
    ] {
        if expected == palette.fg("info") {
            app.dispatch(Command::Normal);
        } else if expected == palette.fg("special") {
            let key = Event::Key(crossterm::event::KeyCode::Char('v').into());
            editors.vim(&app).unwrap().handle(&mut app, &hits, &key);
        }
        terminal
            .draw(|frame| {
                hits = render(
                    frame,
                    &mut app,
                    &mut editors,
                    Options::default(),
                    &mut runtime,
                    &mut Default::default(),
                    &Default::default(),
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let (_, area) = hits
            .panels
            .iter()
            .find(|(id, _)| *id == app.panel())
            .unwrap();
        assert_eq!(area.height, 4);
        assert_eq!(buffer[(area.x, area.y)].bg, palette.bg("base"));
        let area = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
        let cell = |dy: u16| &buffer[(area.x + 2, area.y + dy)];
        for x in area.left()..area.right() {
            assert_eq!(buffer[(x, area.y)].symbol(), " ");
            assert_eq!(buffer[(x, area.y)].bg, palette.bg("composer"));
            assert_eq!(buffer[(x, area.bottom() - 1)].bg, palette.bg("composer"));
        }
        assert_eq!(cell(1).symbol(), "x");
        assert_eq!(buffer[(0, 15)].bg, expected);
        if app.mode() == Mode::Normal {
            assert_eq!(cell(1).bg, expected);
        } else {
            assert_eq!(cell(1).bg, palette.bg("composer"));
            let cursor = terminal.get_cursor_position().unwrap();
            assert_eq!((cursor.x, cursor.y), (area.x + 3, area.y + 1));
        }
    }
}

fn notes(app: &mut App) -> (Runtime, [naive_client::PanelId; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
        local ui = naive.ui
        local root = ui.root()
        local function note(key)
          local resource = naive.resources.create {render = function()
            return ui.frame { border = "single", title = "Notes",
              ui.scroll {key = key, text = "Read\nb\nc\nd\ne\nf\ng\nh\ni\nj"} }
          end }
          return ui.windows { resource = resource, key = key .. "-window" }
        end
        local first, second = note("first"), note("second")
        ui.root(function(ctx)
          local body = root(ctx)
          if ctx.width < 98 then return body end
          return ui.row { body, ui.column {width = 0.26, first, second} }
        end)
    "#,
    )
    .unwrap();
    let config = Source::Explicit(file).load().unwrap();
    app.keymap = config.keymap;
    let mut runtime = config.runtime;
    runtime.compose(app, 110, 16);
    let ids = ["first", "second"].map(|key| {
        app.panels
            .iter()
            .find(|(_, p)| p.local_key() == Some(key))
            .unwrap()
            .0
    });
    (runtime, ids)
}

fn frame_hits(app: &mut App, width: u16, runtime: &mut Runtime) -> Hits {
    test_frame(app, width, runtime).0
}

fn test_frame(app: &mut App, width: u16, runtime: &mut Runtime) -> (Hits, Terminal<TestBackend>) {
    let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
    let mut hits = Hits::default();
    terminal
        .draw(|frame| {
            hits = draw(frame, app, Appearance::default(), runtime);
        })
        .unwrap();
    (hits, terminal)
}

fn press(app: &mut App, hits: &Hits, key: crossterm::event::KeyCode, modifiers: KeyModifiers) {
    let event = Event::Key(crossterm::event::KeyEvent::new(key, modifiers));
    let cmd = input::command(app, hits, &mut naive_client::PendingKeys::default(), &event)
        .expect("the key should be handled before reaching the editor");
    app.update(naive_client::Msg::Command(cmd));
}

#[test]
fn dimming_follows_panel_identity_and_restores_the_original_colors() {
    let palette = &Palette(bundled().theme());
    let mut app = App::default();
    app.open("/work".into());
    let (mut runtime, [first, second]) = notes(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(110, 16)).unwrap();
    let mut draw = |focus, appearance| {
        app.dispatch(Command::FocusPanel(focus));
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                hits = draw(frame, &mut app, appearance, &mut runtime);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let colors = |id| {
            let area = hits.panels.iter().find(|(p, _)| *p == id).unwrap().1;
            let cell = &buffer[(area.x, area.y)];
            assert_eq!(cell.symbol(), "R");
            (cell.fg, cell.bg)
        };
        assert_eq!(buffer[(2, 15)].bg, palette.fg("normal"));
        (colors(first), colors(second))
    };
    let active = (palette.fg("text"), palette.bg("base"));
    let (left, dimmed) = draw(first, Appearance::default());
    assert_eq!(left, active);
    assert_eq!(dimmed.0, palette.fg("text"));
    assert_ne!(dimmed.1, palette.bg("base"));
    assert_eq!(draw(second, Appearance::default()), (dimmed, active));
    assert_eq!(
        draw(
            first,
            Appearance {
                inactive_dim: 0.0,
                ..Default::default()
            }
        ),
        (active, active)
    );
}

#[test]
fn a_heading_dims_with_the_list_below_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
            local ui = naive.ui
            local resource = naive.resources.create { render = function() end }
            local function line(text) return { { ui.span(text), background = "panel" } } end
            local function list(key, opts)
              return ui.column {
                ui.text(line("Heading"), opts),
                require("naive.ui.rows").view(resource,key):document({{id="row",text={ui.span("Row")}}},{key=key}),
              }
            end
            ui.root(function() return ui.row {
              list("one", { height = 1, dim_with = "one" }), list("two", { height = 1, dim_with = "two" }),
              list("three", { height = 1 }), list("four", { height = 1, dim_with = "missing" }),
            } end)
        "#,
    )
    .unwrap();
    let mut runtime = Source::Explicit(file).load().unwrap().runtime;
    let mut app = App::default();
    let mut screen = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
        let mut hits = Hits::default();
        terminal
            .draw(|frame| hits = draw(frame, app, Appearance::default(), &mut runtime))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(app.notice(), None);
        let bg = |y| [10, 30, 50, 70].map(|x| buffer[(x, y)].bg);
        (hits.panels, bg(0), bg(5))
    };
    let (panels, ..) = screen(&mut app);
    for focus in [0, 1] {
        app.dispatch(Command::FocusPanel(panels[focus].0));
        let (_, heading, rows) = screen(&mut app);
        assert_eq!(app.panel(), panels[focus].0);
        assert_eq!(heading[..2], rows[..2]);
        assert_ne!(rows[focus], rows[1 - focus]);
        assert_eq!(heading[2..], [rows[focus]; 2]);
    }
}

#[test]
fn prompt_and_transcript_share_their_background_only_while_either_has_focus() {
    let palette = &Palette(bundled().theme());
    let mut app = App::default();
    app.open("/work".into());
    let prompt = app.panels.prompt();
    let transcript = app.panels.transcript();
    let notes = app.panels.text("notes", "Notes".into(), Some(1), false);
    let panels = [
        (prompt, Rect::new(0, 0, 1, 1)),
        (transcript, Rect::new(1, 0, 1, 1)),
        (notes, Rect::new(2, 0, 1, 1)),
    ];
    for focus in [prompt, transcript, notes] {
        app.dispatch(Command::FocusPanel(focus));
        assert_eq!(app.panel(), focus);
        let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 1));
        for cell in &mut buffer.content {
            cell.set_fg(palette.fg("text")).set_bg(palette.bg("base"));
        }
        let mut hits = Hits::default();
        hits.panels = panels.into();
        dim_inactive(palette, &mut buffer, &hits, &app.panels, 0.4);
        for (id, area) in panels {
            let cell = &buffer[(area.x, area.y)];
            let bright = (id == notes) == (focus == notes);
            assert_eq!(cell.fg, palette.fg("text"));
            assert_eq!(cell.bg == palette.bg("base"), bright);
        }
    }
}

#[test]
fn dimming_preserves_text_colors_and_the_current_session_highlight() {
    let palette = &Palette(bundled().theme());
    let mut app = App::default();
    let notes = app.panels.text("notes", "Notes".into(), Some(1), false);
    app.dispatch(Command::FocusPanel(notes));
    let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
    let mut hits = Hits::default();
    hits.panels = vec![
        (app.panels.prompt(), Rect::new(0, 0, 1, 1)),
        (notes, Rect::new(1, 0, 1, 1)),
    ];
    buffer[(0, 0)]
        .set_symbol("!")
        .set_fg(palette.fg("warning"))
        .set_bg(palette.bg("selected"));
    dim_inactive(palette, &mut buffer, &hits, &app.panels, 1.0);
    assert_eq!(buffer[(0, 0)].fg, palette.fg("warning"));
    assert_eq!(buffer[(0, 0)].bg, palette.bg("selected"));
}

#[test]
fn dimming_blends_every_surface_once_and_leaves_images_alone() {
    let palette = &Palette(bundled().theme());
    let mut app = App::default();
    app.open("/work".into());
    let notes = app.panels.text("notes", "Notes".into(), Some(1), false);
    app.dispatch(Command::FocusPanel(notes));
    let surfaces = [
        "base",
        "panel",
        "prompt",
        "composer",
        "code",
        "question",
        "question.choice",
        "diff.added",
        "diff.removed",
        "review.heading",
        "review.code",
        "review.tab",
        "sidebar.current",
    ];
    let width = surfaces.len() as u16;
    let row = |y| Rect::new(0, y, width, 1);
    let mut hits = Hits::default();
    hits.panels = vec![
        (app.panels.transcript(), row(0)),
        (app.panels.transcript(), row(0)),
        (app.panels.prompt(), row(1)),
        (notes, row(2)),
    ];
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, 3));
    for y in 0..3 {
        for (x, name) in (0..).zip(surfaces) {
            buffer[(x, y)].set_bg(palette.bg(name));
            if y == 1 {
                buffer[(x, y)].set_symbol(PIXELS);
            }
        }
    }
    let original = buffer.clone();
    dim_inactive(palette, &mut buffer, &hits, &app.panels, 0.4);
    for (x, name) in (0..).zip(surfaces) {
        let color = palette.bg(name);
        let dimmed = match name {
            "sidebar.current" => color,
            _ => blend(color, palette.bg("dim"), 0.3),
        };
        assert_eq!(buffer[(x, 0)].bg, dimmed, "{name}");
        assert_eq!(dimmed == color, name == "sidebar.current", "{name}");
        for y in 1..3 {
            assert_eq!(buffer[(x, y)].bg, original[(x, y)].bg, "{name}");
        }
    }
}

#[test]
fn text_panels_have_independent_focus_mouse_and_scroll_targets() {
    use crossterm::event::KeyCode::Char;
    let mut app = App::default();
    app.open("/work".into());
    let (mut runtime, [first, second]) = notes(&mut app);
    let hits = frame_hits(&mut app, 110, &mut runtime);
    app.dispatch(Command::FocusPanel(app.panels.transcript()));
    let send = |runtime: &mut Runtime,
                app: &mut App,
                hits: &Hits,
                code: KeyCode,
                modifiers: KeyModifiers| {
        let cmd = input::command(
            app,
            hits,
            &mut naive_client::PendingKeys::default(),
            &Event::Key(crossterm::event::KeyEvent::new(code, modifiers)),
        )
        .unwrap();
        runtime.update(app, naive_client::Msg::Command(cmd));
    };
    send(
        &mut runtime,
        &mut app,
        &hits,
        Char('l'),
        KeyModifiers::CONTROL,
    );
    assert_eq!(app.panel(), first);
    send(&mut runtime, &mut app, &hits, Char('j'), KeyModifiers::NONE);
    send(
        &mut runtime,
        &mut app,
        &hits,
        Char('j'),
        KeyModifiers::CONTROL,
    );
    assert_eq!(app.panel(), second);
    assert_eq!(app.panels.get(first).unwrap().offset, 1);
    assert_eq!(app.panels.get(second).unwrap().offset, 0);
    let area = hits.panels.iter().find(|(id, _)| *id == first).unwrap().1;
    for kind in [
        MouseEventKind::ScrollDown,
        MouseEventKind::Down(MouseButton::Left),
    ] {
        let mouse = Event::Mouse(MouseEvent {
            kind,
            column: area.x + 1,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        let cmd = input::command(
            &app,
            &hits,
            &mut naive_client::PendingKeys::default(),
            &mouse,
        )
        .unwrap();
        app.dispatch(cmd);
        if kind == MouseEventKind::ScrollDown {
            assert_eq!(app.panel(), second);
        }
    }
    assert_eq!(app.panel(), first);
    assert_eq!(app.panels.get(first).unwrap().offset, 4);
    assert_eq!(app.panels.get(second).unwrap().offset, 0);
    frame_hits(&mut app, 80, &mut runtime);
    assert_eq!(app.panel(), app.panels.transcript());
    let wide = frame_hits(&mut app, 110, &mut runtime);
    send(
        &mut runtime,
        &mut app,
        &wide,
        Char('l'),
        KeyModifiers::CONTROL,
    );
    assert_eq!(app.panel(), first);
    assert_eq!(app.panels.get(first).unwrap().offset, 4);
}

#[test]
fn control_navigation_browses_before_switching_and_preserves_drafts() {
    use crossterm::event::KeyCode::{Char, Enter};
    let mut app = App::default();
    let config = one_project();
    app.keymap = config.keymap;
    let mut runtime = config.runtime;
    app.open("/a".into());
    let first = app.current().unwrap().id;
    app.open("/b".into());
    let second = app.current().unwrap().id;
    app.dispatch(Command::Insert);
    app.dispatch(Command::SetDraft {
        session: second,
        text: "draft".into(),
    });
    let press = |app: &mut App, runtime: &mut Runtime, key, modifiers| {
        let hits = frame_hits(app, 100, runtime);
        let event = Event::Key(crossterm::event::KeyEvent::new(key, modifiers));
        let cmd = input::command(app, &hits, &mut Default::default(), &event).unwrap();
        runtime.update(app, naive_client::Msg::Command(cmd))
    };
    let cursor = |app: &mut App, runtime: &mut Runtime| {
        let hits = frame_hits(app, 100, runtime);
        let panel = app.panel();
        let selected = app.panels.get(panel)?.list()?.cursor.clone();
        let click = Command::Activate(panel, selected);
        let (area, _) = hits.targets.iter().find(|(_, cmd)| *cmd == click)?;
        let row = hits.documents.iter().find(|(_, rect, _)| rect == area)?;
        Some(row.2.item.to_string())
    };
    press(&mut app, &mut runtime, Char('k'), KeyModifiers::CONTROL);
    assert_eq!(
        (app.panel(), app.mode()),
        (app.panels.transcript(), Mode::Normal)
    );
    press(&mut app, &mut runtime, Char('j'), KeyModifiers::CONTROL);
    assert_eq!(
        (app.panel(), app.mode()),
        (app.panels.prompt(), Mode::Normal)
    );
    press(&mut app, &mut runtime, Enter, KeyModifiers::NONE);
    assert_eq!(app.mode(), Mode::Insert);
    press(&mut app, &mut runtime, Char('h'), KeyModifiers::CONTROL);
    let sessions = app.panel();
    assert_eq!(
        app.panels.get(sessions).unwrap().local_key(),
        Some("sessions")
    );
    assert_eq!(app.mode(), Mode::Normal);
    press(&mut app, &mut runtime, Char('j'), KeyModifiers::NONE);
    assert_eq!(cursor(&mut app, &mut runtime).as_deref(), Some("1"));
    assert_eq!(app.current().unwrap().id, second);
    press(&mut app, &mut runtime, Char('l'), KeyModifiers::CONTROL);
    assert_eq!(app.panel(), app.panels.transcript());
    assert_eq!(app.current().unwrap().draft, "draft");
    press(&mut app, &mut runtime, Char('h'), KeyModifiers::CONTROL);
    assert_eq!(cursor(&mut app, &mut runtime).as_deref(), Some("2"));
    press(&mut app, &mut runtime, Char('j'), KeyModifiers::NONE);
    assert!(press(&mut app, &mut runtime, Enter, KeyModifiers::NONE).persist);
    assert_eq!(app.current().unwrap().id, first);
    assert_eq!(app.panel(), app.panels.transcript());
    assert_eq!(app.saved_state().previous, Some(second.index()));
}

#[test]
fn reordered_identical_rows_follow_the_selected_id_and_click_the_displayed_item() {
    use crossterm::event::{KeyCode, KeyEvent};
    use naive_client::Msg;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
            local ui = naive.ui
            local resource=naive.resources.create{render=function()end}
            require("naive.defaults").setup { sidebar = function(ctx)
              if ctx.width >= 100 then
                ctx.sessions[1], ctx.sessions[2] = ctx.sessions[2], ctx.sessions[1]
              end
              local b=naive.buffers.get_or_create(resource, "review")
              local rows={}
              for i,s in ipairs(ctx.sessions) do rows[i]={id=tostring(s.id),lines={{id="a",text="Review"},{id="b",text="API"}}} end
              return ui.document{key="review",buffer=b,activate_on_click=true,prepare=function()
                if b.revision==0 then
                  naive.keymap.set("n","<CR>",function(c) naive.sessions.focus(tonumber(c.target.item)) end,{buffer=b,target="item"})
                end
                b:replace(rows)
              end}
            end }
        "#,
    )
    .unwrap();
    let mut runtime = Source::Explicit(file).load().unwrap().runtime;
    let mut app = App::default();
    app.open("/a".into());
    let first = app.current().unwrap().id;
    app.open("/b".into());
    let second = app.current().unwrap().id;
    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    let send = |runtime: &mut Runtime, app: &mut App, hits: &Hits, event| {
        let command = input::command(app, hits, &mut Default::default(), &event).unwrap();
        runtime.update(app, Msg::Command(command))
    };
    let original = frame_hits(&mut app, 100, &mut runtime);
    let panel = original.panels[0].0;
    runtime.update(&mut app, Msg::Command(Command::FocusPanel(panel)));
    for _ in 0..2 {
        let hits = frame_hits(&mut app, 100, &mut runtime);
        send(&mut runtime, &mut app, &hits, key(KeyCode::Char('j')));
    }
    let swapped = frame_hits(&mut app, 90, &mut runtime);
    assert_eq!(app.panel(), panel);
    assert_eq!(app.current().unwrap().id, second);
    assert!(send(&mut runtime, &mut app, &swapped, key(KeyCode::Enter)).persist);
    assert_eq!(app.current().unwrap().id, first);
    let updated = frame_hits(&mut app, 90, &mut runtime);
    let click = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: updated.panels[0].1.y + 3,
        modifiers: KeyModifiers::NONE,
    });
    assert!(send(&mut runtime, &mut app, &updated, click).persist);
    assert_eq!(app.current().unwrap().id, second);
}

#[test]
fn scrolling_a_list_from_the_prompt_preserves_focus_and_clicks_the_visible_row() {
    use naive_client::Msg;
    let pointer = Position::new(2, 4);
    let mut app = App::default();
    for i in 0..20 {
        app.open(format!("/project-{i}").into());
    }
    let target = app.sessions()[6].id;
    app.set_title(target, "Scroll target".into());
    app.dispatch(Command::Focus(app.sessions()[0].id));
    app.dispatch(Command::Insert);
    let mut runtime = one_project().runtime;
    let under_pointer = |terminal: &Terminal<TestBackend>| {
        let buffer = terminal.backend().buffer();
        (0..30)
            .map(|x| buffer[(x, pointer.y)].symbol())
            .collect::<String>()
    };
    let (hits, before) = test_frame(&mut app, 100, &mut runtime);
    assert_eq!(under_pointer(&before).trim(), "Project root");
    let mouse = |app: &mut App, runtime: &mut Runtime, hits: &Hits, kind| {
        let event = Event::Mouse(MouseEvent {
            kind,
            column: pointer.x,
            row: pointer.y,
            modifiers: KeyModifiers::NONE,
        });
        let cmd = input::command(app, hits, &mut Default::default(), &event).unwrap();
        runtime.update(app, Msg::Command(cmd));
    };
    let wheel = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: pointer.x,
        row: pointer.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(matches!(
        hits.wheel(&wheel).unwrap()[2],
        Command::ScrollList(_, -9)
    ));
    mouse(&mut app, &mut runtime, &hits, MouseEventKind::ScrollUp);
    let (hits, after) = test_frame(&mut app, 100, &mut runtime);
    assert!(under_pointer(&after).contains("Scroll target"));
    assert_eq!(app.panel(), app.panels.prompt());
    assert_eq!(app.mode(), Mode::Insert);
    mouse(
        &mut app,
        &mut runtime,
        &hits,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert_eq!(app.current().unwrap().id, target);
}

#[test]
fn a_custom_input_can_rewrite_then_submit_only_its_bound_draft() {
    use crate::Edit;
    use crossterm::event::{KeyCode::*, KeyEvent};
    use naive_client::{Action, Effect, Msg};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/composer.lua");
    let mut runtime = Source::Explicit(path).load().unwrap().runtime;
    let mut app = App::default();
    app.open("/a".into());
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: "other".into(),
    });
    app.open("/b".into());
    let id = app.current().unwrap().id;
    let mut editors = Editors::default();
    let ctrl_r = Event::Key(KeyEvent::new(Char('r'), KeyModifiers::CONTROL));
    let hits = frame_hits(&mut app, 100, &mut runtime);
    assert!(input::command(&app, &hits, &mut Default::default(), &ctrl_r).is_none());
    let start = Event::Key(KeyEvent::from(Char('i')));
    let insert = input::command(&app, &hits, &mut Default::default(), &start).unwrap();
    runtime.update(&mut app, Msg::Command(insert));
    let Some(Edit::Changed(edit)) = editors.edit(&app, &Event::Paste("café".into())) else {
        panic!("expected text edit")
    };
    assert!(runtime.update(&mut app, Msg::Command(edit)).persist);
    let hits = frame_hits(&mut app, 100, &mut runtime);
    let prefix = input::command(&app, &hits, &mut Default::default(), &ctrl_r).unwrap();
    let update = runtime.update(&mut app, Msg::Command(prefix));
    assert!(update.persist);
    assert!(update.effects.is_empty());
    assert_eq!(app.current().unwrap().draft, "Review: café");
    assert!(app.current().unwrap().turns.is_empty());
    let hits = frame_hits(&mut app, 100, &mut runtime);
    let enter = Event::Key(KeyEvent::from(Enter));
    let send = input::command(&app, &hits, &mut Default::default(), &enter).unwrap();
    let [Effect::Agent(Action::Submit(submission))]: [Effect; 1] = runtime
        .update(&mut app, Msg::Command(send))
        .effects
        .try_into()
        .unwrap()
    else {
        panic!("expected the Lua callback to submit the revised text")
    };
    assert_eq!(submission.run.session, id);
    assert_eq!(submission.text, "Review: café");
    assert_eq!(app.sessions()[0].draft, "other");
}

#[test]
fn browser_owns_the_full_frame_and_enter_never_submits_the_agent_draft() {
    use crate::Edit;
    use crossterm::event::{KeyCode::*, KeyEvent};
    use naive_client::{Effect, Msg, PendingKeys};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/browser.lua");
    let mut config = Source::Explicit(path).load().unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    app.open("/alpha".into());
    let alpha = app.current().unwrap().id;
    app.open("/beta".into());
    let beta = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session: beta,
        text: "unsent".into(),
    });
    let original = app.saved_state();
    let mut pending = PendingKeys::default();
    let mut editors = Editors::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    let mut hits = Hits::default();
    let mut step = |app: &mut App, event: Event| {
        terminal
            .draw(|frame| {
                hits = render(
                    frame,
                    app,
                    &mut editors,
                    Options::default(),
                    &mut config.runtime,
                    &mut Default::default(),
                    &Default::default(),
                );
            })
            .unwrap();
        let command = input::command(app, &hits, &mut pending, &event).or_else(|| {
            match editors.edit(app, &event) {
                Some(Edit::Changed(command)) => Some(command),
                _ => None,
            }
        });
        if let Some(command) = command {
            let update = config.runtime.update(app, Msg::Command(command));
            assert!(matches!(
                update.effects.as_slice(),
                [] | [Effect::Connect(..)]
            ));
        }
        hits.panels.clone()
    };
    let key = |code| Event::Key(KeyEvent::from(code));
    step(&mut app, key(Char(' ')));
    step(&mut app, key(Char('b')));
    let panels = step(&mut app, key(Char('i')));
    assert_eq!(panels[0].1, Rect::new(0, 0, 100, 1));
    assert_eq!(panels[1].1, Rect::new(0, 1, 100, 14));
    assert_eq!(panels[2].1, Rect::new(0, 15, 100, 1));
    assert!(app.field_focused());
    step(&mut app, Event::Paste("alpha".into()));
    step(&mut app, key(Enter));
    assert_eq!(app.saved_state(), original);
    step(
        &mut app,
        Event::Key(KeyEvent::new(Char('j'), KeyModifiers::CONTROL)),
    );
    step(&mut app, key(Char('i')));
    assert_eq!(app.mode(), Mode::Normal);
    step(&mut app, key(Enter));
    assert_eq!(app.current().unwrap().id, alpha);
    let restored = step(&mut app, key(Esc));
    assert!(restored.iter().any(|(id, _)| *id == app.panels.prompt()));
    assert_eq!(app.sessions()[beta.index()].draft, "unsent");
}

#[test]
fn hidden_panels_and_picker_keep_navigation_inside_the_visible_layout() {
    use crossterm::event::KeyCode::Char;
    let mut app = App::default();
    app.keymap = Source::Bundled.load().unwrap().keymap;
    app.open("/a".into());
    app.dispatch(Command::Insert);
    let mut runtime = bundled();
    runtime
        .run_action(&mut app, "naive.eval", "run", "naive.g.hide_sidebar = true")
        .unwrap();
    let hits = frame_hits(&mut app, 71, &mut runtime);
    for ch in ['h', 'j', 'l'] {
        press(&mut app, &hits, Char(ch), KeyModifiers::CONTROL);
        assert_eq!(
            (app.panel(), app.mode()),
            (app.panels.prompt(), Mode::Insert)
        );
    }
    let mut runtime = show_picker(&mut app, 2);
    let hits = frame_hits(&mut app, 100, &mut runtime);
    for ch in ['j', 'h', 'l', 'k'] {
        let event = Event::Key(crossterm::event::KeyEvent::new(
            Char(ch),
            KeyModifiers::CONTROL,
        ));
        float_event(
            &mut app,
            &mut runtime,
            &mut Editors::default(),
            &mut Default::default(),
            &hits,
            event,
        );
    }
    assert!(app.float().is_some());
    app.close_float();
    assert_eq!(
        (app.panel(), app.mode()),
        (app.panels.prompt(), Mode::Insert)
    );
}

#[test]
fn sidebar_shows_saved_titles_before_history_loads() {
    let mut app = App::default();
    app.open("/app".into());
    app.open("/other".into());
    let mut state = app.saved_state();
    state.sessions[0].title = Some("Review the API".into());
    state.sessions[0].conversation = Some(naive_client::ConversationRef {
        provider: "codex".into(),
        native_id: "thread".into(),
    });
    let (mut app, _) = App::restore(state);
    assert_eq!(
        app.sessions()[0].pagination.history,
        naive_client::History::Unloaded
    );
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    terminal
        .draw(|frame| {
            draw(
                frame,
                &mut app,
                Appearance::default(),
                &mut one_project().runtime,
            );
        })
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("Review the API"));
    assert!(text.contains("Sessions  2"));
    assert!(!text.contains("#1"));
}

#[test]
fn key_preview_floats_above_a_quiet_status_line_without_reflowing_panels() {
    let mut config = Source::Bundled.load().unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    app.open("/a".into());
    for (width, height) in [(110, 24), (54, 10), (24, 7)] {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut screen = |prefix: &str| {
            let mut hits = Hits::default();
            term.draw(|frame| {
                hits = draw(frame, &mut app, Appearance::default(), &mut config.runtime);
                if !prefix.is_empty() {
                    let (views, _) = config.runtime.passive_floats(
                        &mut app,
                        width,
                        height,
                        Some(KeyPreview {
                            prefix,
                            global: false,
                            text_mode: None,
                        }),
                    );
                    for view in views {
                        crate::float::draw(
                            frame,
                            crate::float::Layer::Passive(&mut hits.passive),
                            &view,
                            &mut Editors::default(),
                            &Palette(config.runtime.theme()),
                        );
                    }
                }
            })
            .unwrap();
            let text: String = term
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            let status: String = text
                .chars()
                .skip(usize::from(width) * usize::from(height - 1))
                .collect();
            assert_eq!(status.trim(), "NORMAL   /a");
            (hits, text)
        };
        let (base, _) = screen("");
        let (preview, text) = screen(" ");
        assert_eq!(preview.panels, base.panels);
        assert_eq!(preview.passive[0].area.bottom(), height - 1);
        if width == 24 {
            assert!(
                text.contains("Switch sessio") && text.contains("… n r t"),
                "{text}"
            );
        } else {
            assert!(
                text.contains("Switch session") && text.contains("New session"),
                "{text}"
            );
        }
        let (win_preview, win_text) = screen("<C-w>");
        assert_eq!(win_preview.panels, base.panels);
        assert_eq!(win_preview.passive[0].area.bottom(), height - 1);
        match width {
            110 => assert!(
                win_text.contains("Ctrl-w · Windows") && win_text.contains("Split right"),
                "{win_text}"
            ),
            54 => assert!(
                win_text.contains("Ctrl-w · Windows") && win_text.contains("…"),
                "{win_text}"
            ),
            _ => assert!(
                win_text.contains("Ctrl-w · Windows") && win_text.contains("…"),
                "{win_text}"
            ),
        }
        let (go_preview, go_text) = screen("g");
        assert_eq!(go_preview.panels, base.panels);
        assert!(go_text.contains("+ Agent"), "{go_text}");
        let (nested, text) = screen("ga");
        assert_eq!(nested.panels, base.panels);
        assert!(
            text.contains("Agent") && text.contains("All options"),
            "{text}"
        );
        let (after, _) = screen("");
        assert_eq!(after.panels, base.panels);
    }
}

#[test]
fn list_button_shares_the_heading_and_only_its_cells_are_clickable() {
    let mut app = App::default();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    std::fs::write(
        &file,
        r#"
            naive.g.mapleader = ","
            naive.keymap.set("n","<leader>c",require("naive.pickers").new_session)
        "#,
    )
    .unwrap();
    let mut config = Source::Explicit(file).load().unwrap();
    app.keymap = config.keymap;
    app.open("/app".into());
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    let mut screen = |app: &mut App, runtime: &mut Runtime| {
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                hits = draw(frame, app, Appearance::default(), runtime);
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        (text, hits)
    };
    let (body, hits) = screen(&mut app, &mut config.runtime);
    assert!(body.starts_with(&" ".repeat(30)));
    assert_eq!(
        body.chars().skip(100).take(30).collect::<String>(),
        "  Sessions  1               + "
    );
    assert!(!body.contains("+ New session") && !body.contains(",c"));
    let buttons: Vec<_> = hits
        .targets
        .iter()
        .filter(|(_, cmd)| {
            matches!(cmd, Command::Activate(id, Some(naive_client::ItemId::Integer(0)))
                if app.panels.get(*id).is_some_and(|p| p.passive))
        })
        .map(|(rect, _)| *rect)
        .collect();
    assert_eq!(buttons, [Rect::new(27, 1, 3, 1)]);
    let mut runtime = show_picker(&mut app, 1);
    let (dialog, _) = screen(&mut app, &mut runtime);
    assert!(dialog.trim_end().ends_with("INSERT   /app"));
    assert!(dialog.contains("Choose project"));
    assert!(dialog.contains("Enter create"));
    assert!(!dialog.contains("PICKER"));
}

#[test]
fn picker_keeps_its_query_position_and_fits_small_viewports() {
    let mut app = App::default();
    for (width, height) in [(24, 7), (60, 13), (130, 34)] {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut previous = None;
        for count in [40, 2, 0] {
            let mut runtime = show_picker(&mut app, count);
            let mut hits = Hits::default();
            term.draw(|frame| hits = draw(frame, &mut app, Appearance::default(), &mut runtime))
                .unwrap();
            let area = hits.dialog.unwrap().area;
            assert!(area.x >= 1 && area.right() < width && area.y >= 1 && area.bottom() < height);
            let text: String = term
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            let padded = usize::from(height >= 20);
            let rows = usize::from(area.height) - 4 - 3 * padded;
            assert_eq!(text.matches("Item").count(), count.min(rows));
            let buffer = term.backend().buffer();
            let row = |y| {
                (area.x..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            let hairline = "─".repeat(usize::from(area.width - 2));
            assert_eq!(row(area.y + 2 + padded as u16), format!(" {hairline} "));
            let edges = [area.y, area.bottom() - 1].map(|y| row(y).trim().is_empty());
            assert_eq!(edges, [padded == 1; 2]);
            assert!(!(area.y..area.bottom()).any(|y| row(y).contains(['│', '╭', '╯', '├', '┤'])));
            let cursor = term.get_cursor_position().unwrap();
            assert!(area.contains(cursor));
            if let Some(previous) = previous {
                assert_eq!(cursor, previous);
            }
            previous = Some(cursor);
        }
    }
}

#[test]
fn a_click_on_the_scrolled_picker_confirms_the_visible_project() {
    use crossterm::event::{KeyCode::*, KeyEvent};
    let mut app = App::default();
    let mut runtime = show_picker(&mut app, 40);
    let mut editors = Editors::default();
    let mut keys = crate::float::Pending::default();
    let mut hits = Hits::default();
    for code in [Esc, Char('G')] {
        hits = frame_hits(&mut app, 70, &mut runtime);
        let event = Event::Key(KeyEvent::from(code));
        float_event(
            &mut app,
            &mut runtime,
            &mut editors,
            &mut keys,
            &hits,
            event,
        );
    }
    let area = hits.dialog.as_ref().unwrap().area;
    frame_hits(&mut app, 70, &mut runtime);
    let click = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 5,
        row: area.bottom() - 2,
        modifiers: KeyModifiers::NONE,
    });
    float_event(
        &mut app,
        &mut runtime,
        &mut editors,
        &mut keys,
        &hits,
        click,
    );
    assert!(passive_text(&mut runtime, &mut app).contains("chose Item 40"));
    assert!(app.float().is_none());
}

#[test]
fn vim_edits_the_filter_while_plain_keys_move_through_the_results() {
    use crossterm::event::{KeyCode::*, KeyEvent};
    let mut app = App::default();
    let mut runtime = show_picker(&mut app, 12);
    let mut editors = Editors::default();
    let mut keys = crate::float::Pending::default();
    let hits = frame_hits(&mut app, 90, &mut runtime);
    let mut send = |app: &mut App, text: &str| {
        for ch in text.chars() {
            let code = match ch {
                '\x1b' => Esc,
                '\r' => Enter,
                ch => Char(ch),
            };
            let event = Event::Key(KeyEvent::from(code));
            float_event(app, &mut runtime, &mut editors, &mut keys, &hits, event);
        }
    };
    send(&mut app, "item jk\x1b");
    assert_eq!(app.float().unwrap().text, "item jk");
    assert_eq!(app.float().unwrap().mode, Mode::Normal);
    send(&mut app, "db");
    assert_eq!(app.float().unwrap().text, "item k");
    send(&mut app, "dj");
    send(&mut app, "ciw1\x1b0");
    assert_eq!(app.float().unwrap().text, "item 1");
    send(&mut app, "u");
    assert_eq!(app.float().unwrap().text, "item k");
    send(&mut app, "ddpA2\x1bo");
    let text = &app.float().unwrap().text;
    assert!(!text.contains('\n') && text.ends_with('2'), "{text:?}");
    send(&mut app, "cc🍊test\x1bVyp");
    assert_eq!(app.float().unwrap().text, "🍊test🍊test");
    send(&mut app, "ddp");
    assert_eq!(app.float().unwrap().text, "🍊test🍊test");
    send(&mut app, "ddggjj\r");
    assert!(passive_text(&mut runtime, &mut app).contains("chose Item 3"));
}

#[test]
fn resizing_with_a_wide_draft_keeps_the_cursor_in_bounds() {
    let mut app = App::default();
    app.open("/app".into());
    app.dispatch(Command::Insert);
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: "ñ🍊".repeat(80),
    });
    for (width, height) in [(8, 4), (24, 7), (72, 7), (100, 30)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                draw(frame, &mut app, Appearance::default(), &mut bundled());
            })
            .unwrap();
        if width >= 24 {
            let cursor = terminal.get_cursor_position().unwrap();
            assert!(terminal.size().unwrap().width > cursor.x);
            assert!(height > cursor.y);
        }
    }
}
