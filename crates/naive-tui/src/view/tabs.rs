use super::*;
use naive_client::ResourceId;
use std::collections::HashMap;

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    children: &mut HashMap<ResourceId, crate::terminal::Terminal>,
    hits: &mut Hits,
    palette: &Palette,
) {
    // A quiet foreground job may never print a title or any output.
    hits.redraw_at = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
    let active = app.tab_number();
    let count = app.tab_count();
    let width = usize::from(area.width);
    let columns = count.min(width / 10).max(1);
    let cell = (width / columns).min(22);
    let first = active
        .saturating_sub(columns / 2)
        .clamp(1, count - columns + 1);
    frame.render_widget(Block::new().bg(palette.bg("panel")), area);
    for (position, number) in (first..first + columns).enumerate() {
        let Some((name, resource)) = app.tab_label(number) else {
            continue;
        };
        let title = if !name.is_empty() {
            name
        } else if let Some(resource) = resource {
            children
                .get_mut(&resource)
                .map(|term| term.title())
                .filter(|s| !s.is_empty())
                .unwrap_or("shell")
        } else if app.current().is_some() {
            "Agent"
        } else {
            "Home"
        };
        let title = title
            .chars()
            .take(64)
            .collect::<String>()
            .replace(char::is_control, " ");
        let label = format!(" {number} {title} ");
        let line = if number == active {
            Line::from(label)
                .fg(palette.bg("base"))
                .bg(palette.fg("accent"))
                .bold()
        } else {
            Line::from(label).fg(palette.fg("text"))
        };
        let target = Rect::new(area.x + (position * cell) as u16, area.y, cell as u16, 1);
        frame.render_widget(line, target);
        hits.targets.push((target, Command::SelectTab(number)));
    }
}
