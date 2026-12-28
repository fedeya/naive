use crate::{
    input::{Hits, Scroll, WHEEL, wheel_steps},
    palette::Palette,
};
use naive_client::{Binding, Command, PanelId};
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
    if view.selected.is_none() {
        return;
    }
    navigation(hits, panel, area, view.generation, view.searching);
    let area = area.inner(ratatui::layout::Margin::new(view.margin, 0));
    let dragging = hits.document_drag == Some((panel, view.drag_id));
    for (row, rect) in view.rows.iter().zip(area.rows()) {
        let bg = palette.bg(row.line.background.as_deref().unwrap_or(background));
        let mut band = Rect::new(rect.x - row.extend, rect.y, rect.width + row.extend * 2, 1);
        if row.background_start > 0 {
            band.x = rect.x + row.background_start;
            band.width = rect.width - row.background_start + row.extend;
        }
        frame.render_widget(Block::new().bg(bg), band);
        frame.render_widget(palette.line(&row.line.spans), rect);
        let indicator = if view.margin > 0
            && row.geometry.row_index.is_some()
            && row
                .line
                .graphics
                .iter()
                .any(|(column, pixels)| *column == 0 && pixels.graphic.is_some())
        {
            rect.x - 1
        } else {
            rect.x
        };
        crate::graphics::draw_line_with_overlays(
            frame,
            &mut hits.graphics,
            rect,
            &row.line,
            palette,
            |cols| {
                !dragging
                    && indicator == rect.x
                    && row
                        .cursor
                        .iter()
                        .chain(&row.selection)
                        .any(|range| range.start < cols.end && range.end > cols.start)
            },
        );
        for range in &row.underlines {
            for x in range.start..range.end.min(rect.width) {
                frame.buffer_mut()[(rect.x + x, rect.y)]
                    .modifier
                    .insert(ratatui::style::Modifier::UNDERLINED);
            }
        }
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
                palette.select(&mut frame.buffer_mut()[(indicator + x, rect.y)]);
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
                frame.buffer_mut()[(indicator + x, rect.y)]
                    .set_bg(palette.fg("visual"))
                    .set_fg(palette.bg("panel"));
            }
        }
        hits.targets
            .push((rect, Command::Activate(panel, Some(row.key.clone()))));
        hits.documents.push((panel, rect, row.geometry.clone()));
    }
}

fn navigation(hits: &mut Hits, panel: PanelId, area: Rect, generation: i64, searching: bool) {
    let key = |keys: &str| Command::ListKey(panel, keys.into(), Some(generation));
    hits.enter.push((panel, key("<CR>")));
    if searching {
        hits.escape.push((panel, key("<Esc>")));
    }
    for (binding, keys) in [
        (Binding::ToggleFold, "za"),
        (Binding::Up, "k"),
        (Binding::Down, "j"),
        (Binding::FirstBlock, "gg"),
        (Binding::ScrollUp, "<C-u>"),
        (Binding::ScrollDown, "<C-d>"),
        (Binding::PageUp, "<C-b>"),
        (Binding::PageDown, "<C-f>"),
    ] {
        hits.bindings.push((panel, binding, key(keys)));
    }
    let wheel = |direction: isize| {
        wheel_steps(area.height)
            .map(|n| Command::ScrollList(panel, direction * (n * WHEEL) as isize))
            .collect()
    };
    hits.scrolls.push((
        panel,
        Scroll {
            area,
            up: key("<Up>"),
            down: key("<Down>"),
            wheel_up: wheel(-1),
            wheel_down: wheel(1),
            end: key("G"),
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_move_through_their_grammar() {
        let panel = naive_client::App::default().panels.prompt();
        let mut hits = Hits::default();
        navigation(&mut hits, panel, Rect::new(0, 0, 40, 6), 7, true);
        let key = |keys: &str| Command::ListKey(panel, keys.into(), Some(7));
        let (_, scroll) = hits.scrolls.remove(0);
        assert_eq!(
            [scroll.up, scroll.down, scroll.end],
            ["<Up>", "<Down>", "G"].map(key)
        );
        assert!(hits.bindings.contains(&(panel, Binding::Up, key("k"))));
        assert!(hits.bindings.contains(&(panel, Binding::Down, key("j"))));
        assert!(
            hits.bindings
                .contains(&(panel, Binding::FirstBlock, key("gg")))
        );
        assert_eq!(hits.escape, [(panel, key("<Esc>"))]);
        assert_eq!(
            scroll.wheel_up,
            [-3, -6].map(|n| Command::ScrollList(panel, n))
        );
        assert_eq!(
            scroll.wheel_down,
            [3, 6].map(|n| Command::ScrollList(panel, n))
        );
    }
}
