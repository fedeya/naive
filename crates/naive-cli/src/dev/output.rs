use naive_tui::Picture;
use ratatui::{
    buffer::Cell,
    style::{Color, Modifier},
};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

fn cells(row: &[Cell]) -> impl Iterator<Item = (usize, &Cell)> {
    let mut next = 0;
    row.iter().enumerate().filter(move |&(x, cell)| {
        if x < next {
            return false;
        }
        next = x + cell.symbol().width().max(1);
        true
    })
}

pub fn text(pic: &Picture) -> String {
    let b = pic.buffer();
    b.content
        .chunks(b.area.width as usize)
        .map(|row| {
            let line: String = cells(row).map(|(_, cell)| cell.symbol()).collect();
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn color(c: Color, fallback: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => fallback.into(),
    }
}

pub fn svg(pic: &Picture) -> String {
    let b = pic.buffer();
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}" viewBox="0 0 {0} {1}" shape-rendering="crispEdges" font-family="Menlo,DejaVu Sans Mono,monospace" font-size="15">"#,
        b.area.width * 9,
        b.area.height * 18
    );
    for (y, row) in b.content.chunks(b.area.width as usize).enumerate() {
        let y = y * 18;
        let mut start = 0;
        while start < row.len() {
            let bg = row[start].bg;
            let len = row[start..].iter().take_while(|c| c.bg == bg).count();
            write!(
                out,
                r#"<rect x="{}" y="{y}" width="{}" height="18" fill="{}"/>"#,
                start * 9,
                len * 9,
                color(bg, "black")
            )
            .unwrap();
            start += len;
        }
        for (x, c) in cells(row) {
            if c.symbol() == " " {
                continue;
            }
            let label = c
                .symbol()
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let bold = if c.modifier.contains(Modifier::BOLD) {
                "bold"
            } else {
                "normal"
            };
            let style = if c.modifier.contains(Modifier::ITALIC) {
                "italic"
            } else {
                "normal"
            };
            write!(
                out,
                r#"<text x="{}" y="{}" fill="{}" font-weight="{bold}" font-style="{style}">{label}</text>"#,
                x * 9, y + 14, color(c.fg, "white")
            ).unwrap();
        }
    }
    if let Some(pos) = pic.cursor() {
        write!(
            out,
            r#"<rect x="{}" y="{}" width="9" height="18" fill="white" opacity=".5"/>"#,
            pos.x * 9,
            pos.y * 18
        )
        .unwrap();
    }
    out.push_str("</svg>");
    out
}
