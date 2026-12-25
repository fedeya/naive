//! Turn text into styled rows. Each row remembers its byte in the source, so a
//! reading position survives another width or another format.
use std::{borrow::Cow, ops::Range};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

mod diff;
mod html;
mod markdown;
mod syntax;
mod thumbnail;
mod tool;
pub use diff::{DiffLine, parse_diff};
pub use html::{HtmlRows, html_rows};
pub use syntax::highlight_rows;
pub use thumbnail::{Graphic, PixelRow, Thumbnail};
pub use tool::ToolBody;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextFormat {
    #[default]
    Plain,
    Markdown,
    Diff,
}

/// Style names match the ones in Lua. An empty tone is ordinary text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub tone: &'static str,
    pub bold: bool,
    pub italic: bool,
}

impl TextStyle {
    const fn tone(tone: &'static str) -> Self {
        Self {
            tone,
            bold: false,
            italic: false,
        }
    }
}

const MUTED: TextStyle = TextStyle::tone("muted");

/// Source bytes before layout, terminal columns on a rendered row.
#[derive(Debug, Clone)]
pub struct TextAction {
    pub range: Range<usize>,
    pub value: std::sync::Arc<str>,
    pub underline: bool,
}

#[derive(Debug, Default)]
pub struct TextRow {
    pub actions: Vec<TextAction>,
    /// One-based byte in the source. It grows with every row.
    pub offset: usize,
    pub text: String,
    /// End of each styled part. The rest is ordinary text.
    marks: Vec<(usize, TextStyle)>,
    /// Upper and lower RGBA samples per cell for raster rows.
    pub pixels: Option<Box<PixelRow>>,
    pub background: Option<&'static str>,
}

impl TextRow {
    pub fn plain(offset: usize, text: String) -> Self {
        Self {
            offset,
            text,
            ..Default::default()
        }
    }

    pub fn muted(offset: usize, text: String) -> Self {
        let marks = vec![(text.len(), MUTED)];
        Self {
            offset,
            text,
            marks,
            ..Default::default()
        }
    }

    fn map_actions(&mut self, actions: &[TextAction], glyphs: &[Glyph], mut column: usize) {
        if actions.is_empty() {
            return;
        }
        for glyph in glyphs {
            let start = column;
            column += glyph.cells;
            if glyph.synthetic || glyph.cells == 0 {
                continue;
            }
            let index = actions.partition_point(|action| action.range.end <= glyph.source);
            if let Some(action) = actions.get(index)
                && action.range.contains(&glyph.source)
            {
                if let Some(last) = self.actions.last_mut()
                    && last.range.end == start
                    && std::sync::Arc::ptr_eq(&last.value, &action.value)
                {
                    last.range.end = column;
                } else {
                    self.actions.push(TextAction {
                        range: start..column,
                        ..action.clone()
                    });
                }
            }
        }
    }

    pub fn spans(&self) -> impl Iterator<Item = (&str, TextStyle)> {
        let rest = (self.text.len(), TextStyle::default());
        let mut start = 0;
        self.marks
            .iter()
            .copied()
            .chain([rest])
            .filter_map(move |(end, style)| {
                let text = &self.text[start..end];
                start = end;
                (!text.is_empty()).then_some((text, style))
            })
    }
}

impl TextFormat {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "text" => Self::Plain,
            "markdown" => Self::Markdown,
            "diff" => Self::Diff,
            _ => return None,
        })
    }

    /// Prefer word boundaries in plain conversation text. Tool output
    /// keeps its fixed columns through the regular plain formatter.
    pub fn message_rows(self, text: &str, width: usize) -> Vec<TextRow> {
        self.message_rows_with_actions(text, width, &[])
    }

    pub fn message_rows_with_actions(
        self,
        text: &str,
        width: usize,
        actions: &[TextAction],
    ) -> Vec<TextRow> {
        if self == Self::Markdown {
            return markdown::rows(text, width.max(1), actions);
        }
        if self != Self::Plain {
            return self.rows(text, width);
        }
        let runs = [Run {
            text: text.into(),
            source: 0..text.len(),
            style: TextStyle::default(),
        }];
        let glyphs = glyphs(&runs);
        wrap(&glyphs, width.max(1), true)
            .into_iter()
            .map(|range| {
                let start = glyphs.get(range.start).map_or(text.len(), |g| g.source);
                let line = &glyphs[range];
                let mut row = TextRow::plain(start + 1, line.iter().map(|g| g.text).collect());
                row.map_actions(actions, line, 0);
                row
            })
            .collect()
    }

    /// There is always at least one row.
    pub fn rows(self, text: &str, width: usize) -> Vec<TextRow> {
        let width = width.max(1);
        let rows = match self {
            Self::Plain => return plain(text, width),
            Self::Markdown => markdown::rows(text, width, &[]),
            Self::Diff => diff::rows(text, width),
        };
        if rows.is_empty() {
            return vec![TextRow::plain(1, String::new())];
        }
        rows
    }
}

/// Keep terminal control sequences out of the buffer.
fn visible(glyph: &str) -> &str {
    match glyph {
        "\t" => "    ",
        s if s.chars().any(char::is_control) => "�",
        s => s,
    }
}

// Wrap whole graphemes without collecting them. Output can be very long.
fn plain(text: &str, width: usize) -> Vec<TextRow> {
    let mut rows = Vec::new();
    let mut line = String::new();
    let (mut cells, mut offset) = (0, 1);
    for (byte, glyph) in text.grapheme_indices(true) {
        if matches!(glyph, "\n" | "\r\n") {
            rows.push(TextRow::plain(offset, std::mem::take(&mut line)));
            offset = byte + glyph.len() + 1;
            cells = 0;
            continue;
        }
        let glyph = visible(glyph);
        let size = glyph.width();
        if cells + size > width && cells != 0 {
            rows.push(TextRow::plain(offset, std::mem::take(&mut line)));
            offset = byte + 1;
            cells = 0;
        }
        cells += size;
        line.push_str(glyph);
    }
    rows.push(TextRow::plain(offset, line));
    rows
}

/// Styled text, usually copied from the source without changes.
#[derive(Clone)]
struct Run<'a> {
    text: Cow<'a, str>,
    source: Range<usize>,
    style: TextStyle,
}

struct Glyph<'a> {
    text: &'a str,
    cells: usize,
    source: usize,
    synthetic: bool,
    style: TextStyle,
}

fn glyphs<'a>(runs: &'a [Run]) -> Vec<Glyph<'a>> {
    runs.iter()
        .flat_map(|run| {
            // An escape or an entity has another length in the source.
            let exact = run.text.len() == run.source.len();
            run.text.grapheme_indices(true).map(move |(at, text)| {
                let text = match text {
                    "\n" | "\r\n" => "\n",
                    text => visible(text),
                };
                Glyph {
                    text,
                    cells: if text == "\n" { 0 } else { text.width() },
                    source: run.source.start + if exact { at } else { 0 },
                    synthetic: run.source.is_empty(),
                    style: run.style,
                }
            })
        })
        .collect()
}

/// Break at spaces when possible, or anywhere for code.
fn wrap(glyphs: &[Glyph], width: usize, words: bool) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut start, mut cells, mut space) = (0, 0, None);
    let mut i = 0;
    while let Some(glyph) = glyphs.get(i) {
        let full = i > start && cells + glyph.cells > width;
        if glyph.text == "\n" || (full && words && glyph.text == " ") {
            lines.push(start..i);
            (start, cells, space) = (i + 1, 0, None);
        } else if full {
            let at = space.filter(|_| words).unwrap_or(i);
            lines.push(start..at);
            start = at;
            cells = glyphs[start..i].iter().map(|g| g.cells).sum();
            space = None;
            continue;
        } else {
            cells += glyph.cells;
            if glyph.text == " " && i > start {
                space = Some(i + 1);
            }
        }
        i += 1;
    }
    lines.push(start..glyphs.len());
    lines
}

#[derive(Default)]
struct Writer {
    rows: Vec<TextRow>,
}

impl Writer {
    /// Add a row that starts at a byte of the source. Decorations have none of
    /// their own, so they take the next free position.
    fn push<'a>(
        &mut self,
        source: usize,
        parts: impl IntoIterator<Item = (&'a str, TextStyle)>,
        background: Option<&'static str>,
    ) {
        let next = self.rows.last().map_or(1, |row| row.offset + 1);
        let mut row = TextRow {
            offset: next.max(source + 1),
            background,
            ..Default::default()
        };
        for (text, style) in parts {
            row.text.push_str(text);
            match row.marks.last_mut() {
                Some((end, last)) if *last == style => *end = row.text.len(),
                _ => row.marks.push((row.text.len(), style)),
            }
        }
        self.rows.push(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn texts(rows: &[TextRow]) -> Vec<&str> {
        rows.iter().map(|row| row.text.as_str()).collect()
    }

    /// Scrolling needs every row to have a later position than the previous one.
    pub(super) fn ordered(rows: &[TextRow]) {
        assert!(rows.windows(2).all(|w| w[0].offset < w[1].offset));
    }

    #[test]
    fn plain_messages_keep_words_together_without_interpreting_markdown() {
        let text = "try *this* word.\n\n🍊";
        let rows = TextFormat::Plain.message_rows(text, 15);
        ordered(&rows);
        assert_eq!(texts(&rows), ["try *this* ", "word.", "", "🍊"]);
        assert_eq!(rows[1].offset, text.find("word").unwrap() + 1);
        assert_eq!(rows[3].offset, text.find('🍊').unwrap() + 1);
    }

    #[test]
    fn plain_text_keeps_graphemes_and_original_offsets() {
        let rows = TextFormat::Plain.rows("e\u{301}🍊a\r\nb\x1b", 3);
        assert_eq!(texts(&rows), ["e\u{301}🍊", "a", "b�"]);
        assert_eq!((rows[1].offset, rows[2].offset), (8, 11));
        for format in [TextFormat::Plain, TextFormat::Markdown, TextFormat::Diff] {
            assert_eq!(texts(&format.rows("", 10)), [""]);
        }
    }
}
