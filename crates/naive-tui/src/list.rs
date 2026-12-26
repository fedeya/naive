//! Paint a visible list window and bind input to the objects in this frame.
use naive_client::{Binding, Command, ItemId, PanelId};
use naive_ui::List;
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::Block};
use unicode_width::UnicodeWidthStr;

use crate::{
    input::{Hits, Scroll},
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
    let select = |key: &ItemId| Command::SelectItem(panel, key.clone());
    let activate = |key: &ItemId| Command::Activate(panel, Some(key.clone()));
    hits.enter.push((panel, activate(&nav.selected)));
    for (binding, target) in [
        (Binding::Up, &nav.up),
        (Binding::Down, &nav.down),
        (Binding::FirstBlock, &nav.first),
        (Binding::ScrollUp, &nav.half_page_up),
        (Binding::ScrollDown, &nav.half_page_down),
        (Binding::PageUp, &nav.page_up),
        (Binding::PageDown, &nav.page_down),
    ] {
        hits.bindings.push((panel, binding, select(target)));
    }
    hits.scrolls.push((
        panel,
        Scroll {
            area: Rect::new(area.x, top.y, area.width, area.bottom() - top.y),
            up: select(&nav.up),
            down: select(&nav.down),
            wheel_up: vec![select(&nav.up)],
            wheel_down: vec![select(&nav.down)],
            end: select(&nav.last),
        },
    ));
    for (i, row) in list.rows.iter().enumerate() {
        let area = Rect::new(
            area.x,
            top.y + i as u16 * list.row_height,
            area.width,
            list.row_height,
        );
        let selected = focused && nav.selected == row.key;
        let bg = if let Some(name) = &row.background {
            palette.bg(name)
        } else if selected {
            palette.fg("line")
        } else if row.active {
            palette.bg("selected")
        } else {
            palette.bg("panel")
        };
        frame.render_widget(Block::new().bg(bg), area);
        for (line, rect) in row.lines.iter().zip(area.rows()) {
            let mut color = bg;
            if row.background.is_none()
                && !selected
                && !row.active
                && let Some(name) = &line.background
            {
                color = palette.bg(name);
                frame.render_widget(Block::new().bg(color), rect);
            }
            let text = palette.line(&line.spans).bg(color);
            let prefix = text.width().min(usize::from(rect.width)) as u16;
            frame.render_widget(text, rect);
            if let Some(pixels) = &line.pixels
                && prefix < rect.width
            {
                let image = Rect::new(rect.x + prefix, rect.y, rect.width - prefix, 1);
                crate::graphics::record(&mut hits.graphics, image, pixels);
                frame.render_widget(crate::graphics::line(pixels, palette), image);
            }
            if row.marked {
                let width = if line.pixels.is_some() {
                    prefix
                } else {
                    rect.width
                };
                for at in Rect::new(rect.x, rect.y, width, 1).positions() {
                    palette.select(&mut frame.buffer_mut()[at]);
                }
            }
        }
        // Show which end moves while extending a selection.
        if row.marked && selected && !area.is_empty() {
            frame.buffer_mut()[(area.x, area.y)].set_bg(palette.fg("visual"));
        }
        hits.targets.push((area, activate(&row.key)));
    }
}
