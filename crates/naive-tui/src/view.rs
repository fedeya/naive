use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{
        Constraint::{Fill, Length, Max},
        Layout, Margin, Rect,
    },
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Paragraph},
};
use tui_input::Input;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Appearance,
    input::{Hits, Scroll},
    transcript::Transcripts,
};
use naive_client::{
    App, Binding, Command, History, Mode, Outcome, Panel, PanelId, Picker, Session, Status,
};

const AMBER: Color = Color::Rgb(255, 196, 118);
const BG: Color = Color::Rgb(18, 19, 25);
const PANEL: Color = Color::Rgb(28, 30, 39);
const LINE: Color = Color::Rgb(63, 67, 82);
pub(crate) const TEXT: Color = Color::Rgb(226, 227, 236);
const MUTED: Color = Color::Rgb(151, 155, 177);
pub(crate) const MINT: Color = Color::Rgb(107, 229, 187);
pub(crate) const LILAC: Color = Color::Rgb(193, 163, 255);
const SKY: Color = Color::Rgb(133, 198, 255);
const SELECTED: Color = Color::Rgb(32, 55, 54);
const SIDEBAR_MIN_WIDTH: u16 = 72;
const TEXT_COLUMN_WIDTH: u16 = 26;

pub fn render(
    frame: &mut Frame,
    app: &App,
    editor: &Input,
    transcripts: &mut Transcripts,
    appearance: Appearance,
) -> Hits {
    let mut hits = Hits::default();
    let area = frame.area();
    frame.render_widget(Block::new().bg(BG).fg(TEXT), area);
    if area.width < 24 || area.height < 7 {
        frame.render_widget("naive · Ctrl-C", area);
        return hits;
    }

    let [header, body, status] = Layout::vertical([Length(1), Fill(1), Length(1)]).areas(area);
    let heading = match (app.picker(), app.current()) {
        (Some(p), _) => p.header.as_str().into(),
        (_, Some(session)) => session.directory.to_string_lossy(),
        _ => "Home".into(),
    };
    let badge = match (app.picker(), app.current()) {
        (None, Some(session)) => format!("  #{}  ", session.id.index() + 1),
        _ => "   /   ".to_owned(),
    };
    let [brand, title] =
        Layout::horizontal([Length(7 + badge.len() as u16), Fill(1)]).areas(header);
    frame.render_widget(Block::new().bg(PANEL), header);
    frame.render_widget(
        Line::from(vec!["  naive".fg(MINT).bold(), badge.fg(MUTED)]),
        brand,
    );
    path_line(frame, Line::from(heading).fg(TEXT), title);

    if let Some(picker) = app.picker() {
        selection(frame, picker, editor, body, &mut hits);
    } else if let Some(current) = app.current() {
        workspace(frame, app, current, editor, body, &mut hits, transcripts);
        dim_inactive(
            frame.buffer_mut(),
            &hits.panels,
            app.panel(),
            appearance.inactive_dim,
        );
        hits.targets.push((header, Command::Pick));
    } else {
        welcome(frame, body);
        hits.targets.push((body, Command::NewSession));
    }
    status_line(frame, app, status);
    hits
}

fn blend(color: Color, target: Color, amount: f32) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(tr, tg, tb)) = (color, target) else {
        return color;
    };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color::Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
}

fn dim_inactive(buffer: &mut Buffer, panels: &[(PanelId, Rect)], focus: PanelId, amount: f32) {
    // A resize can hide the focused panel for one frame before focus recovers.
    if amount == 0.0 || !panels.iter().any(|(id, _)| *id == focus) {
        return;
    }
    let black = Color::Rgb(0, 0, 0);
    let bg = blend(BG, black, amount * 0.75);
    let panel = blend(PANEL, black, amount * 0.75);
    let text = blend(TEXT, LINE, amount);
    for &(id, area) in panels {
        if id == focus {
            continue;
        }
        for pos in area.positions() {
            let cell = &mut buffer[pos];
            // Keep session highlights and requests for attention distinct.
            cell.bg = match cell.bg {
                BG => bg,
                PANEL => panel,
                other => other,
            };
            cell.fg = match cell.fg {
                AMBER | LINE => cell.fg,
                TEXT => text,
                other => blend(other, LINE, amount),
            };
        }
    }
}

// Keep the directory name visible even when a long root doesn't fit.
fn path_line(frame: &mut Frame, line: Line, area: Rect) {
    if line.width() > usize::from(area.width) {
        frame.render_widget(line.right_aligned(), area);
        frame.render_widget("…".fg(MUTED), area);
    } else {
        frame.render_widget(line, area);
    }
}

fn selection(frame: &mut Frame, picker: &Picker, editor: &Input, body: Rect, hits: &mut Hits) {
    let heading = format!(" {} ", picker.prompt);
    let area = body.centered(Max(78), Max(17));
    let count = picker.rows.len();
    let title = if count == 0 {
        String::new()
    } else {
        format!(" {} / {count} ", picker.selected + 1)
    };
    let block = Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(LINE)
        .title(heading.fg(SKY).bold())
        .title(Line::from(title).right_aligned().fg(MUTED));
    let content = block.inner(area);
    frame.render_widget(block, area);
    let [query, rows] = Layout::vertical([Length(1), Fill(1)]).areas(content);
    frame.render_widget(Block::new().bg(PANEL), query);
    frame.render_widget(" › ".fg(SKY), query);
    field(
        frame,
        editor,
        query.inner(Margin::new(3, 0)),
        &picker.placeholder,
        true,
    );

    if count == 0 {
        let message = if picker.searching() {
            "Loading…"
        } else {
            &picker.empty
        };
        frame.render_widget(format!("  {message}").fg(MUTED), rows);
        return;
    }

    let offset = picker.selected.saturating_sub(usize::from(rows.height) - 1);
    for (row, (i, item)) in rows.rows().zip(picker.rows.iter().enumerate().skip(offset)) {
        let active = i == picker.selected;

        let color = if active { MINT } else { TEXT };
        let bg = if active { SELECTED } else { BG };
        let mark = if active {
            " › "
        } else if item.marked {
            " • "
        } else {
            "   "
        };
        let label_width = if item.detail.is_empty() {
            row.width
        } else {
            (row.width / 3).clamp(14, 28)
        };
        let [label, detail] = Layout::horizontal([Length(label_width), Fill(1)]).areas(row);
        let line = Line::from(vec![mark.fg(MINT), item.label.as_str().fg(color)]).bg(bg);
        frame.render_widget(line, label);
        if !detail.is_empty() {
            let location = Line::from(format!(" {} ", item.detail)).fg(MUTED).bg(bg);
            path_line(frame, location, detail);
        }
        hits.targets.push((row, Command::Choose(i)));
    }
}

// Bound work per frame even when the first prompt is a large paste.
fn session_preview(session: &Session, limit: usize) -> String {
    let text = match session.title.as_deref() {
        Some(title) => title,
        None if session.conversation.is_some() => "Saved session",
        None => session
            .active_turn()
            .map_or(&session.draft, |turn| &turn.prompt),
    };
    let preview: String = text
        .graphemes(true)
        .take(limit)
        .take_while(|s| !s.contains(['\r', '\n']))
        .collect();
    let preview = preview.trim();
    if preview.is_empty() {
        "New session".into()
    } else {
        preview.replace(char::is_control, " ")
    }
}

fn sidebar(frame: &mut Frame, app: &App, current: &Session, rail: Rect, hits: &mut Hits) {
    hits.panels.push((app.panels.sessions(), rail));
    let focused = app.panel() == app.panels.sessions();
    frame.render_widget(Block::new().bg(PANEL), rail);
    let [header, button, list] = Layout::vertical([Length(1), Length(1), Fill(1)]).areas(rail);
    frame.render_widget(
        format!("  Sessions  {}", app.sessions().len())
            .fg(if focused { MINT } else { TEXT })
            .bold(),
        header,
    );
    let new = shortcut(app, Binding::NewSession);
    frame.render_widget(format!("  + New session  {new}").fg(SKY), button);
    hits.targets.push((button, Command::NewSession));

    // Browsing sessions moves the cursor independently of the open conversation.
    let cursor = app.session_cursor().unwrap_or(current.id);
    hits.enter
        .push((app.panels.sessions(), Command::Focus(cursor)));
    hits.scrolls.push((
        app.panels.sessions(),
        Scroll {
            area: list,
            up: Command::MoveSessionCursor(-1),
            down: Command::MoveSessionCursor(1),
            wheel_up: Command::MoveSessionCursor(-1),
            wheel_down: Command::MoveSessionCursor(1),
            end: Command::MoveSessionCursor(isize::MAX),
        },
    ));
    let capacity = usize::from(list.height / 2);
    let start = cursor
        .index()
        .saturating_sub(capacity / 2)
        .min(app.sessions().len().saturating_sub(capacity));
    for (i, session) in app.sessions().iter().skip(start).take(capacity).enumerate() {
        let row = Rect::new(list.x, list.y + i as u16 * 2, list.width, 2);
        let [title, details] = Layout::vertical([Length(1), Length(1)]).areas(row);
        let (icon, _, color) = activity(session);
        let active = current.id == session.id;
        let selected = focused && cursor == session.id;
        let bg = if selected {
            LINE
        } else if active {
            SELECTED
        } else {
            PANEL
        };
        let preview = session_preview(session, usize::from(title.width));
        let line = Line::from(vec![
            if selected {
                "▸ "
            } else if active {
                "› "
            } else {
                "  "
            }
            .fg(MINT),
            format!("{icon} ").fg(color),
            preview.fg(if active { MINT } else { TEXT }),
        ])
        .bg(bg);
        frame.render_widget(line, title);
        let detail = format!("    #{}  {}", session.id.index() + 1, app.label(session));
        frame.render_widget(Line::from(detail).fg(MUTED).bg(bg), details);
        hits.targets.push((row, Command::Focus(session.id)));
    }
}

fn text_panel(
    frame: &mut Frame,
    id: PanelId,
    panel: &Panel,
    focused: PanelId,
    area: Rect,
) -> Scroll {
    let border = if id == focused { MINT } else { LINE };
    let block = Block::bordered()
        .border_style(border)
        .title(format!(" {} ", panel.title).fg(if id == focused { MINT } else { TEXT }));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = panel.lines.as_deref().unwrap_or_default();
    let offset = panel
        .offset
        .min(lines.len().saturating_sub(usize::from(inner.height)));
    for (line, row) in lines[offset..].iter().zip(inner.rows()) {
        frame.render_widget(line.as_str(), row);
    }
    let scroll = |step| Command::ScrollPanel {
        panel: id,
        step,
        height: usize::from(inner.height),
    };
    Scroll {
        area,
        up: scroll(-1),
        down: scroll(1),
        end: scroll(isize::MAX),
        wheel_up: scroll(-3),
        wheel_down: scroll(3),
    }
}

fn workspace(
    frame: &mut Frame,
    app: &App,
    current: &naive_client::Session,
    editor: &Input,
    body: Rect,
    hits: &mut Hits,
    transcripts: &mut Transcripts,
) {
    let mut main = body;
    if body.width >= SIDEBAR_MIN_WIDTH {
        let [rail, right] = Layout::horizontal([Length(29), Fill(1)]).areas(body);
        main = right;
        sidebar(frame, app, current, rail, hits);
    }
    // Keep at least 43 columns for the conversation and three rows per text panel.
    let extra: Vec<_> = app
        .panels
        .iter()
        .filter(|(_, p)| p.lines.is_some())
        .take(usize::from(main.height / 3))
        .collect();
    let mut side = None;
    if body.width >= SIDEBAR_MIN_WIDTH + TEXT_COLUMN_WIDTH && !extra.is_empty() {
        let [left, right] = Layout::horizontal([Fill(1), Length(TEXT_COLUMN_WIDTH)]).areas(main);
        main = left;
        side = Some(right);
    }
    let [content, prompt] = Layout::vertical([Fill(1), Length(3)]).areas(main);
    hits.panels.push((app.panels.transcript(), content));
    hits.panels.push((app.panels.prompt(), prompt));
    hits.enter.push((app.panels.prompt(), Command::Insert));
    if let Some(side) = side {
        let areas = Layout::vertical(vec![Fill(1); extra.len()]).split(side);
        for ((id, panel), &area) in extra.into_iter().zip(areas.iter()) {
            hits.panels.push((id, area));
            let scroll = text_panel(frame, id, panel, app.panel(), area);
            hits.scrolls.push((id, scroll));
        }
    }
    if let Some(turn) = current.latest() {
        let caps = app.capabilities(current.id);
        let can_interrupt = caps.is_none_or(|c| c.interrupt);
        let request = turn.requests.first();
        let decline = request.filter(|_| caps.is_none_or(|c| c.decline));
        let alert = match &turn.status {
            Status::Finished(Outcome::Failed(reason)) => Some(reason.as_str()),
            _ => request
                .map(|r| r.description.as_str())
                .or(turn.notice.as_deref()),
        };
        let [history, message_area, buttons] = Layout::vertical([
            Fill(1),
            Length(if alert.is_some() {
                if turn.active() { 1 } else { 2 }
            } else {
                0
            }),
            Length(u16::from(
                turn.active() && (can_interrupt || decline.is_some()),
            )),
        ])
        .areas(content);
        if let Some(scroll) =
            transcripts.draw(frame, history.inner(Margin::new(2, 0)), app, current)
        {
            // Normal-mode scrolling from the prompt follows its transcript.
            hits.scrolls.push((app.panels.prompt(), scroll.clone()));
            hits.scrolls.push((app.panels.transcript(), scroll));
        }
        if let Some(message) = alert {
            let safe = message.replace(char::is_control, " ");
            frame.render_widget(
                Paragraph::new(format!("  {safe}"))
                    .fg(AMBER)
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                message_area,
            );
        }
        if turn.active() {
            let button = |action, label: &str| match app.keymap.hint(action) {
                Some(keys) if app.mode() == Mode::Normal => format!("{keys} {label}"),
                Some(keys) => format!("Esc {keys} {label}"),
                None => label.to_owned(),
            };
            let narrow = buttons.width < 40;
            let stop_label = button(
                Binding::Interrupt,
                if narrow { "stop" } else { "interrupt" },
            );
            let decline_label = button(Binding::Decline, if narrow { "deny" } else { "decline" });
            let width = |label: &str| {
                Length(
                    Line::from(label)
                        .width()
                        .min(usize::from(buttons.width / 2)) as u16,
                )
            };
            let [left, _, right] =
                Layout::horizontal([width(&decline_label), Fill(1), width(&stop_label)])
                    .areas(buttons.inner(Margin::new(1, 0)));
            if can_interrupt {
                let stop = Command::Interrupt(turn.id);
                hits.interrupt = Some(stop.clone());
                hits.targets.push((right, stop));
                frame.render_widget(stop_label.fg(MUTED), right);
            }
            if let Some(request) = decline {
                let decline = Command::Decline {
                    run: turn.id,
                    request: request.id.clone(),
                };
                hits.decline = Some(decline.clone());
                hits.targets.push((left, decline));
                frame.render_widget(decline_label.fg(AMBER).bold(), left);
            }
        }
    } else {
        match &current.history {
            History::Loading => frame.render_widget("  Loading history…".fg(MUTED), content),
            History::Failed(reason) => {
                hits.enter
                    .push((app.panels.transcript(), Command::Focus(current.id)));
                let message = format!(
                    "Could not load history. Press Enter to retry.\n{}",
                    reason.replace(char::is_control, " ")
                );
                frame.render_widget(
                    Paragraph::new(message)
                        .wrap(ratatui::widgets::Wrap { trim: false })
                        .fg(AMBER),
                    content.inner(Margin::new(2, 0)),
                );
            }
            _ => welcome(frame, content),
        }
    }
    let editing = app.mode() == Mode::Insert;
    let border = if editing {
        LILAC
    } else if app.panel() == app.panels.prompt() {
        MINT
    } else {
        MUTED
    };
    let (_, status, color) = activity(current);
    let mut block = Block::bordered()
        .border_style(border)
        .title(Line::from(vec![
            format!(" {} ", backend_label(app.backend(current.id))).fg(border),
            format!("· {status} ").fg(color),
        ]));
    if app.anchor(current.id).is_some() {
        let end = app.keymap.hint(Binding::Follow).unwrap_or("End");
        block = block.title(
            Line::from(format!(" {end} follow "))
                .right_aligned()
                .fg(SKY),
        );
    }
    let input = block.inner(prompt).inner(Margin::new(1, 0));
    frame.render_widget(block, prompt);
    field(frame, editor, input, "Write a message…", editing);
    hits.targets.push((prompt, Command::Insert));
}

fn activity(session: &Session) -> (&'static str, &'static str, Color) {
    let Some(turn) = session.latest() else {
        return match session.history {
            History::Unloaded => ("·", "saved", MUTED),
            History::Loading => ("◌", "loading", SKY),
            History::Ready => ("·", "new", MUTED),
            History::Failed(_) => ("!", "error", AMBER),
        };
    };
    if !turn.requests.is_empty() {
        return ("!", "needs input", AMBER);
    }
    match turn.status {
        Status::Sending => ("◌", "sending", SKY),
        Status::Running => ("●", "working", SKY),
        Status::Finished(Outcome::Completed) => ("✓", "done", MINT),
        Status::Finished(Outcome::Interrupted) => ("■", "interrupted", MUTED),
        Status::Finished(Outcome::Failed(_)) => ("!", "error", AMBER),
    }
}

fn welcome(frame: &mut Frame, area: Rect) {
    let text = vec![
        Line::from("the terminal is dead.").fg(MUTED),
        Line::from("yet here you are.").fg(MINT),
    ];
    frame.render_widget(
        Paragraph::new(text).centered(),
        area.centered(Fill(1), Length(2)),
    );
}

fn field(frame: &mut Frame, input: &Input, area: Rect, hint: &str, focused: bool) {
    if area.is_empty() {
        return;
    }
    let scroll = input.visual_scroll(usize::from(area.width - 1));
    let line = if input.value().is_empty() {
        hint.fg(MUTED)
    } else {
        input.value().fg(TEXT)
    };
    frame.render_widget(Paragraph::new(line).scroll((0, scroll as u16)), area);
    if focused {
        frame.set_cursor_position((area.x + (input.visual_cursor() - scroll) as u16, area.y));
    }
}

// A shortcut is a property of an action. Pending input never changes the UI.
fn shortcut(app: &App, binding: Binding) -> &str {
    app.keymap.hint(binding).unwrap_or_default()
}

fn status_line(frame: &mut Frame, app: &App, area: Rect) {
    let (mode, color) = match app.mode() {
        Mode::Normal => (" NORMAL ", MINT),
        Mode::Insert => (" INSERT ", LILAC),
    };
    let hints = if let Some(picker) = app.picker() {
        let action = &picker.action;
        vec![
            format!("Enter {action}"),
            "Esc back".into(),
            "↑↓ select".into(),
            "Ctrl-C quit".into(),
        ]
    } else if app.mode() == Mode::Insert {
        vec!["Enter send".into(), "Esc normal".into()]
    } else if app.panel() == app.panels.sessions() {
        vec!["↑↓ select".into(), "Enter open".into(), "Esc back".into()]
    } else if app.panel() == app.panels.prompt() {
        vec!["Enter edit".into(), "Esc back".into()]
    } else if app
        .panels
        .get(app.panel())
        .is_some_and(|p| p.lines.is_some())
    {
        vec!["↑↓ scroll".into(), "Esc back".into()]
    } else {
        let mut hints = vec![];
        let mut add = |action, label| {
            let keys = shortcut(app, action);
            if !keys.is_empty() {
                hints.push(format!("{keys} {label}"));
            }
        };
        if app.current().is_some() {
            add(Binding::Insert, "write");
        }
        add(Binding::NewSession, "new");
        add(Binding::Pick, "projects");
        if app.sessions().len() > 1 {
            add(Binding::Previous, "prev");
            add(Binding::Next, "next");
        }
        add(Binding::Quit, "quit");
        let extra = app
            .keymap
            .descriptions()
            .map(|(key, desc)| format!("{key} {desc}"));
        let at = usize::from(app.current().is_some()).min(hints.len());
        hints.splice(at..at, extra);
        hints
    };
    let pending = app
        .sessions()
        .iter()
        .filter(|s| {
            Some(s.id) != app.current().map(|c| c.id)
                && s.active_turn().is_some_and(|t| !t.requests.is_empty())
        })
        .count();
    let alert = if pending > 0 {
        format!(" {pending} awaiting input ·")
    } else {
        String::new()
    };
    let mut line = Line::from(vec![
        mode.fg(BG).bg(color).bold(),
        alert.fg(AMBER),
        "  ".into(),
    ])
    .bg(PANEL);
    if app.picker().is_none()
        && app.current().is_some()
        && area.width >= 46
        && app.notice().is_none()
    {
        let panel = app.panels.get(app.panel()).expect("registered focus");
        line.push_span(panel.title.as_str().fg(color).bold());
        line.push_span("   ");
    }
    if let Some(notice) = app.notice() {
        line.push_span(notice.replace(char::is_control, " ").fg(TEXT));
    } else {
        if !app.terminals().is_empty() && app.picker().is_none() {
            line.push_span(format!("F12 terminals ({})   ", app.terminals().len()).fg(SKY));
        }
        for hint in hints {
            if line.width() + Line::from(hint.as_str()).width() <= usize::from(area.width) {
                line.push_span(hint.fg(TEXT));
                line.push_span("   ");
            }
        }
    }
    frame.render_widget(line, area);
}

pub(super) fn backend_label(name: &str) -> String {
    if name.is_empty() {
        return "Agent".into();
    }
    let mut label = name.replace(char::is_control, " ");
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor::Editors, input};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    fn show_picker(app: &mut App, count: usize) {
        let mut picker = Picker::default();
        picker.prompt = "Choose project".into();
        picker.action = "create".into();
        picker.rows = (0..count)
            .map(|i| naive_client::Choice {
                label: format!("Item {i}"),
                ..Default::default()
            })
            .collect();
        app.show_picker(picker, false);
    }

    fn panel_hits(app: &App, width: u16) -> Hits {
        let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                hits = render(
                    frame,
                    app,
                    Editors::default().visible(app),
                    &mut Transcripts::default(),
                    Appearance::default(),
                );
            })
            .unwrap();
        hits
    }

    fn press(app: &mut App, hits: &Hits, key: crossterm::event::KeyCode, modifiers: KeyModifiers) {
        let event = Event::Key(crossterm::event::KeyEvent::new(key, modifiers));
        let cmd = input::command(app, hits, &mut naive_client::PendingKeys::default(), &event)
            .expect("the key should be handled before reaching the editor");
        app.update(naive_client::Msg::Command(cmd));
    }

    #[test]
    fn dimming_follows_panel_identity_and_restores_the_original_colors() {
        let mut app = App::default();
        app.open("/work".into());
        let first = app.panels.add_text("Notes", "Read");
        let second = app.panels.add_text("Notes", "Read");
        let mut terminal = Terminal::new(TestBackend::new(110, 16)).unwrap();
        let mut draw = |focus, appearance| {
            app.dispatch(Command::FocusPanel(focus));
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    hits = render(
                        frame,
                        &app,
                        Editors::default().visible(&app),
                        &mut Transcripts::default(),
                        appearance,
                    );
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let colors = |id| {
                let area = hits.panels.iter().find(|(p, _)| *p == id).unwrap().1;
                let cell = &buffer[(area.x + 1, area.y + 1)];
                assert_eq!(cell.symbol(), "R");
                (cell.fg, cell.bg)
            };
            assert_eq!(buffer[(2, 0)].fg, MINT);
            (colors(first), colors(second))
        };
        let active = (TEXT, BG);
        let (left, dimmed) = draw(first, Appearance::default());
        assert_eq!(left, active);
        assert_ne!(dimmed.0, TEXT);
        assert_ne!(dimmed.1, BG);
        assert_eq!(draw(second, Appearance::default()), (dimmed, active));
        assert_eq!(
            draw(first, Appearance { inactive_dim: 0.0 }),
            (active, active)
        );
    }

    #[test]
    fn dimming_preserves_alerts_and_the_current_session_highlight() {
        let app = App::default();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
        let panels = [
            (app.panels.sessions(), Rect::new(0, 0, 1, 1)),
            (app.panels.transcript(), Rect::new(1, 0, 1, 1)),
        ];
        buffer[(0, 0)]
            .set_symbol("!")
            .set_fg(AMBER)
            .set_bg(SELECTED);
        dim_inactive(&mut buffer, &panels, app.panels.transcript(), 1.0);
        assert_eq!(buffer[(0, 0)].fg, AMBER);
        assert_eq!(buffer[(0, 0)].bg, SELECTED);
    }

    #[test]
    fn text_panels_have_independent_focus_mouse_and_scroll_targets() {
        use crossterm::event::KeyCode::Char;
        let mut app = App::default();
        app.open("/work".into());
        let text = "a\nb\nc\nd\ne\nf\ng\nh\ni";
        let first = app.panels.add_text("Notes", text);
        let second = app.panels.add_text("Notes", text);
        let hits = panel_hits(&app, 110);
        press(&mut app, &hits, Char('l'), KeyModifiers::CONTROL);
        assert_eq!(app.panel(), first);
        press(&mut app, &hits, Char('j'), KeyModifiers::NONE);
        press(&mut app, &hits, Char('j'), KeyModifiers::CONTROL);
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
        let narrow = panel_hits(&app, 80);
        app.dispatch(narrow.recover_focus(&app).unwrap());
        assert_eq!(app.panel(), app.panels.transcript());
        let wide = panel_hits(&app, 110);
        press(&mut app, &wide, Char('l'), KeyModifiers::CONTROL);
        assert_eq!(app.panel(), first);
        assert_eq!(app.panels.get(first).unwrap().offset, 4);
    }

    #[test]
    fn control_navigation_browses_before_switching_and_preserves_drafts() {
        use crossterm::event::KeyCode::{Char, Enter};
        let mut app = App::default();
        app.open("/a".into());
        let first = app.current().unwrap().id;
        app.open("/b".into());
        let second = app.current().unwrap().id;
        app.dispatch(Command::Insert);
        app.dispatch(Command::SetDraft {
            session: second,
            text: "draft".into(),
        });
        let hits = panel_hits(&app, 100);
        press(&mut app, &hits, Char('k'), KeyModifiers::CONTROL);
        assert_eq!(
            (app.panel(), app.mode()),
            (app.panels.transcript(), Mode::Normal)
        );
        press(&mut app, &hits, Char('j'), KeyModifiers::CONTROL);
        assert_eq!(
            (app.panel(), app.mode()),
            (app.panels.prompt(), Mode::Normal)
        );
        press(&mut app, &hits, Enter, KeyModifiers::NONE);
        assert_eq!(app.mode(), Mode::Insert);
        press(&mut app, &hits, Char('h'), KeyModifiers::CONTROL);
        assert_eq!(
            (app.panel(), app.mode()),
            (app.panels.sessions(), Mode::Normal)
        );
        press(&mut app, &hits, Char('k'), KeyModifiers::NONE);
        assert_eq!(app.session_cursor(), Some(first));
        assert_eq!(app.current().unwrap().id, second);
        press(&mut app, &hits, Char('l'), KeyModifiers::CONTROL);
        assert_eq!(app.panel(), app.panels.transcript());
        assert_eq!(app.current().unwrap().draft, "draft");
        press(&mut app, &hits, Char('h'), KeyModifiers::CONTROL);
        assert_eq!(app.session_cursor(), Some(second));
        press(&mut app, &hits, Char('k'), KeyModifiers::NONE);
        let hits = panel_hits(&app, 100);
        press(&mut app, &hits, Enter, KeyModifiers::NONE);
        assert_eq!(app.current().unwrap().id, first);
        assert_eq!(app.panel(), app.panels.transcript());
        assert_eq!(app.saved_state().previous, Some(second.index()));
    }

    #[test]
    fn hidden_panels_and_picker_keep_navigation_inside_the_visible_layout() {
        use crossterm::event::KeyCode::Char;
        let mut app = App::default();
        app.open("/a".into());
        app.dispatch(Command::Insert);
        let hits = panel_hits(&app, SIDEBAR_MIN_WIDTH - 1);
        for ch in ['h', 'j', 'l'] {
            press(&mut app, &hits, Char(ch), KeyModifiers::CONTROL);
            assert_eq!(
                (app.panel(), app.mode()),
                (app.panels.prompt(), Mode::Insert)
            );
        }
        show_picker(&mut app, 2);
        let hits = panel_hits(&app, 100);
        for (ch, selected) in [('j', 1), ('h', 1), ('l', 1), ('k', 0)] {
            press(&mut app, &hits, Char(ch), KeyModifiers::CONTROL);
            assert_eq!(app.picker().unwrap().selected, selected);
        }
        app.dispatch(Command::DismissPicker);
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
        let (app, _) = App::restore(state);
        assert_eq!(app.sessions()[0].history, History::Unloaded);
        assert_eq!(session_preview(&app.sessions()[0], 29), "Review the API");
    }

    #[test]
    fn new_session_shortcut_and_picker_hints_follow_focus_without_a_new_mode() {
        let mut app = App::default();
        app.keymap = naive_client::Keymap::new(',');
        app.keymap.set(",c", Some("sessions.new")).unwrap();
        app.open("/app".into());
        let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
        let mut screen = |app: &App| {
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    hits = render(
                        frame,
                        app,
                        Editors::default().visible(app),
                        &mut Transcripts::default(),
                        Appearance::default(),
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
            (text, hits)
        };
        let (body, hits) = screen(&app);
        assert!(body.contains("Sessions  1"));
        assert!(body.contains("+ New session  ,c"));
        assert!(
            hits.targets
                .iter()
                .any(|(_, cmd)| *cmd == Command::NewSession)
        );
        show_picker(&mut app, 1);
        let (dialog, _) = screen(&app);
        assert!(dialog.contains("NORMAL"));
        assert!(dialog.contains("Choose project"));
        assert!(dialog.contains("Enter create"));
        assert!(!dialog.contains("PICKER"));
    }

    #[test]
    fn a_click_on_the_scrolled_picker_confirms_the_visible_project() {
        let mut app = App::default();
        show_picker(&mut app, 40);
        app.dispatch(Command::Move(39));
        let mut terminal = Terminal::new(TestBackend::new(70, 15)).unwrap();
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                hits = render(
                    frame,
                    &app,
                    Editors::default().visible(&app),
                    &mut Transcripts::default(),
                    Appearance::default(),
                )
            })
            .unwrap();
        let (row, _) = hits.targets.last().unwrap();
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: row.x + 1,
            row: row.y,
            modifiers: KeyModifiers::NONE,
        });
        let command = input::command(
            &app,
            &hits,
            &mut naive_client::PendingKeys::default(),
            &click,
        )
        .unwrap();
        assert_eq!(command, Command::Choose(39));
        assert_eq!(
            app.dispatch(command),
            naive_client::Effect::Ui(naive_client::UiEvent::Choose(Some(39)))
        );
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
                    render(
                        frame,
                        &app,
                        Editors::default().visible(&app),
                        &mut Transcripts::default(),
                        Appearance::default(),
                    );
                })
                .unwrap();
            if width >= 24 {
                let cursor = terminal.get_cursor_position().unwrap();
                assert!(terminal.size().unwrap().width > cursor.x);
                assert!(height > cursor.y);
            }
        }
    }
}
