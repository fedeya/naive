//! Paint a visible list window and bind input to the objects in this frame.
use naive_client::{Binding, Command, ItemId, PanelId};
use naive_ui::List;
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::Block};
use unicode_width::UnicodeWidthStr;

use crate::{
    input::{Hits, Scroll, WHEEL, wheel_steps},
    palette::Palette,
};

pub fn draw(
    frame: &mut Frame,
    panel: PanelId,
    list: &List,
    focused: bool,
    area: Rect,
    hits: &mut Hits,
    palette: &Palette,
) {
    frame.render_widget(Block::new().bg(palette.bg("panel")), area);
    let mut lines = area.rows();
    if (list.heading.is_some() || list.button.is_some())
        && let Some(mut line) = lines.next()
    {
        if let Some(button) = &list.button {
            let width = button.width().min(usize::from(line.width)) as u16;
            line.width -= width;
            let target = Rect::new(line.right(), line.y, width, 1);
            frame.render_widget(button.as_str().fg(palette.fg("info")), target);
            hits.targets.push((target, Command::Activate(panel, None)));
        }
        if let Some(heading) = &list.heading {
            let color = if focused { "normal" } else { "text" };
            frame.render_widget(heading.as_str().fg(palette.fg(color)).bold(), line);
        }
    }
    let (Some(nav), Some(top)) = (&list.navigation, lines.next()) else {
        return;
    };
    let activate = |key: &ItemId| Command::Activate(panel, Some(key.clone()));
    navigation(
        hits,
        panel,
        nav,
        Rect::new(area.x, top.y, area.width, area.bottom() - top.y),
        list.row_height,
        None,
    );
    for (i, row) in list.rows.iter().enumerate() {
        let area = Rect::new(
            area.x,
            top.y + i as u16 * list.row_height,
            area.width,
            list.row_height,
        );
        let highlight_row = row.cursor.is_none() && row.selection.is_none();
        let selected = highlight_row && focused && nav.selected == row.key;
        let active = highlight_row && row.active;
        let bg = if let Some(name) = &row.background {
            palette.bg(name)
        } else if selected {
            palette.fg("line")
        } else if active {
            palette.bg("selected")
        } else {
            palette.bg("panel")
        };
        frame.render_widget(Block::new().bg(bg), area);
        for (line, rect) in row.lines.iter().zip(area.rows()) {
            let mut color = bg;
            if row.background.is_none()
                && !selected
                && !active
                && let Some(name) = &line.background
            {
                color = palette.bg(name);
                frame.render_widget(Block::new().bg(color), rect);
            }
            let text = palette.line(&line.spans).bg(color);
            frame.render_widget(text, rect);
            if row.marked {
                for at in rect.positions() {
                    palette.select(&mut frame.buffer_mut()[at]);
                }
            }
            if let Some(range) = &row.selection {
                for x in range.start..range.end.min(rect.width) {
                    palette.select(&mut frame.buffer_mut()[(rect.x + x, rect.y)]);
                }
            }
            if let Some(range) = &row.cursor {
                for x in range.start..range.end.min(rect.width) {
                    frame.buffer_mut()[(rect.x + x, rect.y)]
                        .set_bg(palette.fg("visual"))
                        .set_fg(palette.bg("panel"));
                }
            }
            crate::graphics::draw_line(frame, &mut hits.graphics, rect, line, palette);
        }
        if row.marked && selected && !area.is_empty() {
            frame.buffer_mut()[(area.x, area.y)].set_bg(palette.fg("visual"));
        }
        hits.targets.push((area, activate(&row.key)));
    }
}

pub(crate) fn navigation(
    hits: &mut Hits,
    panel: PanelId,
    nav: &naive_ui::Navigation,
    area: Rect,
    row_height: u16,
    document: Option<i64>,
) {
    let select = |key: &ItemId| Command::SelectItem(panel, key.clone());
    let enter = match document {
        Some(_) => Command::ListKey(panel, "<CR>".into(), document),
        None => Command::Activate(panel, Some(nav.selected.clone())),
    };
    hits.enter.push((panel, enter));
    let go = |target, keys: &str| match document {
        Some(_) => Command::ListKey(panel, keys.into(), document),
        None => select(target),
    };
    for (binding, target, keys) in [
        (Binding::Up, &nav.up, "k"),
        (Binding::Down, &nav.down, "j"),
        (Binding::FirstBlock, &nav.first, "gg"),
        (Binding::ScrollUp, &nav.half_page_up, "<C-u>"),
        (Binding::ScrollDown, &nav.half_page_down, "<C-d>"),
        (Binding::PageUp, &nav.page_up, "<C-b>"),
        (Binding::PageDown, &nav.page_down, "<C-f>"),
    ] {
        hits.bindings.push((panel, binding, go(target, keys)));
    }
    let wheel = |direction: isize| {
        let height = area.height;
        let items = (WHEEL / usize::from(row_height)).max(1);
        wheel_steps(height)
            .map(|n| Command::ScrollList(panel, direction * (n * items) as isize))
            .collect()
    };
    hits.scrolls.push((
        panel,
        Scroll {
            area,
            up: go(&nav.up, "k"),
            down: go(&nav.down, "j"),
            wheel_up: wheel(-1),
            wheel_down: wheel(1),
            end: go(&nav.last, "G"),
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_ui::Navigation;

    #[test]
    fn documents_move_through_their_grammar_and_lists_by_item() {
        let panel = naive_client::App::default().panels.prompt();
        let keys: Vec<_> = (0..9).map(ItemId::Integer).collect();
        let (nav, _) = Navigation::window(&keys, 4, 3, None).unwrap();
        let moves = |document| {
            let mut hits = Hits::default();
            navigation(&mut hits, panel, &nav, Rect::default(), 1, document);
            let (_, scroll) = hits.scrolls.remove(0);
            [scroll.up, scroll.down, scroll.end]
        };
        assert_eq!(
            moves(Some(7)),
            ["k", "j", "G"].map(|keys| Command::ListKey(panel, keys.into(), Some(7)))
        );
        assert_eq!(
            moves(None),
            [3, 5, 8].map(|id| Command::SelectItem(panel, ItemId::Integer(id)))
        );
    }
}
