use crate::palette::Palette;
use naive_ui::vim::buffer::Vim;
use naive_ui::{InputView, PaneContent, Workspace};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Margin, Position, Rect},
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Paragraph},
};

use crate::{
    Appearance,
    editor::Editors,
    input::{Hits, Scroll, WHEEL, wheel_steps},
};
use naive_client::{App, Binding, Command, Mode, Panel, PanelId, Panels, Setup};

#[derive(Default)]
pub struct Options {
    pub appearance: Appearance,
    pub document_drag: Option<(PanelId, i64)>,
}

pub fn render(
    frame: &mut Frame,
    app: &mut App,
    editors: &mut Editors,
    options: Options,
    layout: &mut impl Workspace,
    children: &mut std::collections::HashMap<naive_client::ResourceId, crate::Child>,
    titles: &std::collections::HashMap<naive_client::ResourceId, crate::SharedTitle>,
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

    workspace(frame, app, layout, editors, children, titles, &mut hits);
    hits.fill_history = layout.fill_history(app);
    hits.report(app);
    if let Some((dialog, redraw_after)) =
        draw_dialog(frame, app, layout, editors, palette, appearance, &hits)
    {
        if let Some(delay) = redraw_after {
            hits.redraw_after(delay);
        }
        hits = Hits {
            dialog: Some(dialog),
            redraw_at: hits.redraw_at,
            local_titles: hits.local_titles,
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
) -> Option<(crate::float::Dialog, Option<std::time::Duration>)> {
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
    Some((
        crate::float::draw(
            frame,
            crate::float::Layer::Active(float),
            &view,
            editors,
            palette,
        ),
        view.redraw_after,
    ))
}

fn blend_scaled(color: Color, target: Color, scale: u16) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(tr, tg, tb)) = (color, target) else {
        return color;
    };
    let inv = 256 - scale;
    let mix = |a: u8, b: u8| ((u16::from(a) * inv + u16::from(b) * scale + 128) >> 8) as u8;
    Color::Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
}

#[cfg(feature = "test-support")]
pub fn blend(color: Color, target: Color, amount: f32) -> Color {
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

pub fn dim_inactive(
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
    let bg_scale = ((amount * 0.75).clamp(0.0, 1.0) * 256.0).round() as u16;
    let lit = palette.lit();
    let chrome = ["base", "panel"].map(|name| palette.bg(name));
    let active = registry.home_window(focus);
    for (i, &(id, area)) in panels.iter().enumerate() {
        if registry.home_window(id) == active {
            continue;
        }
        let program = registry
            .window(registry.owner(id))
            .is_some_and(|view| matches!(view.resource, naive_client::ResourceId::Terminal(_)));
        let layer = hits.overlays.iter().rposition(|layer| {
            hits.panels[layer.panels.clone()]
                .iter()
                .any(|(panel, _)| *panel == id)
        });
        let above = &hits.overlays[layer.map_or(0, |n| n + 1)..];
        let start = layer.map_or(0, |n| hits.overlays[n].panels.start);
        let earlier = panels[start..i].iter().map(|(_, area)| area);
        let skip: Vec<Rect> = (above.iter().map(|layer| &layer.area).chain(earlier))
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
            cell.bg = blend_scaled(cell.bg, target, bg_scale);
        }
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
    let lines = panel.lines().unwrap_or_default();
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
    children: &mut std::collections::HashMap<naive_client::ResourceId, crate::Child>,
    titles: &std::collections::HashMap<naive_client::ResourceId, crate::SharedTitle>,
    hits: &mut Hits,
) {
    let palette = &Palette(layout.theme());
    let body = frame.area();
    let mode = naive_ui::EffectiveMode::current(app);
    let panel = app.panel();
    let (cursor, mode) = if let Some(float) = app.float() {
        (
            naive_ui::DraftCursor::Inactive,
            editors.float(float).effective_mode(mode),
        )
    } else if let Some(editor) = editors.vim_for(app, panel) {
        let cursor = match crate::editor::Target::for_panel(app, panel) {
            Some(crate::editor::Target::Draft(id)) if app.current().is_some_and(|s| s.id == id) => {
                editor.draft_cursor(Some(app.mode()))
            }
            _ => naive_ui::DraftCursor::Inactive,
        };
        (cursor, editor.effective_mode(mode))
    } else {
        (naive_ui::DraftCursor::Inactive, mode)
    };
    let panes = layout.compose_with_titles(app, body.width, body.height, cursor, mode, &mut |id| {
        let shared = titles.get(&id);
        let term = children.get(&id).map(|child| child.borrow());
        if term.as_ref().is_some_and(|t| t.local_host().is_some())
            && !hits.local_titles.contains(&id)
        {
            hits.local_titles.push(id);
        }
        shared
            .and_then(|title| title.process.clone())
            .or_else(|| term.map(|t| t.osc_title().to_owned()))
            .or_else(|| shared.map(|title| title.detached_osc.clone()))
    });
    editors.prune(app);
    let layers = app.layout_overlays();
    let cover_rect = |bounds: naive_client::Bounds| {
        Rect::new(
            body.x + bounds.x,
            body.y + bounds.y,
            bounds.width,
            bounds.height,
        )
    };
    for (index, layer) in std::iter::once(None)
        .chain(layers.iter().map(Some))
        .enumerate()
    {
        let start = hits.panels.len();
        let targets = hits.targets.len();
        let cover = layer.map(|layer| {
            let bounds = layer.cover;
            let area = cover_rect(bounds);
            hits.graphics.retain(|strip| !strip.area.intersects(area));
            frame.render_widget(ratatui::widgets::Clear, area);
            let mut block = Block::new().bg(palette.bg("panel")).fg(palette.fg("text"));
            if bounds != layer.area {
                block = block
                    .borders(ratatui::widgets::Borders::ALL)
                    .border_style(palette.fg("info"));
            }
            frame.render_widget(block, area);
            area
        });
        let visible = panes.iter().filter(|pane| match layer {
            Some(layer) => layer.panels.contains(&pane.id),
            None => !layers.iter().any(|layer| layer.panels.contains(&pane.id)),
        });
        let exposed = |at: Position| {
            !layers[index..]
                .iter()
                .any(|higher| cover_rect(higher.cover).contains(at))
        };
        if let Some(at) = draw_layer(frame, app, editors, hits, palette, visible)
            && exposed(at)
        {
            frame.set_cursor_position(at);
        }
        for i in start..hits.panels.len() {
            let (id, area) = hits.panels[i];
            if let Some(live) = app.window_terminal(id)
                && let Some(child) = children.get_mut(&live.resource)
            {
                let captured =
                    app.panel() == id && app.mode() == Mode::Terminal && app.float().is_none();
                let cursor = |at| captured && exposed(at);
                hits.absorb(child.borrow_mut().draw(frame, area, cursor, palette));
            }
        }
        if let Some(area) = cover {
            hits.overlays.push(crate::input::OverlayHits {
                area,
                panels: start..hits.panels.len(),
                targets: targets..hits.targets.len(),
            });
        }
    }
}

fn draw_layer<'a>(
    frame: &mut Frame,
    app: &App,
    editors: &mut Editors,
    hits: &mut Hits,
    palette: &Palette,
    panes: impl Iterator<Item = &'a naive_ui::Pane>,
) -> Option<Position> {
    let mut cursor = None;
    let body = frame.area();
    for pane in panes {
        let id = pane.id;
        let bounds = pane.bounds;
        let area = Rect::new(
            body.x + bounds.x,
            body.y + bounds.y,
            bounds.width,
            bounds.height,
        );
        if let PaneContent::Text(text) = &pane.content {
            styled_text(frame, palette, hits, id, area, text);
            continue;
        }
        hits.panels.push((id, area));
        if app.window_terminal(id).is_some() {
            hits.targets.push((area, Command::EnterTerminal(id)));
            hits.enter.push((id, Command::EnterTerminal(id)));
            hits.terminal_scroll(id, area);
        } else if let PaneContent::Document(doc) = &pane.content {
            if app.panels.window(id).is_some() && app.window_session(id).is_some() {
                hits.interrupt = app.interrupt_target().map(Command::Interrupt);
            }
            if app.float().is_none()
                && let Some(delay) = doc.redraw_after
            {
                hits.redraw_after(delay);
            }
            crate::document::draw(frame, id, doc, area, hits, palette);
        } else if id == app.panels.native_transcript() {
            hits.interrupt = app.interrupt_target().map(Command::Interrupt);
            emergency_history(frame, palette, app, hits, area);
        } else if id == app.panels.native_prompt() {
            let view = InputView {
                border: true,
                label: "Prompt".into(),
                placeholder: "Write a message…".into(),
                ..Default::default()
            };
            if let Some(draft) = editors.draft(app) {
                let (inner, _) = input_area(palette, frame, app, id, area, &view, false);
                cursor = field(
                    palette,
                    frame,
                    draft,
                    inner,
                    &view.placeholder,
                    editing(app, id),
                )
                .or(cursor);
            }
            hits.targets.push((area, Command::Insert));
            hits.enter.push((id, Command::Insert));
        } else {
            cursor = widget(palette, frame, app, editors, hits, (pane, area)).or(cursor);
        }
    }
    cursor
}

fn emergency_history(frame: &mut Frame, palette: &Palette, app: &App, hits: &mut Hits, area: Rect) {
    let Some(session) = app.current() else { return };
    if let Some(setup) = &session.setup
        && session.turns.is_empty()
    {
        let text = match setup {
            Setup::Deferred => "No working directory".into(),
            Setup::Running { .. } => "Preparing…".into(),
            Setup::Failed(reason) => {
                format!("Setup failed: {}", reason.replace(char::is_control, " "))
            }
        };
        frame.render_widget(
            Paragraph::new(text.fg(palette.fg("muted")))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            area.inner(Margin::new(2, 0)),
        );
        return;
    }
    let mut rows = area.rows().rev();
    if let Some(turn) = session.active_turn()
        && let Some(row) = rows.next()
    {
        let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let state = if turn.status == naive_client::Status::Sending {
            "Sending"
        } else {
            "Running"
        };
        let label = match (&hits.interrupt, app.keymap.prefix) {
            (Some(_), Some(prefix)) if area.width < 30 => format!("Ctrl-{prefix} x interrupt"),
            (Some(_), Some(prefix)) => format!("{state} · Ctrl-{prefix} x interrupt"),
            _ => state.into(),
        };
        let status = Line::from(vec![
            spinner[frame.count() % spinner.len()].fg(palette.fg("accent")),
            " ".into(),
            label.into(),
        ]);
        frame.render_widget(status, row);
        hits.redraw_after(std::time::Duration::from_millis(120));
    }
    let lines = session.turns.iter().rev().flat_map(|turn| {
        let items = turn
            .items
            .iter()
            .rev()
            .flat_map(|item| item.text.lines().rev().chain(item.info.title.lines().rev()));
        items.map(Line::from).chain(
            turn.prompt
                .lines()
                .rev()
                .map(|line| Line::from(line).fg(palette.fg("accent"))),
        )
    });
    for (row, line) in rows.zip(lines) {
        frame.render_widget(line, row);
    }
}

fn widget(
    palette: &Palette,
    frame: &mut Frame,
    app: &App,
    editors: &mut Editors,
    hits: &mut Hits,
    (pane, area): (&naive_ui::Pane, Rect),
) -> Option<Position> {
    let id = pane.id;
    let mut cursor = None;
    if let Some(panel) = app.panels.get(id) {
        if let PaneContent::Input(view) = &pane.content {
            let visual = view.vim
                && id == app.panel()
                && editors.vim_for(app, id).is_some_and(|e| e.visual());
            let (inner, footer_row) = input_area(palette, frame, app, id, area, view, visual);
            if let (Some(footer), Some(row)) = (&view.footer, footer_row) {
                input_footer(palette, frame, id, row, footer, hits);
            }
            if view.vim {
                hits.vim.push(id);
                if let Some(editor) = editors.vim_for(app, id) {
                    cursor = editor.draw(
                        frame,
                        inner,
                        &view.placeholder,
                        (app.panel() == id && app.float().is_none()).then_some(app.mode()),
                        &view.conceal,
                        palette,
                    );
                }
            } else if let Some(input) = editors.vim_for(app, id) {
                cursor = field(
                    palette,
                    frame,
                    input,
                    inner,
                    &view.placeholder,
                    editing(app, id),
                );
            }
            hits.controls
                .extend(view.controls.iter().map(|&action| (id, action)));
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
    cursor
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
    visual: bool,
) -> (Rect, Option<Rect>) {
    let focused = app.panel() == id;
    let mut area = area;
    let margin_top = u16::from(view.margin_top).min(area.height);
    area.y = area.y.saturating_add(margin_top);
    area.height = area.height.saturating_sub(margin_top);
    if let Some(name) = &view.background {
        frame.render_widget(Block::new().bg(palette.bg(name)), area);
    }
    let area = if view.border {
        let border = if focused && app.float().is_none() {
            palette.fg(match app.mode() {
                Mode::Insert => "insert",
                Mode::Terminal => "terminal",
                Mode::Normal if visual => "visual",
                Mode::Normal => "normal",
            })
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
    let top = u16::from(view.top).min(inner.height);
    inner.y = inner.y.saturating_add(top);
    inner.height = inner.height.saturating_sub(top);
    let bottom = u16::from(view.bottom).min(inner.height);
    inner.height = inner.height.saturating_sub(bottom);
    let footer = if view.footer.is_some() && inner.height > 0 && inner.width > 0 {
        inner.height -= 1;
        Some(Rect::new(inner.x, inner.bottom(), inner.width, 1))
    } else {
        None
    };
    (inner, footer)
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

fn field(
    palette: &Palette,
    frame: &mut Frame,
    input: &Vim,
    area: Rect,
    hint: &str,
    focused: bool,
) -> Option<Position> {
    if area.is_empty() {
        return None;
    }
    let (start, column) = input.field_window(area.width.into());
    let line = if input.text().is_empty() {
        hint.fg(palette.fg("muted"))
    } else {
        input.text()[start..].fg(palette.fg("text"))
    };
    frame.render_widget(Paragraph::new(line), area);
    focused.then(|| Position::new(area.x + column as u16, area.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn input_area_handles_zero_and_tiny_heights_without_panicking() {
        let mut app = App::default();
        app.open("/tiny".into());
        app.dispatch(Command::Insert);
        app.dispatch(Command::SetDraft {
            session: app.current().unwrap().id,
            text: "/".into(),
        });
        let palette = Palette(Default::default());
        let id = app.panels.prompt();
        let view = InputView {
            vim: true,
            margin_top: 2,
            top: 1,
            bottom: 1,
            padding: 1,
            border: true,
            footer: Some(naive_ui::Footer {
                left: vec![naive_ui::Span {
                    text: "CLICK".into(),
                    ..Default::default()
                }],
                right: vec![],
                clickable: vec![true],
            }),
            ..Default::default()
        };
        let pane = naive_ui::Pane {
            id,
            bounds: naive_ui::Bounds::default(),
            content: PaneContent::Input(view.clone()),
        };
        for area in [
            Rect::new(0, 0, 12, 0),
            Rect::new(0, 0, 12, 1),
            Rect::new(0, 0, 12, 2),
            Rect::new(0, 0, 12, 3),
            Rect::new(0, 0, 12, 5),
            Rect::new(0, 0, 2, 2),
        ] {
            let mut terminal = Terminal::new(TestBackend::new(12, 8)).unwrap();
            let mut editors = Editors::default();
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    let (inner, footer) = input_area(&palette, frame, &app, id, area, &view, false);
                    assert_eq!(inner.height, 0);
                    assert_eq!(footer, None);
                    frame.buffer_mut().reset();
                    widget(
                        &palette,
                        frame,
                        &app,
                        &mut editors,
                        &mut hits,
                        (&pane, area),
                    );
                })
                .unwrap();
            assert!(
                !hits
                    .targets
                    .iter()
                    .any(|(_, cmd)| matches!(cmd, Command::Activate(_, _))),
                "unexpected footer hit for {area:?}"
            );
            let buf = terminal.backend().buffer();
            for y in area.bottom()..8 {
                for x in 0..12 {
                    assert_eq!(
                        buf[(x, y)].symbol(),
                        " ",
                        "painted outside {area:?} at ({x}, {y})"
                    );
                }
            }
        }
    }
}
