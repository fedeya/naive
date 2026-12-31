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
    let area = area.intersection(frame.area());
    let background = view.background.as_deref().unwrap_or("panel");
    frame.render_widget(Block::new().bg(palette.bg(background)), area);
    if view.selected.is_none() || area.is_empty() {
        return;
    }
    navigation(hits, panel, area, view.generation, view.searching);
    let outer = area;
    let left = view.left_inset.min(area.width);
    let area = Rect::new(
        area.x + left,
        area.y,
        (area.width - left).saturating_sub(view.right_inset),
        area.height,
    );
    let dragging = hits.document_drag == Some((panel, view.drag_id));
    for (row, rect) in view.rows.iter().zip(area.rows()) {
        let bg = palette.bg(row.line.background.as_deref().unwrap_or(background));
        let left = rect.x.saturating_sub(row.extend).max(outer.x);
        let right = rect.right().saturating_add(row.extend).min(outer.right());
        let mut band = Rect::new(left, rect.y, right.saturating_sub(left), 1);
        if row.background_start > 0 {
            let start = rect.x.saturating_add(row.background_start).min(right);
            band.x = start;
            band.width = right.saturating_sub(start);
        }
        frame.render_widget(Block::new().bg(bg), band);
        for gutter in &row.gutters {
            let slot = Rect::new(
                outer.x.saturating_add(gutter.column),
                rect.y,
                gutter.width,
                1,
            )
            .intersection(outer);
            frame.render_widget(palette.line(&gutter.spans), slot);
            let column = if slot.x < rect.x {
                0
            } else {
                rect.width.saturating_sub(1)
            };
            hits.targets
                .push((slot, Command::ClickItem(panel, row.key.clone(), column)));
        }
        frame.render_widget(palette.line(&row.line.spans), rect);
        let indicator = if view.left_inset > 0
            && row.geometry.row_index.is_some()
            && row
                .line
                .graphics
                .iter()
                .any(|(column, pixels)| *column == 0 && pixels.graphic.is_some())
        {
            rect.x.saturating_sub(1)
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
                    && (row
                        .cursor
                        .iter()
                        .chain(&row.selection)
                        .chain(row.matches.iter().map(|(r, _)| r))
                        .any(|range| range.start < cols.end && range.end > cols.start)
                        || row.selected_bytes.as_ref().is_some_and(|bytes| {
                            row.geometry.cells.iter().any(|(range, source)| {
                                range.start < usize::from(cols.end)
                                    && range.end > usize::from(cols.start)
                                    && bytes.contains(&source.start)
                            })
                        }))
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
            let limit = frame
                .area()
                .right()
                .saturating_sub(indicator)
                .min(rect.width);
            for x in range.start..range.end.min(limit) {
                palette.select(&mut frame.buffer_mut()[(indicator + x, rect.y)]);
            }
        }
        if !dragging && let Some(bytes) = &row.selected_bytes {
            for (cols, source) in row.geometry.cells.iter() {
                if bytes.contains(&source.start) {
                    for x in cols.start..cols.end.min(usize::from(rect.width)) {
                        palette.select(&mut frame.buffer_mut()[(rect.x + x as u16, rect.y)]);
                    }
                }
            }
        }
        if !dragging && let Some(range) = &row.cursor {
            let limit = frame
                .area()
                .right()
                .saturating_sub(indicator)
                .min(rect.width);
            for x in range.start..range.end.min(limit) {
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
    fn adjacent_images_mask_only_the_selected_or_cursor_strip() {
        use naive_ui::{DocumentRow, Graphic, Line, PixelRow, SourceRow};
        use ratatui::{Terminal, backend::TestBackend};
        use std::sync::Arc;
        let image = Arc::new(Graphic {
            width: 32,
            height: 16,
            ..Default::default()
        });
        let pixels = Arc::new(PixelRow {
            cells: vec![[[255; 4]; 2]; 4].into(),
            graphic: Some(image),
            index: 0,
            count: 1,
            cell: (8, 16),
        });
        let panel = naive_client::App::default().panels.prompt();
        let key = naive_client::ItemId::Integer(1);
        let mut view = DocumentView {
            left_inset: 0,
            right_inset: 0,
            top: 0,
            following: false,
            drag_id: 1,
            generation: 1,
            searching: false,
            background: None,
            selected: Some(key.clone()),
            redraw_after: None,
            rows: vec![DocumentRow {
                key,
                background_start: 0,
                underlines: vec![],
                extend: 0,
                gutters: vec![],
                selection: None,
                cursor: None,
                matches: vec![],
                selected_bytes: None,
                line: Line {
                    graphics: vec![(2, Arc::clone(&pixels)), (9, pixels)],
                    spans: vec![],
                    background: None,
                },
                geometry: SourceRow {
                    drag_id: 1,
                    number: 0,
                    mapped: true,
                    generation: 1,
                    revision: 1,
                    item: "t".into(),
                    line: "2".into(),
                    byte: 0,
                    row_index: None,
                    cells: vec![(2..6, 0..1), (9..13, 2..3)].into(),
                },
            }],
        };
        let mut terminal = Terminal::new(TestBackend::new(16, 1)).unwrap();
        for (cursor, selected, xs) in [
            (None, None, vec![2, 9]),
            (Some(2..3), None, vec![9]),
            (None, Some(2..3), vec![2]),
        ] {
            view.rows[0].cursor = cursor;
            view.rows[0].selected_bytes = selected;
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        panel,
                        &view,
                        frame.area(),
                        &mut hits,
                        &Palette(Default::default()),
                    )
                })
                .unwrap();
            for x in [2, 9] {
                assert_eq!(terminal.backend().buffer()[(x, 0)].symbol(), "▀");
            }
            let mut grid = terminal.backend().buffer().clone();
            let layers = crate::graphics::layers(&hits.graphics, &mut grid, (8, 16));
            assert_eq!(
                layers
                    .iter()
                    .map(|i| i.destination[0] / 8)
                    .collect::<Vec<_>>(),
                xs
            );
        }
    }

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

    #[test]
    fn narrow_rects_and_wide_selection_columns_do_not_panic() {
        use naive_ui::{DocumentRow, Line, SourceRow};
        use ratatui::{Terminal, backend::TestBackend};
        let panel = naive_client::App::default().panels.prompt();
        let key = naive_client::ItemId::Integer(1);
        let view = DocumentView {
            left_inset: 1,
            right_inset: 1,
            top: 0,
            following: false,
            drag_id: 1,
            generation: 1,
            searching: false,
            background: None,
            selected: Some(key.clone()),
            redraw_after: None,
            rows: vec![DocumentRow {
                key,
                background_start: 20,
                underlines: vec![0..20, 21..30],
                extend: 5,
                gutters: [(0, "L!"), (4, "R!")]
                    .into_iter()
                    .map(|(column, text)| naive_ui::DocumentGutter {
                        column,
                        width: 1,
                        spans: Box::new([naive_ui::Span {
                            text: text.into(),
                            ..Default::default()
                        }]),
                    })
                    .collect(),
                selection: Some(0..20),
                cursor: Some(0..20),
                matches: vec![],
                selected_bytes: Some(0..10),
                line: Line {
                    spans: vec![],
                    graphics: vec![],
                    background: None,
                },
                geometry: SourceRow {
                    drag_id: 1,
                    number: 0,
                    mapped: true,
                    generation: 1,
                    revision: 1,
                    item: "t".into(),
                    line: "1".into(),
                    byte: 0,
                    row_index: Some(1),
                    cells: vec![(0..40, 0..10)].into(),
                },
            }],
        };
        for area in [
            Rect::new(0, 0, 0, 0),
            Rect::new(0, 0, 2, 1),
            Rect::new(0, 0, 5, 1),
        ] {
            let mut terminal =
                Terminal::new(TestBackend::new(area.width.max(1), area.height.max(1))).unwrap();
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        panel,
                        &view,
                        area,
                        &mut hits,
                        &Palette(Default::default()),
                    )
                })
                .unwrap();
            if area.width == 5 {
                let buffer = terminal.backend().buffer();
                assert_eq!(buffer[(0, 0)].symbol(), "L");
                assert_eq!(buffer[(1, 0)].symbol(), " ");
                assert_eq!(buffer[(4, 0)].symbol(), "R");
            }
        }
    }
}
