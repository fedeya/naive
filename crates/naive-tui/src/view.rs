use naive_ui::{InputView, Workspace};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{
        Constraint::{Fill, Length},
        Layout, Margin, Rect,
    },
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Paragraph},
};
use tui_input::Input;
use unicode_width::UnicodeWidthStr;

use crate::{
    Appearance,
    editor::Editors,
    input::{Hits, Scroll, WHEEL, wheel_steps},
    transcript::Transcripts,
};
use naive_client::{
    App, Binding, Command, History, Mode, Outcome, Panel, PanelId, Panels, Session, Setup, Status,
    ViewState,
};

pub(crate) const AMBER: Color = Color::Rgb(255, 196, 118);
const BG: Color = Color::Rgb(22, 21, 29);
pub(crate) const PANEL: Color = Color::Rgb(31, 30, 41);
pub(crate) const LINE: Color = Color::Rgb(63, 67, 82);
pub(crate) const TEXT: Color = Color::Rgb(226, 227, 236);
pub(crate) const MUTED: Color = Color::Rgb(151, 155, 177);
pub(crate) const MINT: Color = Color::Rgb(107, 229, 187);
pub(crate) const LILAC: Color = Color::Rgb(193, 163, 255);
pub(crate) const SKY: Color = Color::Rgb(133, 198, 255);
pub(crate) const SELECTED: Color = Color::Rgb(57, 49, 73);
pub(crate) const NORMAL: Color = SKY;
pub(crate) const PROMPT: Color = Color::Rgb(36, 35, 47);
const COMPOSER: Color = Color::Rgb(47, 46, 60);
pub(crate) const INSERT: Color = MINT;
pub(crate) const VISUAL: Color = LILAC;
pub(crate) const TERMINAL: Color = AMBER;
const CORAL: Color = Color::Rgb(255, 135, 145);
const CODE: Color = Color::Rgb(32, 32, 45);
const ADDED: Color = Color::Rgb(24, 51, 43);
const REMOVED: Color = Color::Rgb(62, 33, 42);

pub fn render(
    frame: &mut Frame,
    app: &mut App,
    editors: &mut Editors,
    transcripts: &mut Transcripts,
    appearance: Appearance,
    layout: &mut impl Workspace,
    children: &mut std::collections::HashMap<naive_client::TerminalSpec, crate::terminal::Terminal>,
) -> Hits {
    let mut hits = Hits::default();
    let area = frame.area();
    frame.render_widget(Block::new().bg(BG).fg(TEXT), area);
    if area.width < 24 || area.height < 7 {
        frame.render_widget("naive · Ctrl-C", area);
        return hits;
    }

    workspace(frame, app, layout, editors, area, &mut hits, transcripts);
    for &(id, area) in &hits.panels {
        if let Some(spec) = app.window_terminal(id)
            && let Some(child) = children.get_mut(spec)
        {
            let presentation =
                if app.panel() == id && app.mode() == Mode::Terminal && app.float().is_none() {
                    crate::terminal::Presentation::Captured
                } else {
                    crate::terminal::Presentation::Normal
                };
            child.draw(frame, area, spec, presentation);
        }
    }
    // Lua can fail to draw the dialog, which closes it.
    if let Some(view) = layout.float(app, area.width, area.height)
        && let Some(float) = app.float()
    {
        dim_background(frame.buffer_mut(), area, appearance.inactive_dim);
        // Only the dialog contributes input targets while it is visible.
        hits = Hits {
            dialog: Some(crate::float::draw(frame, float, &view, editors)),
            ..Hits::default()
        };
    } else {
        dim_inactive(
            frame.buffer_mut(),
            &hits.panels,
            &app.panels,
            appearance.inactive_dim,
        );
    }
    hits
}

/// Paint above the finished frame without adding a focus target or resizing a PTY.
pub(super) fn key_preview(
    frame: &mut Frame,
    app: &App,
    workspace: &impl Workspace,
    prefix: &str,
) -> Option<Rect> {
    let area = frame.area();
    if area.width < 24 || area.height < 7 {
        return None;
    }
    let view = workspace.key_preview(app, prefix, area.width - 4, area.height - 4)?;
    let rows: Vec<_> = view.lines.iter().map(|row| span_line(row)).collect();
    let title = Line::from(format!(" {} ", view.title)).fg(SKY).bold();
    let width = rows
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .max(title.width())
        .saturating_add(4)
        .min(area.width.into()) as u16;
    let height = (rows.len() + 2).min(usize::from(area.height - 1)) as u16;
    let rect = Rect::new(
        area.right() - width,
        area.bottom() - height - 1,
        width,
        height,
    );
    let block = Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(LINE)
        .bg(PANEL)
        .title(title);
    frame.render_widget(ratatui::widgets::Clear, rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(rows), rect.inner(Margin::new(2, 1)));
    Some(rect)
}

fn header_line(frame: &mut Frame, app: &App, header: Rect) {
    let heading = match app.current() {
        Some(session) => session.directory.to_string_lossy(),
        None => "Home".into(),
    };
    let badge = match app.current() {
        Some(session) => format!("  #{}  ", session.id.index() + 1),
        None => "   /   ".to_owned(),
    };
    let [brand, title] =
        Layout::horizontal([Length(7 + badge.len() as u16), Fill(1)]).areas(header);
    frame.render_widget(Block::new().bg(PANEL), header);
    frame.render_widget(
        Line::from(vec!["  naive".fg(MINT).bold(), badge.fg(MUTED)]),
        brand,
    );
    path_line(frame, Line::from(heading).fg(TEXT), title);
}

fn blend(color: Color, target: Color, amount: f32) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(tr, tg, tb)) = (color, target) else {
        return color;
    };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color::Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
}

fn dim_background(buffer: &mut Buffer, area: Rect, amount: f32) {
    if amount == 0.0 {
        return;
    }
    for pos in area.positions() {
        let cell = &mut buffer[pos];
        if matches!(cell.fg, Color::Rgb(..)) {
            cell.fg = blend(cell.fg, BG, amount);
        } else {
            // Embedded programs may use the terminal palette instead of RGB.
            cell.modifier.insert(ratatui::style::Modifier::DIM);
        }
        cell.bg = blend(cell.bg, Color::Rgb(0, 0, 0), amount * 0.75);
    }
}

fn dim_inactive(buffer: &mut Buffer, panels: &[(PanelId, Rect)], registry: &Panels, amount: f32) {
    let focus = registry.focused();
    if amount == 0.0 || !panels.iter().any(|(id, _)| *id == focus) {
        return;
    }
    let black = Color::Rgb(0, 0, 0);
    let bg = blend(BG, black, amount * 0.75);
    let panel = blend(PANEL, black, amount * 0.75);
    let text = blend(TEXT, LINE, amount);
    let conversation = [registry.prompt(), registry.transcript()];
    for &(id, area) in panels {
        if id == focus || (conversation.contains(&focus) && conversation.contains(&id)) {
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

fn text_panel(
    frame: &mut Frame,
    id: PanelId,
    panel: &Panel,
    focused: PanelId,
    area: Rect,
) -> Scroll {
    let inner = if panel.key.is_some() {
        area
    } else {
        let border = if id == focused { NORMAL } else { LINE };
        let block = Block::bordered()
            .border_style(border)
            .title(format!(" {} ", panel.title).fg(if id == focused { NORMAL } else { TEXT }));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    };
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
    let steps = || wheel_steps(inner.height);
    let rows = |steps: usize| (steps * WHEEL) as isize;
    Scroll {
        area,
        up: scroll(-1),
        down: scroll(1),
        end: scroll(isize::MAX),
        wheel_up: steps().map(|n| scroll(-rows(n))).collect(),
        wheel_down: steps().map(|n| scroll(rows(n))).collect(),
    }
}

fn workspace(
    frame: &mut Frame,
    app: &mut App,
    layout: &mut impl Workspace,
    editors: &mut Editors,
    body: Rect,
    hits: &mut Hits,
    transcripts: &mut Transcripts,
) {
    let panes = layout.compose(app, body.width, body.height);
    editors.prune(app);
    let mut status = None;
    let mut has_header = false;
    let mut visual = false;
    let mut conversations = Vec::new();
    for pane in panes {
        let id = pane.id;
        let bounds = pane.bounds;
        let area = Rect::new(
            body.x + bounds.x,
            body.y + bounds.y,
            bounds.width,
            bounds.height,
        );
        if id == app.panels.header() {
            has_header = true;
            header_line(frame, app, area);
            hits.targets.push((area, Command::Pick));
            continue;
        }
        if id == app.panels.statusline() {
            status = Some(area);
            continue;
        }
        hits.panels.push((id, area));
        if app.window_terminal(id).is_some() {
            hits.targets.push((area, Command::EnterTerminal(id)));
            hits.enter.push((id, Command::EnterTerminal(id)));
        } else if id == app.panels.native_transcript() || app.panels.window(id).is_some() {
            conversations.push((id, area));
        } else if id == app.panels.native_prompt() {
            // Minimal editor for the legacy surface and plugin error recovery.
            let view = InputView {
                border: true,
                label: "Prompt".into(),
                placeholder: "Write a message…".into(),
                ..Default::default()
            };
            if let Some(draft) = editors.draft(app) {
                let inner = input_area(frame, app, id, area, &view, false);
                field(frame, draft, inner, &view.placeholder, editing(app, id));
            }
            hits.targets.push((area, Command::Insert));
            hits.enter.push((id, Command::Insert));
        } else if let Some(list) = &pane.list {
            crate::list::draw(frame, id, list, id == app.panel(), area, hits);
        } else if let Some(panel) = app.panels.get(id) {
            if let Some(view) = &pane.input {
                if view.vim && id == app.panel() && app.mode() == Mode::Normal {
                    visual = editors.vim(app).is_some_and(|editor| editor.visual());
                }
                let inner = input_area(frame, app, id, area, view, visual);
                if view.vim {
                    hits.vim = Some(id);
                    if let Some(editor) = editors.vim(app) {
                        editor.draw(
                            frame,
                            inner,
                            &view.placeholder,
                            app.panel() == id && app.float().is_none(),
                            app.mode() == Mode::Insert,
                        );
                    }
                } else if let Some(input) = editors.input(app, id) {
                    field(frame, input, inner, &view.placeholder, editing(app, id));
                }
                hits.controls
                    .extend(view.controls.iter().map(|&ch| (id, ch)));
                hits.targets.push((area, Command::EditField(id)));
                hits.enter.push((id, Command::EditField(id)));
            } else {
                let scroll = text_panel(frame, id, panel, app.panel(), area);
                if panel.scrollable {
                    hits.scrolls.push((id, scroll));
                }
            }
        }
    }
    let multiple = conversations.len() > 1;
    let mut position = None;
    for (id, mut content) in conversations {
        if app.current().is_some() {
            if let Some(view) = app.panels.window(id) {
                if content.height >= 4
                    && (multiple || (status.is_none() && (view.cursor.is_some() || view.zoomed)))
                {
                    let [heading, rest] = Layout::vertical([Length(1), Fill(1)]).areas(content);
                    let title = &app.panels.get(id).unwrap().title;
                    let label = format!("  {title} · {}", window_position(view));
                    let color = if id == app.panel() { NORMAL } else { TEXT };
                    frame.render_widget(Line::from(label).fg(color).bg(PANEL), heading);
                    content = rest;
                } else if (!multiple || id == app.panel())
                    && (view.cursor.is_some() || view.zoomed || view.anchor.is_some())
                {
                    position = Some(window_position(view));
                }
            }
            // Leave a row above the composer only in splits that touch it.
            if content.height > 4
                && hits.panels.iter().any(|&(panel, area)| {
                    panel == app.panels.prompt()
                        && area.top() == content.bottom()
                        && area.left() < content.right()
                        && area.right() > content.left()
                })
            {
                content.height -= 1;
            }
            transcript(frame, app, layout, content, id, hits, transcripts);
        } else {
            welcome(frame, content);
            hits.targets.push((content, Command::NewSession));
        }
    }
    transcripts.finish_frame();
    if let Some(status) = status
        && let Some(project) = status_line(frame, app, status, visual, has_header, position)
    {
        hits.targets.push((project, Command::Pick));
    }
}

fn transcript(
    frame: &mut Frame,
    app: &App,
    layout: &impl Workspace,
    content: Rect,
    id: PanelId,
    hits: &mut Hits,
    transcripts: &mut Transcripts,
) {
    let Some(current) = app.current() else { return };
    if let Some(turn) = current.latest() {
        let caps = app.capabilities(current.id);
        let can_interrupt = caps.is_none_or(|c| c.interrupt);
        let alert = match &turn.status {
            Status::Finished(Outcome::Failed(reason)) => Some(reason.as_str()),
            _ => turn.notice.as_deref(),
        };
        let [history, message_area, buttons] = Layout::vertical([
            Fill(1),
            Length(if alert.is_some() {
                if turn.active() { 1 } else { 2 }
            } else {
                0
            }),
            Length(u16::from(turn.active() && can_interrupt)),
        ])
        .areas(content);
        if let Some(scroll) = transcripts.draw(frame, history, app, id, hits, layout) {
            hits.scrolls.push((id, scroll));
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
        if turn.active() && can_interrupt {
            let label = if buttons.width < 40 {
                "stop"
            } else {
                "interrupt"
            };
            let label = match app.keymap.hint(Binding::Interrupt) {
                Some(_) if hits.vim == Some(app.panel()) => label.to_owned(),
                Some(keys) if app.mode() == Mode::Normal => format!("{keys} {label}"),
                Some(keys) => format!("Esc {keys} {label}"),
                None => label.to_owned(),
            };
            let width = Line::from(label.as_str())
                .width()
                .min(usize::from(buttons.width)) as u16;
            let [_, right] = Layout::horizontal([Fill(1), Length(width)])
                .areas(buttons.inner(Margin::new(1, 0)));
            let stop = Command::Interrupt(turn.id);
            hits.interrupt = Some(stop.clone());
            hits.targets.push((right, stop));
            frame.render_widget(label.fg(MUTED), right);
        }
    } else if let Some(setup) = &current.setup {
        if matches!(setup, Setup::Failed(_)) {
            hits.enter.push((id, Command::SubmitDraft(current.id)));
        }
        frame.render_widget(
            Paragraph::new(setup_lines(current, setup))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            content.inner(Margin::new(2, 0)),
        );
    } else {
        match &current.history {
            History::Loading => frame.render_widget("  Loading history…".fg(MUTED), content),
            History::Failed(reason) => {
                hits.enter.push((id, Command::Focus(current.id)));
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
}

pub(super) fn span_line(spans: &[naive_ui::Span]) -> Line<'_> {
    Line::from_iter(
        spans
            .iter()
            .map(|span| styled(&span.text, &span.style, span.bold, span.italic)),
    )
}

pub(super) fn text_span((text, style): (&str, naive_ui::TextStyle)) -> ratatui::text::Span<'_> {
    styled(text, style.tone, style.bold, style.italic)
}

fn styled<'a>(text: &'a str, tone: &str, bold: bool, italic: bool) -> ratatui::text::Span<'a> {
    let text = text.fg(span_color(tone));
    let text = if bold { text.bold() } else { text };
    if italic { text.italic() } else { text }
}

pub(super) fn background_color(name: &str) -> Color {
    match name {
        "selected" => SELECTED,
        "code" => CODE,
        "added" => ADDED,
        "removed" => REMOVED,
        _ => Color::Reset,
    }
}

pub(super) fn span_color(style: &str) -> Color {
    match style {
        "muted" => MUTED,
        "accent" => MINT,
        "info" => SKY,
        "warning" => AMBER,
        "special" => LILAC,
        "removed" => CORAL,
        _ => TEXT,
    }
}

fn editing(app: &App, id: PanelId) -> bool {
    app.panel() == id && app.mode() == Mode::Insert && app.float().is_none()
}

fn input_area(
    frame: &mut Frame,
    app: &App,
    id: PanelId,
    area: Rect,
    view: &InputView,
    visual: bool,
) -> Rect {
    let focused = app.panel() == id;
    if view.border {
        if view.vim {
            return composer(frame, area, view, editing(app, id));
        }
        let border = if focused && app.float().is_none() {
            mode_style(app.mode(), visual).1
        } else {
            MUTED
        };
        let mut block = Block::bordered().border_style(border);
        let mut title = Line::default();
        if !view.label.is_empty() {
            title.push_span(format!(" {} ", view.label).fg(border));
        }
        if let Some(badge) = &view.badge {
            title.push_span(format!("{} ", badge.text).fg(span_color(&badge.style)));
        }
        block = block.title(title);
        if !view.hint.is_empty() {
            block = block.title(
                Line::from(format!(" {} ", view.hint))
                    .right_aligned()
                    .fg(SKY),
            );
        }
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        inner
    } else {
        area
    }
}

fn composer(frame: &mut Frame, area: Rect, view: &InputView, editing: bool) -> Rect {
    frame.render_widget(Block::new().bg(COMPOSER), area);
    let mut inner = area.inner(Margin::new(2, u16::from(view.padded)));
    if !view.padded {
        inner.height -= 1;
    }
    let footer = Rect::new(inner.x, area.bottom() - 1, inner.width, 1);
    let mut label = view.label.as_str();
    let mut status = Line::default();
    let room = usize::from(footer.width);
    if let Some(badge) = &view.badge {
        // On small screens keep the permission level and the status icon.
        let last = label.rsplit(" · ").next().unwrap_or_default();
        let mut text = badge.text.as_str();
        if last.width() + text.width() + 2 > room {
            text = text.split_whitespace().next().unwrap_or_default();
        }
        status.push_span(text.fg(span_color(&badge.style)));
    }
    if editing
        && !view.hint.is_empty()
        && label.width() + status.width() + view.hint.width() + 6 <= room
    {
        if !status.spans.is_empty() {
            status.push_span("   ");
        }
        status.push_span(view.hint.as_str().fg(MUTED));
    }
    let mut details = footer;
    if !status.spans.is_empty() {
        let reserved = (status.width() + 2).min(room) as u16;
        details.x += reserved;
        details.width -= reserved;
    }
    while label.width() > usize::from(details.width) {
        let Some((_, rest)) = label.split_once(" · ") else {
            break;
        };
        label = rest;
    }
    let mut fields = label.split(" · ");
    let mut line = Line::from(fields.next().unwrap_or_default().fg(LILAC));
    for field in fields {
        line.push_span(" · ".fg(MUTED));
        line.push_span(field.fg(MUTED));
    }
    frame.render_widget(status, footer);
    frame.render_widget(line.right_aligned(), details);
    inner
}

/// Takes the place of the conversation until the session has a directory.
fn setup_lines<'a>(session: &Session, setup: &'a Setup) -> Vec<Line<'a>> {
    let (title, color, detail, hint) = match setup {
        Setup::Running { since, step } => (
            format!("◌ Preparing this session · {}s", since.elapsed().as_secs()),
            SKY,
            step.as_deref(),
            if session.queued() {
                "Your message goes out as soon as it is ready."
            } else {
                "You can write your message meanwhile."
            },
        ),
        Setup::Failed(reason) => (
            "! Could not prepare this session".into(),
            AMBER,
            Some(reason.as_str()),
            "Press Enter to try again, or run :here to work in the project directory.",
        ),
    };
    let mut lines = vec![Line::from(title).fg(color)];
    let detail = detail.map(|text| text.replace(char::is_control, " "));
    lines.extend(detail.map(|text| Line::from(format!("  {text}")).fg(TEXT)));
    lines.extend([Line::default(), Line::from(hint).fg(MUTED)]);
    lines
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

fn mode_style(mode: Mode, visual: bool) -> (&'static str, Color) {
    match mode {
        Mode::Normal if visual => (" VISUAL ", VISUAL),
        Mode::Normal => (" NORMAL ", NORMAL),
        Mode::Insert => (" INSERT ", INSERT),
        Mode::Terminal => (" TERMINAL ", TERMINAL),
    }
}

fn window_position(view: &ViewState) -> String {
    let mut position = match (view.selection, view.cursor) {
        (Some(start), Some(end)) => format!("turns {}–{}", start.min(end) + 1, start.max(end) + 1),
        (_, Some(turn)) => format!("turn {}", turn + 1),
        _ if view.anchor.is_some() => "reading".into(),
        _ => "live".into(),
    };
    if view.zoomed {
        position.push_str(" · zoom");
    }
    position
}

fn project_path(directory: &std::path::Path) -> Line<'static> {
    let short = std::env::home_dir()
        .and_then(|home| directory.strip_prefix(home).ok())
        .map(|tail| std::path::Path::new("~").join(tail));
    let path = short.as_deref().unwrap_or(directory);
    Line::from(path.to_string_lossy().replace(char::is_control, " ")).fg(TEXT)
}

fn status_details(
    app: &App,
    position: Option<String>,
    color: Color,
    available: usize,
) -> Line<'static> {
    let pending = app
        .sessions()
        .iter()
        .filter(|s| {
            Some(s.id) != app.current().map(|c| c.id)
                && s.active_turn().is_some_and(|t| !t.requests.is_empty())
        })
        .count();
    let mut right = Line::default();
    if pending > 0 {
        let alert = format!("  {pending} awaiting input ");
        if alert.len() <= available {
            right.push_span(alert.fg(AMBER));
        } else {
            right.push_span(format!(" {pending} pending ").fg(AMBER));
        }
    }
    if app.notice().is_some() {
        return right;
    }
    let mut detail = |text: &str, tone| {
        let span = format!("  {text} ").fg(tone);
        if right.width() + span.width() <= available {
            right.push_span(span);
        }
    };
    if let Some(position) = position {
        detail(&position, color);
    }
    if let Some(panel) = app.panels.get(app.panel())
        && app.current().is_some()
        && !matches!(
            panel.title.as_str(),
            "Prompt" | "Transcript" | "Sessions" | "Requests" | "Terminal" | ""
        )
    {
        detail(&panel.title, MUTED);
    }
    if !app.terminals().is_empty() {
        detail(&format!("Terminals · {}", app.terminals().len()), SKY);
    }
    right
}

fn status_line(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    visual: bool,
    has_header: bool,
    position: Option<String>,
) -> Option<Rect> {
    let mode = app.float().map_or(app.mode(), |float| float.mode);
    let (mode, color) = mode_style(mode, visual);
    frame.render_widget(Block::new().bg(PANEL), area);
    let [badge, rest] = Layout::horizontal([Length(mode.len() as u16), Fill(1)]).areas(area);
    frame.render_widget(mode.fg(BG).bg(color).bold(), badge);

    let project = match app.current() {
        _ if has_header || app.notice().is_some() => Line::default(),
        Some(session) => Line::from(format!("  #{}  ", session.id.index() + 1))
            .fg(color)
            .bold(),
        None => Line::from("  Home").fg(TEXT),
    };
    // Keep the end of the directory visible before adding optional details.
    let available = usize::from(rest.width).saturating_sub(project.width() + 6);
    let right = status_details(app, position, color, available);
    let [left, details] = Layout::horizontal([Fill(1), Length(right.width() as u16)]).areas(rest);
    frame.render_widget(right, details);
    if let Some(notice) = app.notice() {
        frame.render_widget(
            format!("  {}", notice.replace(char::is_control, " ")).fg(TEXT),
            left,
        );
        return None;
    }
    if has_header {
        return None;
    }
    let [session, directory] =
        Layout::horizontal([Length(project.width() as u16), Fill(1)]).areas(left);
    frame.render_widget(project, session);
    let path = app
        .current()
        .map(|s| project_path(&s.directory))
        .unwrap_or_default();
    let width = path.width().min(usize::from(directory.width)) as u16;
    path_line(frame, path, directory);
    Some(Rect::new(
        left.x,
        left.y,
        session.width + width,
        left.height,
    ))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{editor::Editors, input};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    use naive_runtime::{Runtime, config::Source};

    fn bundled() -> Runtime {
        Source::Bundled.load().unwrap().runtime
    }

    fn draw(
        frame: &mut Frame,
        app: &mut App,
        appearance: Appearance,
        runtime: &mut Runtime,
    ) -> Hits {
        let mut editors = Editors::default();
        render(
            frame,
            app,
            &mut editors,
            &mut Transcripts::default(),
            appearance,
            runtime,
            &mut Default::default(),
        )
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
        if let crate::float::Reply::Command(command) =
            crate::float::event(float, hits.dialog.as_ref(), keys, editors, &event)
        {
            runtime.update(app, naive_client::Msg::Command(command));
        }
    }

    #[test]
    fn composer_keeps_permissions_and_status_visible_at_small_widths() {
        let view = InputView {
            label: "Codex · model · high · Edit project".into(),
            hint: "Ctrl-r review".into(),
            badge: Some(naive_ui::Span {
                text: "! needs input".into(),
                style: "warning".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        for width in [24, 48, 100] {
            let mut terminal = Terminal::new(TestBackend::new(width, 2)).unwrap();
            terminal
                .draw(|frame| {
                    let inner = composer(frame, frame.area(), &view, true);
                    assert_eq!(inner, Rect::new(2, 0, width - 4, 1));
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let line = |y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(line(0).trim().is_empty());
            assert!(line(1).ends_with("Edit project  "));
            assert!(line(1).contains(if width == 24 { "!" } else { "! needs input" }));
            assert_eq!(line(1).contains("Ctrl-r review"), width == 100);
        }
    }

    #[test]
    fn composer_keeps_neutral_padding_and_aligns_the_cursor_across_modes() {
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
        for expected in [MINT, SKY, LILAC] {
            if expected == SKY {
                app.dispatch(Command::Normal);
            } else if expected == LILAC {
                let key = Event::Key(crossterm::event::KeyCode::Char('v').into());
                editors.vim(&app).unwrap().handle(&app, &hits, &key);
            }
            terminal
                .draw(|frame| {
                    hits = render(
                        frame,
                        &mut app,
                        &mut editors,
                        &mut Transcripts::default(),
                        Appearance::default(),
                        &mut runtime,
                        &mut Default::default(),
                    );
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let (_, area) = hits
                .panels
                .iter()
                .find(|(id, _)| *id == app.panel())
                .unwrap();
            assert_eq!(area.height, 3);
            let cell = |dy: u16| &buffer[(area.x + 2, area.y + dy)];
            for x in area.left()..area.right() {
                assert_eq!(buffer[(x, area.y)].symbol(), " ");
                assert_eq!(buffer[(x, area.y)].bg, COMPOSER);
                assert_eq!(buffer[(x, area.bottom() - 1)].bg, COMPOSER);
            }
            assert_eq!(cell(1).symbol(), "x");
            assert_eq!(buffer[(0, 15)].bg, expected);
            if app.mode() == Mode::Normal {
                assert_eq!(cell(1).bg, expected);
            } else {
                assert_eq!(cell(1).bg, COMPOSER);
                let cursor = terminal.get_cursor_position().unwrap();
                assert_eq!((cursor.x, cursor.y), (area.x + 3, area.y + 1));
            }
        }
    }

    fn panel_hits(app: &mut App, width: u16) -> Hits {
        frame_hits(app, width, &mut bundled())
    }

    fn frame_hits(app: &mut App, width: u16, runtime: &mut Runtime) -> Hits {
        let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                hits = draw(frame, app, Appearance::default(), runtime);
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
                    hits = draw(frame, &mut app, appearance, &mut bundled());
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let colors = |id| {
                let area = hits.panels.iter().find(|(p, _)| *p == id).unwrap().1;
                let cell = &buffer[(area.x + 1, area.y + 1)];
                assert_eq!(cell.symbol(), "R");
                (cell.fg, cell.bg)
            };
            assert_eq!(buffer[(2, 15)].bg, NORMAL);
            (colors(first), colors(second))
        };
        let active = (TEXT, BG);
        let (left, dimmed) = draw(first, Appearance::default());
        assert_eq!(left, active);
        assert_ne!(dimmed.0, TEXT);
        assert_ne!(dimmed.1, BG);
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
    fn prompt_and_transcript_share_full_colors_only_while_either_has_focus() {
        let mut app = App::default();
        app.open("/work".into());
        let prompt = app.panels.prompt();
        let transcript = app.panels.transcript();
        let notes = app.panels.add_text("Notes", "Read");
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
                cell.set_fg(TEXT).set_bg(BG);
            }
            dim_inactive(&mut buffer, &panels, &app.panels, 0.4);
            for (id, area) in panels {
                let cell = &buffer[(area.x, area.y)];
                let bright = (id == notes) == (focus == notes);
                assert_eq!(cell.fg == TEXT, bright);
                assert_eq!(cell.bg == BG, bright);
            }
        }
    }

    #[test]
    fn dimming_preserves_alerts_and_the_current_session_highlight() {
        let mut app = App::default();
        let notes = app.panels.add_text("Notes", "Read");
        app.dispatch(Command::FocusPanel(notes));
        let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
        let panels = [
            (app.panels.prompt(), Rect::new(0, 0, 1, 1)),
            (notes, Rect::new(1, 0, 1, 1)),
        ];
        buffer[(0, 0)]
            .set_symbol("!")
            .set_fg(AMBER)
            .set_bg(SELECTED);
        dim_inactive(&mut buffer, &panels, &app.panels, 1.0);
        assert_eq!(buffer[(0, 0)].fg, AMBER);
        assert_eq!(buffer[(0, 0)].bg, SELECTED);
    }

    #[test]
    fn text_panels_have_independent_focus_mouse_and_scroll_targets() {
        use crossterm::event::KeyCode::Char;
        let mut app = App::default();
        app.open("/work".into());
        let text = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";
        let first = app.panels.add_text("Notes", text);
        let second = app.panels.add_text("Notes", text);
        let hits = panel_hits(&mut app, 110);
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
        panel_hits(&mut app, 80);
        assert_eq!(app.panel(), app.panels.transcript());
        let wide = panel_hits(&mut app, 110);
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
        let hits = panel_hits(&mut app, 100);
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
        let sessions = app.panel();
        assert_eq!(
            app.panels.get(sessions).unwrap().key.as_deref(),
            Some("sessions")
        );
        assert_eq!(app.mode(), Mode::Normal);
        press(&mut app, &hits, Char('j'), KeyModifiers::NONE);
        assert_eq!(
            app.panels
                .get(sessions)
                .unwrap()
                .list
                .as_ref()
                .unwrap()
                .cursor
                .as_ref(),
            Some(&naive_client::ItemId::Integer(1))
        );
        assert_eq!(app.current().unwrap().id, second);
        press(&mut app, &hits, Char('l'), KeyModifiers::CONTROL);
        assert_eq!(app.panel(), app.panels.transcript());
        assert_eq!(app.current().unwrap().draft, "draft");
        let hits = panel_hits(&mut app, 100);
        press(&mut app, &hits, Char('h'), KeyModifiers::CONTROL);
        assert_eq!(
            app.panels
                .get(sessions)
                .unwrap()
                .list
                .as_ref()
                .unwrap()
                .cursor
                .as_ref(),
            Some(&naive_client::ItemId::Integer(2))
        );
        press(&mut app, &hits, Char('j'), KeyModifiers::NONE);
        let mut runtime = bundled();
        let hits = frame_hits(&mut app, 100, &mut runtime);
        let event = Event::Key(crossterm::event::KeyEvent::new(Enter, KeyModifiers::NONE));
        let cmd = input::command(&app, &hits, &mut Default::default(), &event).unwrap();
        assert!(
            runtime
                .update(&mut app, naive_client::Msg::Command(cmd))
                .persist
        );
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
            require("naive.defaults").setup { sidebar = function(ctx)
              if ctx.width >= 100 then
                ctx.sessions[1], ctx.sessions[2] = ctx.sessions[2], ctx.sessions[1]
              end
              return ui.list {
                key = "review", items = ctx.sessions,
                row_height = 2, render = function() return { "Review", "API" } end,
                on_activate = function(item) naive.sessions.focus(item.id) end,
              }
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
        // The first visible row is session B. Move down to A, then swap them.
        send(&mut runtime, &mut app, &original, key(KeyCode::Char('j')));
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
        let mut app = App::default();
        for i in 0..20 {
            app.open(format!("/project-{i}").into());
        }
        // Start at the oldest session at the bottom of the sidebar.
        app.dispatch(Command::Focus(app.sessions()[0].id));
        app.dispatch(Command::Insert);
        let mut runtime = bundled();
        let mut hits = frame_hits(&mut app, 100, &mut runtime);
        let mouse = |app: &mut App, runtime: &mut Runtime, hits: &Hits, kind| {
            let event = Event::Mouse(MouseEvent {
                kind,
                column: 2,
                row: 3,
                modifiers: KeyModifiers::NONE,
            });
            let cmd = input::command(app, hits, &mut Default::default(), &event).unwrap();
            runtime.update(app, Msg::Command(cmd));
        };
        for _ in 0..6 {
            mouse(&mut app, &mut runtime, &hits, MouseEventKind::ScrollUp);
            hits = frame_hits(&mut app, 100, &mut runtime);
        }
        assert_eq!(app.panel(), app.panels.prompt());
        assert_eq!(app.mode(), Mode::Insert);
        mouse(
            &mut app,
            &mut runtime,
            &hits,
            MouseEventKind::Down(MouseButton::Left),
        );
        assert_eq!(app.current().unwrap().id.index(), 9);
    }

    #[test]
    fn a_custom_input_can_rewrite_then_submit_only_its_bound_draft() {
        use crate::editor::Edit;
        use crossterm::event::{KeyCode::*, KeyEvent};
        use naive_client::{Action, Effect, Msg};
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/composer.lua");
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
        assert_eq!(update.effect, Effect::None);
        assert_eq!(app.current().unwrap().draft, "Review: café");
        assert!(app.current().unwrap().turns.is_empty());
        let hits = frame_hits(&mut app, 100, &mut runtime);
        let enter = Event::Key(KeyEvent::from(Enter));
        let send = input::command(&app, &hits, &mut Default::default(), &enter).unwrap();
        let Effect::Agent(Action::Submit(submission)) =
            runtime.update(&mut app, Msg::Command(send)).effect
        else {
            panic!("expected the Lua callback to submit the revised text")
        };
        assert_eq!(submission.run.session, id);
        assert_eq!(submission.text, "Review: café");
        assert_eq!(app.sessions()[0].draft, "other");
    }

    #[test]
    fn browser_owns_the_full_frame_and_enter_never_submits_the_agent_draft() {
        use crate::editor::Edit;
        use crossterm::event::{KeyCode::*, KeyEvent};
        use naive_client::{Effect, Msg, PendingKeys};
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/browser.lua");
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
                        &mut Transcripts::default(),
                        Appearance::default(),
                        &mut config.runtime,
                        &mut Default::default(),
                    );
                })
                .unwrap();
            let command =
                input::command(app, &hits, &mut pending, &event).or_else(|| {
                    match editors.edit(app, &event) {
                        Some(Edit::Changed(command)) => Some(command),
                        _ => None,
                    }
                });
            if let Some(command) = command {
                let update = config.runtime.update(app, Msg::Command(command));
                assert!(matches!(update.effect, Effect::None | Effect::Connect(_)));
            }
            hits.panels.clone()
        };
        let key = |code| Event::Key(KeyEvent::from(code));
        step(&mut app, key(Char(' ')));
        step(&mut app, key(Char('b')));
        let panels = step(&mut app, key(Char('i')));
        assert_eq!(panels[0].1, Rect::new(0, 0, 100, 1));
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
        app.open("/a".into());
        app.dispatch(Command::Insert);
        let hits = panel_hits(&mut app, 71);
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
        assert_eq!(app.sessions()[0].history, History::Unloaded);
        let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
        terminal
            .draw(|frame| {
                draw(frame, &mut app, Appearance::default(), &mut bundled());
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
                        hits.overlay = key_preview(frame, &app, &config.runtime, prefix);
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
                assert_eq!(status.trim(), "NORMAL   #1  /a");
                (hits, text)
            };
            let (base, _) = screen("");
            let (preview, text) = screen(" ");
            assert_eq!(preview.panels, base.panels);
            assert_eq!(preview.overlay.unwrap().bottom(), height - 1);
            if width >= 54 {
                assert!(text.contains("+ Windows") && text.contains("Switch project"));
            } else {
                assert!(text.contains("+ Agent") && text.contains("… d D e n o p r s t"));
            }
            let (nested, text) = screen(" w");
            assert_eq!(nested.panels, base.panels);
            assert!(text.contains("Windows") && !text.contains("Switch project"));
            let (after, _) = screen("");
            assert_eq!(after.panels, base.panels);
        }
    }

    #[test]
    fn local_shortcuts_stay_in_the_sidebar_and_picker() {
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
        assert!(body.contains("Sessions  1"));
        assert!(body.contains("+ New session  ,c"));
        assert!(
            hits.targets
                .iter()
                .any(|(_, cmd)| matches!(cmd, Command::Activate(_, None)))
        );
        let mut runtime = show_picker(&mut app, 1);
        let (dialog, _) = screen(&mut app, &mut runtime);
        // The mode shown is the one that receives the keys.
        assert!(dialog.trim_end().ends_with("INSERT   #1  /app"));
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
                term.draw(|frame| {
                    hits = draw(frame, &mut app, Appearance::default(), &mut runtime)
                })
                .unwrap();
                let area = hits.dialog.unwrap().area;
                assert!(
                    area.x >= 1 && area.right() < width && area.y >= 1 && area.bottom() < height
                );
                let text: String = term
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                let rows = usize::from(area.height - 4);
                assert_eq!(text.matches("Item").count(), count.min(rows));
                assert!(text.contains('├') && text.contains('┤'));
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
        assert_eq!(app.notice(), Some("chose Item 40"));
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
        // Letters that are mapped in normal mode are text while inserting.
        send(&mut app, "item jk\x1b");
        assert_eq!(app.float().unwrap().text, "item jk");
        assert_eq!(app.float().unwrap().mode, Mode::Normal);
        // The motion after an operator belongs to Vim, even when it is mapped.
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
        send(&mut app, "ddggjj\r");
        assert_eq!(app.notice(), Some("chose Item 3"));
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
}

#[cfg(test)]
mod windows;
