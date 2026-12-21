//! Paint a visible list window and bind input to the objects in this frame.
use naive_client::{Command, ItemId, PanelId};
use naive_ui::List;
use ratatui::{Frame, layout::Rect, style::Stylize, text::Line, widgets::Block};

use crate::{
    input::{Hits, Scroll},
    view::{AMBER, LINE, MINT, MUTED, PANEL, SELECTED, SKY, TEXT},
};

pub fn draw(
    frame: &mut Frame,
    panel: PanelId,
    list: &List,
    focused: bool,
    area: Rect,
    hits: &mut Hits,
) {
    frame.render_widget(Block::new().bg(PANEL), area);
    let mut lines = area.rows();
    if let Some(heading) = &list.heading
        && let Some(line) = lines.next()
    {
        frame.render_widget(
            heading
                .as_str()
                .fg(if focused { MINT } else { TEXT })
                .bold(),
            line,
        );
    }
    if let Some(button) = &list.button
        && let Some(line) = lines.next()
    {
        frame.render_widget(button.as_str().fg(SKY), line);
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
            wheel_up: select(&nav.up),
            wheel_down: select(&nav.down),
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
        let bg = if focused && nav.selected == row.key {
            LINE
        } else if row.active {
            SELECTED
        } else {
            PANEL
        };
        frame.render_widget(Block::new().bg(bg), area);
        for (line, rect) in row.lines.iter().zip(area.rows()) {
            let spans = line.iter().map(|span| {
                let color = match span.style.as_str() {
                    "muted" => MUTED,
                    "accent" => MINT,
                    "info" => SKY,
                    "warning" => AMBER,
                    _ => TEXT,
                };
                span.text.as_str().fg(color)
            });
            frame.render_widget(Line::from_iter(spans).bg(bg), rect);
        }
        hits.targets.push((area, activate(&row.key)));
    }
}
