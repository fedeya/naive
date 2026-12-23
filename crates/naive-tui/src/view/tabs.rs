use super::*;
use naive_client::ResourceId;
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn short_title(title: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let title = title
        .chars()
        .take(64)
        .collect::<String>()
        .replace(char::is_control, " ");
    if title.width() <= limit {
        return title;
    }
    let mut width = 0;
    let mut label = String::new();
    for grapheme in title.graphemes(true) {
        width += grapheme.width();
        if width >= limit {
            break;
        }
        label.push_str(grapheme);
    }
    label.push('…');
    label
}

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
    let max_width = (width / columns).min(24);
    let first = active
        .saturating_sub(columns / 2)
        .clamp(1, count - columns + 1);
    frame.render_widget(Block::new().bg(palette.bg("panel")), area);
    let mut x = area.x;
    for number in first..first + columns {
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
        let prefix = format!("  {number}: ");
        let title = short_title(title, max_width.saturating_sub(prefix.len() + 1));
        let tone = if number == active { "accent" } else { "muted" };
        let line = Line::from(format!("{prefix}{title} ")).fg(palette.fg(tone));
        let target = Rect::new(x, area.y, line.width().min(max_width) as u16, 1);
        frame.render_widget(line, target);
        hits.targets.push((target, Command::SelectTab(number)));
        x = target.right();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_fit_terminal_cells_and_keep_graphemes_intact() {
        assert_eq!(short_title("zsh", 3), "zsh");
        assert_eq!(short_title("a\nb", 3), "a b");
        assert_eq!(short_title("東京開発", 5), "東京…");
        assert_eq!(short_title("e\u{301}dit", 2), "e\u{301}…");
        assert_eq!(short_title("shell", 0), "");
    }
}
