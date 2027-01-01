use crate::{
    graphics::{Strip, draw_line},
    palette::Palette,
};
use naive_ui::{Border, FrameView, Line, Span, TextLayout};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Stylize,
    widgets::{Block, BorderType},
};

pub fn draw_frame(frame: &mut Frame, mut area: Rect, palette: &Palette, view: &FrameView) {
    let FrameView {
        title,
        status,
        footer,
        style,
        border,
        ..
    } = view;
    let margin = area.height.min(view.margin_top.into());
    area.y += margin;
    area.height -= margin;
    if area.is_empty() {
        return;
    }
    if let Some(bg) = &view.background {
        frame.render_widget(Block::new().bg(palette.bg(bg)), area);
    }
    let labels = [title.as_slice(), status, footer];
    let line = match border {
        Border::None => None,
        Border::Single => Some(BorderType::Plain),
        Border::Rounded => Some(BorderType::Rounded),
        Border::Double => Some(BorderType::Double),
    };
    let (block, area) = match line {
        Some(line) => (
            Block::bordered()
                .border_type(line)
                .border_style(palette.fg(style)),
            area,
        ),
        None => (Block::new(), area.inner(Margin::new(1, 0))),
    };
    let edges = if line.is_some() { 2 } else { 0 };
    let room = area.width.saturating_sub(edges);
    frame.render_widget(labelled(block, room, labels, palette), area);
}

/// Every border places the labels in the same cells.
fn labelled<'a>(
    mut block: Block<'a>,
    room: u16,
    labels: [&'a [Span]; 3],
    palette: &Palette,
) -> Block<'a> {
    let [title, status, footer] = labels.map(|spans| palette.line(spans));
    let room = usize::from(room);
    if title.width() + status.width() < room {
        block = block.title(status.right_aligned());
    }
    if footer.width() <= room {
        block = block.title_bottom(footer.right_aligned());
    }
    block.title(title)
}

pub fn rule(frame: &mut Frame, area: Rect, palette: &Palette) {
    let buffer = frame.buffer_mut();
    let left = area.x.checked_sub(1).map(|x| (x, ["├", "╟"]));
    let mut color = palette.fg("line");
    for (x, [single, double]) in left.into_iter().chain([(area.right(), ["┤", "╢"])]) {
        if let Some(cell) = buffer.cell_mut(Position::new(x, area.y)) {
            let joint = match cell.symbol() {
                "│" => single,
                "║" => double,
                _ => continue,
            };
            cell.set_symbol(joint);
            color = cell.fg;
        }
    }
    frame.render_widget("─".repeat(area.width.into()).fg(color), area);
}

pub fn text(
    frame: &mut Frame,
    palette: &Palette,
    area: Rect,
    lines: &[Line],
    layout: TextLayout,
    graphics: &mut Vec<Strip>,
    mut hit: impl FnMut(usize, Rect),
) {
    if area.is_empty() {
        return;
    }
    let height = usize::from(area.height);
    let offset = usize::from(layout.offset);
    let mut draw = |row: Rect, line: &Line, base: usize, wrapped: Option<Vec<(usize, String)>>| {
        if let Some(bg) = &line.background {
            frame.render_widget(Block::new().bg(palette.bg(bg)), row);
        }
        let mut x = row.x;
        let mut paint = |index: usize, text: &str| {
            let span = ratatui::text::Span::styled(text, palette.span(&line.spans[index]).style);
            let width = span.width().min(usize::from(row.right() - x)) as u16;
            if width > 0 {
                let target = Rect::new(x, row.y, width, 1);
                frame.render_widget(span, target);
                hit(base + index, target);
                x += width;
            }
        };
        if let Some(parts) = wrapped {
            for (index, text) in parts {
                paint(index, &text);
            }
        } else {
            for (index, span) in line.spans.iter().enumerate() {
                paint(index, &span.text);
            }
            draw_line(frame, graphics, row, line, palette);
        }
    };
    let mut base = 0;
    if !layout.wrap {
        for (i, line) in lines.iter().take(offset + height).enumerate() {
            if i >= offset {
                draw(
                    Rect::new(area.x, area.y + (i - offset) as u16, area.width, 1),
                    line,
                    base,
                    None,
                );
            }
            base += line.spans.len();
        }
        return;
    }
    if layout.from_end {
        base = lines.iter().map(|l| l.spans.len()).sum();
    }
    let mut rows = Vec::new();
    for n in 0..lines.len() {
        let line = &lines[if layout.from_end {
            lines.len() - 1 - n
        } else {
            n
        }];
        let mut wrapped = naive_ui::wrap_spans(&line.spans, area.width.into());
        if layout.from_end {
            wrapped.reverse();
            base -= line.spans.len();
        }
        rows.extend(wrapped.into_iter().map(|row| (line, base, row)));
        if !layout.from_end {
            base += line.spans.len();
        }
        if rows.len() >= offset + height {
            break;
        }
    }
    if layout.from_end {
        rows.reverse();
    }
    let last = rows.len().saturating_sub(height);
    let start = if layout.from_end {
        last.saturating_sub(offset)
    } else {
        offset.min(last)
    };
    for ((line, base, parts), row) in rows.into_iter().skip(start).zip(area.rows()) {
        draw(row, line, base, Some(parts));
    }
}
