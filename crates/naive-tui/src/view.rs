use crate::palette::Palette;
use naive_ui::vim::buffer::Vim;
use naive_ui::{PaneContent, Workspace};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Stylize},
    widgets::{Block, Paragraph},
};

use crate::{
    Appearance,
    editor::Editors,
    input::{Hits, Scroll, WHEEL, wheel_steps},
};
use naive_client::{App, Command, Mode, PanelId, Panels};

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

fn scroll_target(id: PanelId, area: Rect) -> Scroll {
    let scroll = |step| Command::ScrollPanel {
        panel: id,
        step,
        height: usize::from(area.height),
    };
    let steps = || wheel_steps(area.height);
    let rows = |steps: usize| (steps * WHEEL) as isize;
    Scroll {
        area,
        up: scroll(-1),
        down: scroll(1),
        top: scroll(isize::MIN / 2),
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
    crate::widgets::text(
        frame,
        palette,
        area,
        &text.lines,
        text.layout,
        &mut hits.graphics,
        |action, target| {
            if text.clickable.get(action) == Some(&true) {
                hits.targets.push((
                    target,
                    Command::Activate(id, Some(naive_client::ItemId::Integer(action as i64))),
                ));
            }
        },
    );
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
    let mut frames = Vec::new();
    for pane in panes {
        let id = pane.id;
        let bounds = pane.bounds;
        let area = Rect::new(
            body.x + bounds.x,
            body.y + bounds.y,
            bounds.width,
            bounds.height,
        );
        match &pane.content {
            PaneContent::Frame(view) => {
                crate::widgets::draw_frame(frame, area, palette, view);
                continue;
            }
            PaneContent::Rule => {
                crate::widgets::rule(frame, area, palette);
                continue;
            }
            PaneContent::Text(text) => {
                styled_text(frame, palette, hits, id, area, text);
                if app.panels.focusable(id) {
                    hits.panels.push((id, area));
                    if app.panels.get(id).is_some_and(|p| p.scrollable) {
                        hits.scrolls.push((id, scroll_target(id, area)));
                    }
                }
                continue;
            }
            _ => {}
        }
        let outer = pane.frame.map_or(area, |(b, _)| {
            Rect::new(body.x + b.x, body.y + b.y, b.width, b.height)
        });
        hits.panels.push((id, outer));
        if outer != area {
            frames.push((outer, Command::EditField(id)));
        }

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
        } else {
            cursor = widget(palette, frame, app, editors, hits, (pane, area)).or(cursor);
        }
    }
    hits.targets.extend(frames);
    cursor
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
    if let PaneContent::Input(view) = &pane.content {
        let inner = area;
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
    }
    cursor
}

fn editing(app: &App, id: PanelId) -> bool {
    app.panel() == id && app.mode() == Mode::Insert && app.float().is_none()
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
    fn input_handles_zero_and_tiny_heights_without_panicking() {
        let mut app = App::default();
        app.open("/tiny".into());
        crate::editor::mount_draft(&mut app);
        app.dispatch(Command::Insert);
        app.dispatch(Command::SetDraft {
            session: app.current().unwrap().id,
            text: "/".into(),
        });
        let palette = Palette(Default::default());
        let id = app.panels.prompt();
        let view = naive_ui::InputView {
            vim: true,
            ..Default::default()
        };
        let pane = naive_ui::Pane {
            frame: None,
            id,
            bounds: naive_ui::Bounds::default(),
            content: PaneContent::Input(view),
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
            if !area.is_empty() {
                assert_eq!(buf[(0, 0)].symbol(), "/", "missing draft in {area:?}");
            }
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
