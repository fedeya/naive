//! Paint a visible list window and bind input to the objects in this frame.
use naive_client::{Command, ItemId, PanelId};
use naive_ui::List;
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::Block};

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
    if let Some(heading) = &list.heading
        && let Some(line) = lines.next()
    {
        frame.render_widget(
            heading
                .as_str()
                .fg(if focused {
                    palette.fg("normal")
                } else {
                    palette.fg("text")
                })
                .bold(),
            line,
        );
    }
    if let Some(button) = &list.button
        && let Some(line) = lines.next()
    {
        frame.render_widget(button.as_str().fg(palette.fg("info")), line);
        hits.targets.push((line, Command::Activate(panel, None)));
    }
    let (Some(nav), Some(top)) = (&list.navigation, lines.next()) else {
        return;
    };
    let select = |key: &ItemId| Command::SelectItem(panel, key.clone());
    let activate = |key: &ItemId| Command::Activate(panel, Some(key.clone()));
    hits.enter.push((panel, activate(&nav.selected)));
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
        let bg = if let Some(name) = &row.background {
            palette.bg(name)
        } else if focused && nav.selected == row.key {
            palette.fg("line")
        } else if row.active {
            palette.bg("selected")
        } else {
            palette.bg("panel")
        };
        frame.render_widget(Block::new().bg(bg), area);
        for (line, rect) in row.lines.iter().zip(area.rows()) {
            frame.render_widget(palette.line(line).bg(bg), rect);
        }
        hits.targets.push((area, activate(&row.key)));
    }
}
