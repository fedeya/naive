use crate::palette::Palette;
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

use crate::{
    Appearance,
    editor::Editors,
    input::{Hits, Scroll, WHEEL, wheel_steps},
    transcript::Transcripts,
};
use naive_client::{
    App, Binding, Command, History, Mode, Outcome, Panel, PanelId, Panels, Setup, Status,
};

#[derive(Default)]
pub struct Options {
    pub appearance: Appearance,
    pub document_drag: Option<(PanelId, i64)>,
}

pub fn render(
    frame: &mut Frame,
    app: &mut App,
    editors: &mut Editors,
    transcripts: &mut Transcripts,
    options: Options,
    layout: &mut impl Workspace,
    children: &mut std::collections::HashMap<naive_client::ResourceId, crate::terminal::Terminal>,
) -> Hits {
    let palette = &Palette(layout.theme());
    let appearance = options.appearance;
    let mut hits = Hits {
        document_drag: options.document_drag,
        ..Hits::default()
    };
    app.set_displayed(Vec::new());
    let area = frame.area();
    frame.render_widget(
        Block::new().bg(palette.bg("base")).fg(palette.fg("text")),
        area,
    );
    if area.width < 24 || area.height < 7 {
        layout.cover(app);
        frame.render_widget("naive · resize", area);
        return hits;
    }

    let overlays = workspace(
        frame,
        app,
        layout,
        editors,
        children,
        &mut hits,
        transcripts,
    );
    for i in 0..hits.panels.len() {
        let (id, area) = hits.panels[i];
        if let Some(live) = app.window_terminal(id)
            && let Some(child) = children.get_mut(&live.resource)
        {
            let captured =
                app.panel() == id && app.mode() == Mode::Terminal && app.float().is_none();
            hits.absorb(child.draw(frame, area, captured, palette));
        }
    }
    if !overlays.is_empty() {
        let mut outlines = std::collections::BTreeMap::<PanelId, Rect>::new();
        for (pane, area) in &overlays {
            outlines
                .entry(app.panels.owner(pane.id))
                .and_modify(|rect| *rect = rect.union(*area))
                .or_insert(*area);
        }
        for area in outlines.values() {
            if area.x > 0
                && area.y > 0
                && area.right() < frame.area().right()
                && area.bottom() < frame.area().bottom()
            {
                let border = Rect::new(area.x - 1, area.y - 1, area.width + 2, area.height + 2);
                hits.overlays.push(border);
                frame.render_widget(ratatui::widgets::Clear, border);
                frame.render_widget(Block::bordered().border_style(palette.fg("info")), border);
            } else {
                hits.overlays.push(*area);
            }
        }
        hits.graphics.retain(|strip| {
            !hits
                .overlays
                .iter()
                .any(|area| strip.area.intersects(*area))
        });
        let targets = hits.targets.len();
        let panels = hits.panels.len();
        let mut visual = app.visual_selection().then_some(" VISUAL ");
        for (pane, area) in overlays {
            frame.render_widget(ratatui::widgets::Clear, area);
            frame.render_widget(
                Block::new().bg(palette.bg("panel")).fg(palette.fg("text")),
                area,
            );
            if let Some(text) = &pane.text {
                styled_text(frame, palette, &mut hits, pane.id, area, text);
            } else {
                hits.panels.push((pane.id, area));
                widget(
                    palette,
                    frame,
                    app,
                    editors,
                    &mut hits,
                    (&pane, area),
                    &mut visual,
                );
            }
        }
        hits.overlay_panels = hits.panels.len() - panels;
        hits.overlay_targets = hits.targets.len() - targets;
        hits.targets.rotate_left(targets);
        hits.panels.rotate_left(panels);
    }
    hits.report(app);
    if let Some(dialog) = draw_dialog(frame, app, layout, editors, palette, appearance, &hits) {
        hits = Hits {
            dialog: Some(dialog),
            redraw_at: hits.redraw_at,
            ..Hits::default()
        };
    } else {
        dim_inactive(
            palette,
            frame.buffer_mut(),
            &hits,
            &app.panels,
            appearance.inactive_dim,
        );
        if let Some(menu) = &hits.completion {
            menu.draw(frame, palette);
        }
    }
    hits
}

fn draw_dialog(
    frame: &mut Frame,
    app: &mut App,
    layout: &mut impl Workspace,
    editors: &mut Editors,
    palette: &Palette,
    appearance: Appearance,
    hits: &Hits,
) -> Option<crate::float::Dialog> {
    let area = frame.area();
    let view = layout.float(app, area.width, area.height)?;
    let float = app.float()?;
    let skip = Rect::new(
        area.x + view.bounds.x,
        area.y + view.bounds.y,
        view.bounds.width,
        view.bounds.height,
    )
    .intersection(area);
    let amount = appearance.inactive_dim;
    if view.dim {
        dim_background(palette, frame.buffer_mut(), area, skip, amount);
    } else {
        dim_inactive(palette, frame.buffer_mut(), hits, &app.panels, amount);
    }
    Some(crate::float::draw(
        frame,
        crate::float::Layer::Active(float),
        &view,
        editors,
        palette,
    ))
}

fn focused_directory(app: &App) -> Option<&std::path::Path> {
    app.focused_terminal()
        .map(|term| term.spec.cwd.as_path())
        .or_else(|| app.current().map(|session| session.directory.as_path()))
}

fn header_line(palette: &Palette, frame: &mut Frame, app: &App, header: Rect) {
    let heading = match focused_directory(app) {
        Some(directory) => directory.to_string_lossy(),
        None => "Home".into(),
    };
    let brand = "  naive".fg(palette.fg("accent")).bold();
    let [label, title] =
        Layout::horizontal([Length(brand.width() as u16 + 2), Fill(1)]).areas(header);
    frame.render_widget(Block::new().bg(palette.bg("panel")), header);
    frame.render_widget(brand, label);
    path_line(
        palette,
        frame,
        Line::from(heading).fg(palette.fg("text")),
        title,
    );
}

fn blend_scaled(color: Color, target: Color, scale: u16) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(tr, tg, tb)) = (color, target) else {
        return color;
    };
    let inv = 256 - scale;
    let mix = |a: u8, b: u8| ((u16::from(a) * inv + u16::from(b) * scale + 128) >> 8) as u8;
    Color::Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
}

fn blend(color: Color, target: Color, amount: f32) -> Color {
    let scale = (amount.clamp(0.0, 1.0) * 256.0).round() as u16;
    blend_scaled(color, target, scale)
}

fn dim_background(palette: &Palette, buffer: &mut Buffer, area: Rect, skip: Rect, amount: f32) {
    if amount == 0.0 {
        return;
    }
    let bg = palette.bg("base");
    let target = palette.bg("dim");
    let fg_scale = (amount.clamp(0.0, 1.0) * 256.0).round() as u16;
    let bg_scale = ((amount * 0.75).clamp(0.0, 1.0) * 256.0).round() as u16;
    for y in area.top()..area.bottom() {
        let in_skip_y = y >= skip.top() && y < skip.bottom();
        for x in area.left()..area.right() {
            if in_skip_y && x >= skip.left() && x < skip.right() {
                continue;
            }
            let cell = &mut buffer[(x, y)];
            if matches!(cell.fg, Color::Rgb(..)) {
                cell.fg = blend_scaled(cell.fg, bg, fg_scale);
            } else {
                cell.modifier.insert(ratatui::style::Modifier::DIM);
            }
            cell.bg = blend_scaled(cell.bg, target, bg_scale);
        }
    }
}

/// Blend the backgrounds of the panels that lack focus. The conversation that owns
/// the draft counts as one panel, including what it shows between both.
fn dim_inactive(
    palette: &Palette,
    buffer: &mut Buffer,
    hits: &Hits,
    registry: &Panels,
    amount: f32,
) {
    let focus = registry.focused();
    let panels = hits.dimming(registry);
    if amount == 0.0 || !panels.iter().any(|(id, _)| *id == focus) {
        return;
    }
    let target = palette.bg("dim");
    let lit = palette.lit();
    let chrome = ["base", "panel"].map(|name| palette.bg(name));
    let active = registry.transcript();
    let conversation = |id| registry.home_window(id) == active;
    for (i, &(id, area)) in panels.iter().enumerate() {
        if id == focus || conversation(focus) && conversation(id) {
            continue;
        }
        let program = registry
            .window(registry.owner(id))
            .is_some_and(|view| matches!(view.resource, naive_client::ResourceId::Terminal(_)));
        let earlier = panels[..i].iter().map(|(_, area)| area);
        let skip: Vec<Rect> = (hits.overlays.iter().chain(earlier))
            .copied()
            .filter(|rect| rect.intersects(area))
            .collect();
        for pos in area.intersection(buffer.area).positions() {
            let cell = &mut buffer[pos];
            if cell.symbol() == crate::graphics::PIXELS
                || lit.contains(&cell.bg)
                || program && !chrome.contains(&cell.bg)
                || skip.iter().any(|rect| rect.contains(pos))
            {
                continue;
            }
            cell.bg = blend(cell.bg, target, amount * 0.75);
        }
    }
}

fn path_line(palette: &Palette, frame: &mut Frame, line: Line, area: Rect) {
    if line.width() > usize::from(area.width) {
        frame.render_widget(line.right_aligned(), area);
        frame.render_widget("…".fg(palette.fg("muted")), area);
    } else {
        frame.render_widget(line, area);
    }
}

fn text_panel(
    palette: &Palette,
    frame: &mut Frame,
    id: PanelId,
    panel: &Panel,
    focused: PanelId,
    area: Rect,
) -> Scroll {
    let inner = if panel.key.is_some() {
        area
    } else {
        let border = if id == focused {
            palette.fg("normal")
        } else {
            palette.fg("line")
        };
        let block = Block::bordered()
            .border_style(border)
            .title(format!(" {} ", panel.title).fg(if id == focused {
                palette.fg("normal")
            } else {
                palette.fg("text")
            }));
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

fn styled_text(
    frame: &mut Frame,
    palette: &Palette,
    hits: &mut Hits,
    id: PanelId,
    area: Rect,
    text: &naive_ui::StyledText,
) {
    if let Some(delay) = text.redraw_after {
        hits.redraw_after(delay);
    }
    if let Some(key) = &text.dim_with {
        hits.captions.push((key.clone(), area));
    }
    let mut index = 0;
    for (line, row) in text.lines.iter().zip(area.rows()) {
        if let Some(bg) = &line.background {
            frame.render_widget(Block::new().bg(palette.bg(bg)), row);
        }
        let mut x = row.x;
        for span in &line.spans {
            let action = index;
            index += 1;
            if x >= row.right() {
                continue;
            }
            let span = palette.span(span);
            let width = span.width().min(usize::from(row.right() - x)) as u16;
            let target = Rect::new(x, row.y, width, 1);
            frame.render_widget(span, target);
            if text.clickable[action] {
                hits.targets.push((
                    target,
                    Command::Activate(id, Some(naive_client::ItemId::Integer(action as i64))),
                ));
            }
            x += width;
        }
        crate::graphics::draw_line(frame, &mut hits.graphics, row, line, palette);
    }
}

fn workspace(
    frame: &mut Frame,
    app: &mut App,
    layout: &mut impl Workspace,
    editors: &mut Editors,
    children: &mut std::collections::HashMap<naive_client::ResourceId, crate::terminal::Terminal>,
    hits: &mut Hits,
    transcripts: &mut Transcripts,
) -> Vec<(naive_ui::Pane, Rect)> {
    let mut overlays = Vec::new();
    let palette = &Palette(layout.theme());
    let body = frame.area();
    let cursor = if app.panel() == app.panels.prompt() && app.float().is_none() {
        editors
            .vim(app)
            .map(|editor| editor.draft_cursor(Some(app.mode())))
            .unwrap_or_default()
    } else {
        naive_ui::DraftCursor::Inactive
    };
    let panes = layout.compose_with_titles(app, body.width, body.height, cursor, &mut |id| {
        children.get(&id).map(|term| term.title())
    });
    editors.prune(app);
    let mut status = None;
    let mut badge = None;
    let mut has_header = false;
    let mut visual = app.visual_selection().then_some(" VISUAL ");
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
        if app
            .panels
            .window(app.panels.owner(id))
            .is_some_and(|w| w.floating)
        {
            overlays.push((pane.clone(), area));
            continue;
        }
        if id == app.panels.header() {
            has_header = true;
            header_line(palette, frame, app, area);
            hits.targets.push((area, Command::Pick));
            continue;
        }
        if let Some(text) = &pane.text {
            styled_text(frame, palette, hits, id, area, text);
            continue;
        }
        if id == app.panels.mode() {
            badge = Some(area);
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
            hits.terminal_scroll(id, area);
        } else if pane.document.is_some() {
            if app.panels.window(id).is_some()
                && let Some(session) = app.window_session(id)
            {
                if let Some(doc) = &pane.document
                    && session.has_older()
                    && !session.loading_older
                    && !session.older_failed
                    && app.current().is_some_and(|s| s.id == session.id)
                    && doc.top == 0
                    && (!doc.following || doc.rows.len() < usize::from(area.height))
                {
                    let free = usize::from(area.height)
                        .saturating_sub(doc.rows.len())
                        .max(1);
                    let limit = (free * session.turns.len())
                        .div_ceil(doc.rows.len().max(1))
                        .clamp(1, 8);
                    if !matches!(hits.fill_history, Some(Command::FillHistory {limit:n,..}) if n>=limit)
                    {
                        hits.fill_history = Some(Command::FillHistory {
                            session: session.id,
                            revision: session.history_revision,
                            limit,
                        });
                    }
                }
                hits.interrupt = app.interrupt_target().map(Command::Interrupt);
            }
            widget(
                palette,
                frame,
                app,
                editors,
                hits,
                (pane, area),
                &mut visual,
            );
        } else if id == app.panels.native_transcript() || app.panels.window(id).is_some() {
            conversations.push((id, area));
        } else if id == app.panels.native_prompt() {
            let view = InputView {
                border: true,
                label: "Prompt".into(),
                placeholder: "Write a message…".into(),
                ..Default::default()
            };
            if let Some(draft) = editors.draft(app) {
                let inner = input_area(palette, frame, app, id, area, &view, None);
                field(
                    palette,
                    frame,
                    draft,
                    inner,
                    &view.placeholder,
                    editing(app, id),
                );
            }
            hits.targets.push((area, Command::Insert));
            hits.enter.push((id, Command::Insert));
        } else {
            widget(
                palette,
                frame,
                app,
                editors,
                hits,
                (pane, area),
                &mut visual,
            );
        }
    }
    for (id, content) in conversations {
        if app.current().is_some() {
            transcript(frame, app, layout, content, id, hits, transcripts);
        } else {
            welcome(palette, frame, content);
            hits.targets.push((content, Command::NewSession));
        }
    }
    transcripts.finish_frame(app.previous_session());
    for (window, session, at_end) in std::mem::take(&mut hits.settled) {
        if app.settle_window(window, session, at_end) {
            hits.redraw_after(std::time::Duration::ZERO);
        }
    }
    if let Some(area) = badge {
        mode_badge(palette, frame, app, area, visual);
    }
    if let Some(mut status) = status {
        if badge.is_none() {
            let width = mode_label(app, palette, visual).0.len() as u16;
            let [badge, rest] = Layout::horizontal([Length(width), Fill(1)]).areas(status);
            mode_badge(palette, frame, app, badge, visual);
            status = rest;
        }
        if let Some(project) = status_line(palette, frame, app, status, has_header) {
            hits.targets.push((project, Command::Pick));
        }
    }
    overlays
}

fn widget(
    palette: &Palette,
    frame: &mut Frame,
    app: &App,
    editors: &mut Editors,
    hits: &mut Hits,
    (pane, area): (&naive_ui::Pane, Rect),
    visual: &mut Option<&'static str>,
) {
    let id = pane.id;
    if let Some(doc) = &pane.document {
        crate::document::draw(frame, id, doc, area, hits, palette);
    } else if let Some(list) = &pane.list {
        crate::list::draw(frame, id, list, id == app.panel(), area, hits, palette);
    } else if let Some(panel) = app.panels.get(id) {
        if let Some(view) = &pane.input {
            if view.vim && id == app.panel() {
                *visual = editors.vim(app).and_then(|editor| editor.mode_label());
            }
            let inner = input_area(palette, frame, app, id, area, view, *visual);
            if let Some(footer) = &view.footer {
                let row = Rect::new(inner.x, inner.bottom(), inner.width, 1);
                input_footer(palette, frame, id, row, footer, hits);
            }
            if view.vim {
                if app.panels.prompt() == id {
                    hits.vim = Some(id);
                }
                if let Some(editor) = editors.vim_for(app, id) {
                    if editing(app, id)
                        && let Some(index) = editor.completion_index()
                    {
                        if view.margin_top > 0 && !view.completion_hint.is_empty() {
                            let row = Rect::new(inner.x, area.y, inner.width, 1);
                            frame.render_widget(palette.line(&view.completion_hint), row);
                        }
                        hits.completion = crate::completion::Menu::new(view, area, index);
                    }
                    editor.draw(
                        frame,
                        inner,
                        &view.placeholder,
                        (app.panel() == id && app.float().is_none()).then_some(app.mode()),
                        &view.conceal,
                        palette,
                    );
                }
            } else if let Some(input) = editors.input(app, id) {
                field(
                    palette,
                    frame,
                    input,
                    inner,
                    &view.placeholder,
                    editing(app, id),
                );
            }
            hits.controls
                .extend(view.controls.iter().map(|&ch| (id, ch)));
            hits.targets.push((area, Command::EditField(id)));
            hits.enter.push((id, Command::EditField(id)));
        } else {
            let scroll = text_panel(palette, frame, id, panel, app.panel(), area);
            if panel.scrollable {
                hits.bindings.push((id, Binding::Up, scroll.up.clone()));
                hits.bindings.push((id, Binding::Down, scroll.down.clone()));
                hits.scrolls.push((id, scroll));
            }
        }
    }
}

fn transcript(
    frame: &mut Frame,
    app: &App,
    layout: &mut impl Workspace,
    content: Rect,
    id: PanelId,
    hits: &mut Hits,
    transcripts: &mut Transcripts,
) {
    let palette = &Palette(layout.theme());
    let Some(current) = app.window_session(id) else {
        return;
    };
    if app.current().is_none_or(|s| s.id != current.id) {
        hits.targets.push((content, Command::FocusPanel(id)));
        if current.latest().is_some() {
            transcripts.draw(frame, content, app, id, hits, layout);
        } else {
            frame.render_widget("  Open conversation".fg(palette.fg("muted")), content);
        }
        return;
    }
    if let Some(turn) = current.latest() {
        hits.interrupt = app.interrupt_target().map(Command::Interrupt);
        let alert = match &turn.status {
            Status::Finished(Outcome::Failed(reason)) => Some(reason.as_str()),
            _ => turn.notice.as_deref(),
        };
        let alert_rows = match alert {
            Some(_) if turn.active() => 1,
            Some(_) => 2,
            None => 0,
        };
        let footer = layout.transcript_footer(
            app,
            id,
            content.width,
            content.height.saturating_sub(alert_rows),
        );
        let [history, message_area, footer_area] = Layout::vertical([
            Fill(1),
            Length(alert_rows),
            Length(footer.lines.len() as u16),
        ])
        .areas(content);
        if let Some(scroll) = transcripts.draw(frame, history, app, id, hits, layout) {
            hits.scrolls.push((id, scroll));
        }
        if let Some(message) = alert {
            let safe = message.replace(char::is_control, " ");
            frame.render_widget(
                Paragraph::new(format!("  {safe}"))
                    .fg(palette.fg("warning"))
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                message_area,
            );
        }
        styled_text(frame, palette, hits, id, footer_area, &footer);
    } else if let Some(setup) = &current.setup {
        if matches!(setup, Setup::Failed(_)) {
            hits.enter.push((id, Command::SubmitDraft(current.id)));
        }
        frame.render_widget(
            Paragraph::new(setup_lines(palette, setup))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            content.inner(Margin::new(2, 0)),
        );
    } else {
        match &current.history {
            History::Loading => {
                frame.render_widget("  Loading history…".fg(palette.fg("muted")), content)
            }
            History::Failed(reason) => {
                hits.enter.push((id, Command::Focus(current.id)));
                let message = format!(
                    "Could not load history. Press Enter to retry.\n{}",
                    reason.replace(char::is_control, " ")
                );
                frame.render_widget(
                    Paragraph::new(message)
                        .wrap(ratatui::widgets::Wrap { trim: false })
                        .fg(palette.fg("warning")),
                    content.inner(Margin::new(2, 0)),
                );
            }
            _ => welcome(palette, frame, content),
        }
    }
}

fn editing(app: &App, id: PanelId) -> bool {
    app.panel() == id && app.mode() == Mode::Insert && app.float().is_none()
}

fn input_area(
    palette: &Palette,
    frame: &mut Frame,
    app: &App,
    id: PanelId,
    area: Rect,
    view: &InputView,
    visual: Option<&'static str>,
) -> Rect {
    let focused = app.panel() == id;
    let mut area = area;
    area.y += u16::from(view.margin_top);
    area.height -= u16::from(view.margin_top);
    if let Some(name) = &view.background {
        frame.render_widget(Block::new().bg(palette.bg(name)), area);
    }
    let area = if view.border {
        let border = if focused && app.float().is_none() {
            mode_style(palette, app.mode(), visual).1
        } else {
            palette.fg("muted")
        };
        let mut block = Block::bordered().border_style(border);
        let mut title = Line::default();
        if !view.label.is_empty() {
            title.push_span(format!(" {} ", view.label).fg(border));
        }
        if let Some(badge) = &view.badge {
            title.push_span(format!("{} ", badge.text).fg(palette.fg(&badge.style)));
        }
        block = block.title(title);
        if !view.hint.is_empty() {
            block = block.title(
                Line::from(format!(" {} ", view.hint))
                    .right_aligned()
                    .fg(palette.fg("info")),
            );
        }
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        inner
    } else {
        area
    };
    let mut inner = area.inner(Margin::new(view.padding.into(), 0));
    inner.y += u16::from(view.top);
    inner.height -= u16::from(view.top) + u16::from(view.bottom);
    inner.height -= u16::from(view.footer.is_some());
    inner
}

/// Draw both sides of the row and register its clickable spans.
fn input_footer(
    palette: &Palette,
    frame: &mut Frame,
    id: PanelId,
    row: Rect,
    footer: &naive_ui::Footer,
    hits: &mut Hits,
) {
    let left = palette.line(&footer.left);
    let used = left.width().min(row.width.into()) as u16;
    let right = Rect::new(row.x + used, row.y, row.width - used, 1);
    let line = palette.line(&footer.right);
    let start = i32::from(right.right()) - line.width() as i32;
    let sides = [(i32::from(row.x), row, &left), (start, right, &line)];
    let mut index = 0;
    for (mut x, area, line) in sides {
        for span in &line.spans {
            let end = x + span.width() as i32;
            let from = x.clamp(area.left().into(), area.right().into()) as u16;
            let to = end.clamp(area.left().into(), area.right().into()) as u16;
            if footer.clickable[index] && from < to {
                let key = naive_client::ItemId::Integer(index as i64);
                hits.targets.push((
                    Rect::new(from, area.y, to - from, 1),
                    Command::Activate(id, Some(key)),
                ));
            }
            x = end;
            index += 1;
        }
    }
    frame.render_widget(left, row);
    frame.render_widget(line.right_aligned(), right);
}

/// Takes the place of the conversation until the session has a directory.
fn setup_lines<'a>(palette: &Palette, setup: &'a Setup) -> Vec<Line<'a>> {
    let (title, color, detail, hint) = match setup {
        Setup::Deferred => (
            "This session has no working directory yet.".into(),
            palette.fg("muted"),
            None,
            "Run :here to work in the project directory instead.",
        ),
        Setup::Running { since, step } => (
            format!("◌ Preparing this session · {}s", since.elapsed().as_secs()),
            palette.fg("info"),
            step.as_deref(),
            "You can write your message meanwhile.",
        ),
        Setup::Failed(reason) => (
            "! Could not prepare this session".into(),
            palette.fg("warning"),
            Some(reason.as_str()),
            "Press Enter to try again, or run :here to work in the project directory.",
        ),
    };
    let mut lines = vec![Line::from(title).fg(color)];
    let detail = detail.map(|text| text.replace(char::is_control, " "));
    lines.extend(detail.map(|text| Line::from(format!("  {text}")).fg(palette.fg("text"))));
    lines.extend([Line::default(), Line::from(hint).fg(palette.fg("muted"))]);
    lines
}

fn welcome(palette: &Palette, frame: &mut Frame, area: Rect) {
    let text = vec![
        Line::from("the terminal is dead.").fg(palette.fg("muted")),
        Line::from("yet here you are.").fg(palette.fg("accent")),
    ];
    frame.render_widget(
        Paragraph::new(text).centered(),
        area.centered(Fill(1), Length(2)),
    );
}

fn field(
    palette: &Palette,
    frame: &mut Frame,
    input: &Input,
    area: Rect,
    hint: &str,
    focused: bool,
) {
    if area.is_empty() {
        return;
    }
    let scroll = input.visual_scroll(usize::from(area.width - 1));
    let line = if input.value().is_empty() {
        hint.fg(palette.fg("muted"))
    } else {
        input.value().fg(palette.fg("text"))
    };
    frame.render_widget(Paragraph::new(line).scroll((0, scroll as u16)), area);
    if focused {
        frame.set_cursor_position((area.x + (input.visual_cursor() - scroll) as u16, area.y));
    }
}

fn mode_style(
    palette: &Palette,
    mode: Mode,
    visual: Option<&'static str>,
) -> (&'static str, Color) {
    match (mode, visual) {
        (Mode::Normal, Some(label)) => (label, palette.fg("visual")),
        (Mode::Normal, None) => (" NORMAL ", palette.fg("normal")),
        (Mode::Insert, label) => (label.unwrap_or(" INSERT "), palette.fg("insert")),
        (Mode::Terminal, _) => (" TERMINAL ", palette.fg("terminal")),
    }
}

fn project_path(palette: &Palette, directory: &std::path::Path) -> Line<'static> {
    static HOME: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    let short = HOME
        .get_or_init(std::env::home_dir)
        .as_deref()
        .and_then(|home| directory.strip_prefix(home).ok())
        .map(|tail| std::path::Path::new("~").join(tail));
    let path = short.as_deref().unwrap_or(directory);
    Line::from(path.to_string_lossy().replace(char::is_control, " ")).fg(palette.fg("text"))
}

fn status_details(palette: &Palette, app: &App, available: usize) -> Line<'static> {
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
            right.push_span(alert.fg(palette.fg("warning")));
        } else {
            right.push_span(format!(" {pending} pending ").fg(palette.fg("warning")));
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
    if let Some(panel) = app.panels.get(app.panel())
        && app.current().is_some()
        && app.focused_terminal().is_none()
        && !matches!(
            panel.title.as_str(),
            "Prompt" | "Transcript" | "Sessions" | "Requests" | "Terminal" | ""
        )
    {
        detail(&panel.title, palette.fg("muted"));
    }
    if app.terminal_layout()
        && let Some(session) = app.current()
    {
        if session
            .active_turn()
            .is_some_and(|turn| !turn.requests.is_empty())
        {
            detail("Agent awaiting input", palette.fg("warning"));
        } else if session.busy() {
            detail("Agent working", palette.fg("info"));
        }
    }
    if !app.terminals().is_empty() {
        detail(
            &format!("Terminals · {}", app.terminals().len()),
            palette.fg("info"),
        );
    }
    right
}

fn mode_label(app: &App, palette: &Palette, visual: Option<&'static str>) -> (&'static str, Color) {
    let mode = app.float().map_or(app.mode(), |float| float.mode);
    mode_style(palette, mode, visual)
}

/// Center the label so a wider surface keeps its neighbors in place across modes.
fn mode_badge(
    palette: &Palette,
    frame: &mut Frame,
    app: &App,
    area: Rect,
    visual: Option<&'static str>,
) {
    let (label, color) = mode_label(app, palette, visual);
    let text = Line::from(label.fg(palette.bg("base")).bold()).centered();
    frame.render_widget(Paragraph::new(text).bg(color), area);
}

fn status_line(
    palette: &Palette,
    frame: &mut Frame,
    app: &App,
    area: Rect,
    has_header: bool,
) -> Option<Rect> {
    frame.render_widget(Block::new().bg(palette.bg("panel")), area);

    let gap = if has_header || app.notice().is_some() {
        0
    } else {
        2
    };
    let available = usize::from(area.width.saturating_sub(gap + 6));
    let right = status_details(palette, app, available);
    let [left, details] = Layout::horizontal([Fill(1), Length(right.width() as u16)]).areas(area);
    frame.render_widget(right, details);
    if let Some(notice) = app.notice() {
        frame.render_widget(
            format!("  {}", notice.replace(char::is_control, " ")).fg(palette.fg("text")),
            left,
        );
        return None;
    }
    if has_header {
        return None;
    }
    let [_, directory] = Layout::horizontal([Length(gap), Fill(1)]).areas(left);
    let path = match focused_directory(app) {
        Some(directory) => project_path(palette, directory),
        None => Line::from("Home").fg(palette.fg("text")),
    };
    let width = path.width().min(usize::from(directory.width)) as u16;
    path_line(palette, frame, path, directory);
    Some(Rect { width, ..directory })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{editor::Editors, input};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    use naive_client::Binding;
    use naive_runtime::{Runtime, config::Source};

    fn bundled() -> Runtime {
        Source::Bundled.load().unwrap().runtime
    }

    /// The bundled workspace with every session in one project, so that the
    /// sidebar lists them all.
    fn one_project() -> Runtime {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("init.lua");
        let group = "require('naive.sessions').group = function() return 'work', 'work' end";
        std::fs::write(&file, group).unwrap();
        Source::Explicit(file).load().unwrap().runtime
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
            Options {
                appearance,
                ..Default::default()
            },
            runtime,
            &mut Default::default(),
        )
    }

    pub(super) fn passive_text(runtime: &Runtime, app: &mut App) -> String {
        let (views, _) = runtime.passive_floats(app, 90, 24, None);
        let mut text = String::new();
        for (_, node) in views.into_iter().flat_map(|v| v.views) {
            if let naive_ui::FloatNode::Text { lines, .. } = node {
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
                editors.vim(&app).unwrap().handle(&app, &hits, &key);
            }
            terminal
                .draw(|frame| {
                    hits = render(
                        frame,
                        &mut app,
                        &mut editors,
                        &mut Transcripts::default(),
                        Options::default(),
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
        let palette = &Palette(bundled().theme());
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
            local function line(text) return { { ui.span(text), background = "panel" } } end
            local function list(key, opts)
              return ui.column {
                ui.text(line("Heading"), opts),
                ui.list { key = key, items = { { id = 1 } }, render = function() return line("Row") end, on_activate = print },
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
                cell.set_fg(palette.fg("text")).set_bg(palette.bg("base"));
            }
            let hits = Hits {
                panels: panels.into(),
                ..Hits::default()
            };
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
        let notes = app.panels.add_text("Notes", "Read");
        app.dispatch(Command::FocusPanel(notes));
        let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
        let hits = Hits {
            panels: vec![
                (app.panels.prompt(), Rect::new(0, 0, 1, 1)),
                (notes, Rect::new(1, 0, 1, 1)),
            ],
            ..Hits::default()
        };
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
        let notes = app.panels.add_text("Notes", "Read");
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
        let hits = Hits {
            panels: vec![
                (app.panels.transcript(), row(0)),
                (app.panels.transcript(), row(0)),
                (app.panels.prompt(), row(1)),
                (notes, row(2)),
            ],
            ..Hits::default()
        };
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, 3));
        for y in 0..3 {
            for (x, name) in (0..).zip(surfaces) {
                buffer[(x, y)].set_bg(palette.bg(name));
                if y == 1 {
                    buffer[(x, y)].set_symbol(crate::graphics::PIXELS);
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
        let mut runtime = one_project();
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
            let selected = app.panels.get(panel)?.list.as_ref()?.cursor.clone();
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
        app.dispatch(Command::Focus(app.sessions()[0].id));
        app.dispatch(Command::Insert);
        let mut runtime = one_project();
        let mut hits = frame_hits(&mut app, 100, &mut runtime);
        let mouse = |app: &mut App, runtime: &mut Runtime, hits: &Hits, kind| {
            let event = Event::Mouse(MouseEvent {
                kind,
                column: 2,
                row: 2,
                modifiers: KeyModifiers::NONE,
            });
            let cmd = input::command(app, hits, &mut Default::default(), &event).unwrap();
            runtime.update(app, Msg::Command(cmd));
        };
        let wheel = Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 2,
            row: 2,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            hits.wheel(&wheel).unwrap()[2],
            Command::ScrollList(_, -9)
        ));
        mouse(&mut app, &mut runtime, &hits, MouseEventKind::ScrollUp);
        hits = frame_hits(&mut app, 100, &mut runtime);
        assert_eq!(app.panel(), app.panels.prompt());
        assert_eq!(app.mode(), Mode::Insert);
        mouse(
            &mut app,
            &mut runtime,
            &hits,
            MouseEventKind::Down(MouseButton::Left),
        );
        assert_eq!(app.current().unwrap().id.index(), 15);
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
                        Options::default(),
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
                assert!(matches!(update.effect, Effect::None | Effect::Connect(..)));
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
                draw(frame, &mut app, Appearance::default(), &mut one_project());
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
        assert!(text.contains("▾ work  2"));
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
                            Some(naive_ui::KeyPreview {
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
            match width {
                110 => assert!(text.contains("+ Windows") && text.contains("Switch project")),
                54 => assert!(
                    text.contains("+ Windows") && text.contains("… o p r s t u x z"),
                    "{text}"
                ),
                _ => assert!(
                    text.contains("+ Agent") && text.contains("… g w y b c d e l n"),
                    "{text}"
                ),
            }
            let (nested, text) = screen(" w");
            assert_eq!(nested.panels, base.panels);
            assert!(text.contains("Windows") && !text.contains("Switch project"));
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
        assert!(body.starts_with("  Sessions  1               + "));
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
        assert_eq!(buttons, [Rect::new(27, 0, 3, 1)]);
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
                assert!(
                    !(area.y..area.bottom()).any(|y| row(y).contains(['│', '╭', '╯', '├', '┤']))
                );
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
        assert!(passive_text(&runtime, &mut app).contains("chose Item 40"));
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
        assert!(passive_text(&runtime, &mut app).contains("chose Item 3"));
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
