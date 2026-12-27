use crate::{
    input::{Hits, Scroll, WHEEL, wheel_steps},
    palette::Palette,
};
use naive_client::{Binding, Command, ItemId, PanelId};
use naive_ui::DocumentView;
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::Block};

pub fn draw(
    frame: &mut Frame,
    panel: PanelId,
    view: &DocumentView,
    area: Rect,
    hits: &mut Hits,
    palette: &Palette,
) {
    let background = view.background.as_deref().unwrap_or("panel");
    frame.render_widget(Block::new().bg(palette.bg(background)), area);
    let Some(nav) = &view.navigation else { return };
    hits.bindings.push((
        panel,
        naive_client::Binding::ToggleFold,
        Command::ListKey(panel, "za".into(), Some(view.generation)),
    ));
    navigation(hits, panel, nav, area, view.generation);
    let area = area.inner(ratatui::layout::Margin::new(view.margin, 0));
    let dragging = hits.document_drag == Some((panel, view.drag_id));
    for (row, rect) in view.rows.iter().zip(area.rows()) {
        let bg = palette.bg(row.line.background.as_deref().unwrap_or(background));
        let band = Rect::new(rect.x - row.extend, rect.y, rect.width + row.extend * 2, 1);
        frame.render_widget(Block::new().bg(bg), band);
        frame.render_widget(palette.line(&row.line.spans).bg(bg), rect);
        let covered = |x: u16| {
            row.selection.as_ref().is_some_and(|r| r.contains(&x))
                || row.selected_bytes.as_ref().is_some_and(|bytes| {
                    row.geometry.cells.iter().any(|(cols, source)| {
                        cols.contains(&usize::from(x)) && bytes.contains(&source.start)
                    })
                })
        };
        for (range, style) in row.matches.iter().filter(|_| !dragging) {
            for x in (range.start..range.end.min(rect.width)).filter(|&x| !covered(x)) {
                palette.mark(&mut frame.buffer_mut()[(rect.x + x, rect.y)], style);
            }
        }
        if !dragging && let Some(range) = &row.selection {
            for x in range.start..range.end.min(rect.width) {
                palette.select(&mut frame.buffer_mut()[(rect.x + x, rect.y)]);
            }
        }
        if !dragging && let Some(bytes) = &row.selected_bytes {
            for (cols, source) in row.geometry.cells.iter() {
                if bytes.contains(&source.start) {
                    for x in cols.clone() {
                        palette.select(&mut frame.buffer_mut()[(rect.x + x as u16, rect.y)]);
                    }
                }
            }
        }
        if !dragging && let Some(range) = &row.cursor {
            for x in range.start..range.end.min(rect.width) {
                frame.buffer_mut()[(rect.x + x, rect.y)]
                    .set_bg(palette.fg("visual"))
                    .set_fg(palette.bg("panel"));
            }
        }
        crate::graphics::draw_line(frame, &mut hits.graphics, rect, &row.line, palette);
        hits.targets
            .push((rect, Command::Activate(panel, Some(row.key.clone()))));
        hits.documents.push((panel, rect, row.geometry.clone()));
    }
}

fn navigation(
    hits: &mut Hits,
    panel: PanelId,
    nav: &naive_ui::Navigation,
    area: Rect,
    generation: i64,
) {
    let select = |key: &ItemId| Command::SelectItem(panel, key.clone());
    let enter = Command::ListKey(panel, "<CR>".into(), Some(generation));
    hits.enter.push((panel, enter));
    for (binding, target) in [
        (Binding::Up, &nav.up),
        (Binding::Down, &nav.down),
        (Binding::FirstBlock, &nav.first),
    ] {
        hits.bindings.push((panel, binding, select(target)));
    }
    for (binding, keys) in [
        (Binding::ScrollUp, "<C-u>"),
        (Binding::ScrollDown, "<C-d>"),
        (Binding::PageUp, "<C-b>"),
        (Binding::PageDown, "<C-f>"),
    ] {
        let command = Command::ListKey(panel, keys.into(), Some(generation));
        hits.bindings.push((panel, binding, command));
    }
    let wheel = |direction: isize| {
        let height = area.height;
        let items = WHEEL;
        wheel_steps(height)
            .map(|n| Command::ScrollList(panel, direction * (n * items) as isize))
            .collect()
    };
    hits.scrolls.push((
        panel,
        Scroll {
            area,
            up: select(&nav.up),
            down: select(&nav.down),
            wheel_up: wheel(-1),
            wheel_down: wheel(1),
            end: select(&nav.last),
        },
    ));
}
