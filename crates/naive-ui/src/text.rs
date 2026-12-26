//! Turn text into styled rows. Each row remembers its byte in the source, so a
//! reading position survives another width or another format.
use std::{borrow::Cow, ops::Range, rc::Rc, sync::Arc};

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
pub use thumbnail::{Graphic, PixelRow, Pixels, Section, Thumbnail, Viewport};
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextAction {
    pub range: Range<usize>,
    pub value: std::sync::Arc<str>,
    pub underline: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TextRow {
    pub actions: Vec<TextAction>,
    /// One-based byte in the source. It grows with every row of text.
    pub offset: usize,
    /// Set on a row without text of the source, such as a gap, a border or part
    /// of an image. Its offset is where the text after it can start, and this
    /// counts the rows that share it.
    pub filler: Option<usize>,
    pub text: String,
    /// End of each styled part. The rest is ordinary text.
    marks: Vec<(usize, TextStyle)>,
    /// Upper and lower RGBA samples per cell for raster rows.
    pub pixels: Option<Box<PixelRow>>,
    pub background: Option<&'static str>,
    /// The level of the heading this row belongs to.
    pub heading: Option<u8>,
    /// Leading columns added by the layout, such as line numbers.
    pub inset: usize,
    /// Columns where a tab of the source became `TAB`.
    pub tabs: Vec<usize>,
    /// Blanks where wrapping broke the line before this row. None starts a line
    /// of the source.
    pub join: Option<String>,
    /// Where this row draws the cells of a table.
    pub cells: Option<Box<Cells>>,
}

/// The cells that a row of a table shows on one row of the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cells {
    /// The row of the table. A row that wraps keeps its number on every line,
    /// and a border has the number of the row before it.
    pub row: usize,
    /// The columns of each cell in a box, without its border and margins. A
    /// border has none, and neither has a table drawn as a list.
    pub columns: Arc<[Range<usize>]>,
    /// Where this row shows text of the cells, in either layout.
    pub text: Vec<CellText>,
}

/// Columns that show the text of one cell without a gap. The layout adds
/// everything else, such as the name of the column, the space that aligns the
/// text and the address of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellText {
    /// The number of the cell in its row.
    pub column: usize,
    /// Empty if the row belongs to the cell and shows none of its text.
    pub columns: Range<usize>,
    /// Blanks where wrapping broke the cell before this row. None starts a line
    /// of the source.
    pub join: Option<String>,
}

impl TextRow {
    pub fn plain(offset: usize, text: String) -> Self {
        Self {
            offset,
            text,
            ..Default::default()
        }
    }

    /// Turn this into a row without text of its own, below another one.
    pub fn fill(mut self, above: Option<&Self>) -> Self {
        let above = above.map(|row| (row.offset, row.filler));
        (self.offset, self.filler) = match above {
            Some((offset, Some(row))) if offset >= self.offset => (offset, Some(row + 1)),
            Some((offset, None)) => (self.offset.max(offset + 1), Some(0)),
            _ => (self.offset, Some(0)),
        };
        self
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

    /// The first offset that text below this row can have.
    fn next_offset(&self) -> usize {
        self.offset + usize::from(self.filler.is_none())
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

    pub fn markdown_tail(
        text: &str,
        width: usize,
        tail: Option<usize>,
    ) -> Vec<std::rc::Rc<TextRow>> {
        markdown::rows_tail(text, width.max(1), tail)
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
            added: false,
        }];
        let glyphs = glyphs(&runs);
        wrap(&glyphs, width.max(1), true)
            .into_iter()
            .map(|range| {
                let start = glyphs.get(range.start).map_or(text.len(), |g| g.source);
                let join = joined(&glyphs, range.start);
                let line = &glyphs[range];
                let mut row = TextRow::plain(start + 1, line.iter().map(|g| g.text).collect());
                row.join = join;
                row.tabs = tabs(line, 0);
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

/// How a tab looks on screen. No grapheme of the source has several spaces.
pub const TAB: &str = "    ";

/// Keep terminal control sequences out of the buffer.
fn visible(glyph: &str) -> &str {
    match glyph {
        "\t" => TAB,
        s if s.chars().any(char::is_control) => "�",
        s => s,
    }
}

// Wrap whole graphemes without collecting them. Output can be very long.
fn plain(text: &str, width: usize) -> Vec<TextRow> {
    let mut rows = Vec::new();
    let mut line = String::new();
    let (mut cells, mut offset) = (0, 1);
    let mut join = None;
    let mut tabs = Vec::new();
    // The source since the last glyph that was not blank.
    let mut blanks = String::new();
    let mut push = |offset, line: &mut String, tabs: &mut Vec<usize>, next| {
        let mut row = TextRow::plain(offset, std::mem::take(line));
        row.tabs = std::mem::take(tabs);
        row.join = std::mem::replace(&mut join, next);
        rows.push(row);
    };
    for (byte, glyph) in text.grapheme_indices(true) {
        if matches!(glyph, "\n" | "\r\n") {
            push(offset, &mut line, &mut tabs, None);
            offset = byte + glyph.len() + 1;
            cells = 0;
            blanks.clear();
            continue;
        }
        let source = glyph;
        let glyph = visible(glyph);
        let size = glyph.width();
        if cells + size > width && cells != 0 {
            push(
                offset,
                &mut line,
                &mut tabs,
                Some(std::mem::take(&mut blanks)),
            );
            offset = byte + 1;
            cells = 0;
        }
        match source {
            "\t" => {
                tabs.push(cells);
                blanks.push('\t');
            }
            " " => blanks.push(' '),
            _ => blanks.clear(),
        }
        cells += size;
        line.push_str(glyph);
    }
    push(offset, &mut line, &mut tabs, None);
    rows
}

/// Styled text, usually copied from the source without changes.
#[derive(Clone)]
struct Run<'a> {
    text: Cow<'a, str>,
    source: Range<usize>,
    style: TextStyle,
    /// The layout adds this text, even if a click on it leads to the source.
    added: bool,
}

struct Glyph<'a> {
    text: &'a str,
    cells: usize,
    source: usize,
    synthetic: bool,
    added: bool,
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
                    added: run.added,
                    style: run.style,
                }
            })
        })
        .collect()
}

/// Break at spaces when possible, or anywhere for code.
fn wrap(glyphs: &[Glyph], width: usize, words: bool) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut start, mut cells, mut space, mut cells_at_space) = (0, 0, None, 0);
    let mut i = 0;
    while let Some(glyph) = glyphs.get(i) {
        let full = i > start && cells + glyph.cells > width;
        if glyph.text == "\n" || (full && words && glyph.text == " ") {
            lines.push(start..i);
            (start, cells, space, cells_at_space) = (i + 1, 0, None, 0);
        } else if full {
            let at = space.filter(|_| words).unwrap_or(i);
            lines.push(start..at);
            cells = if at == i { 0 } else { cells - cells_at_space };
            start = at;
            space = None;
            cells_at_space = 0;
            continue;
        } else {
            cells += glyph.cells;
            if glyph.text == " " && i > start {
                space = Some(i + 1);
                cells_at_space = cells;
            }
        }
        i += 1;
    }
    lines.push(start..glyphs.len());
    lines
}

/// How a row that starts at this glyph continues the previous one. Spaces at a
/// break are invisible on screen, so the row has to remember them.
fn joined(glyphs: &[Glyph], start: usize) -> Option<String> {
    Some(blanks(glyphs, start)?.iter().map(blank).collect())
}

fn blanks<'a, 'b>(glyphs: &'a [Glyph<'b>], start: usize) -> Option<&'a [Glyph<'b>]> {
    let before = &glyphs[..start];
    if before.last()?.text == "\n" {
        return None;
    }
    let count = before.iter().rev().take_while(|g| is_blank(g)).count();
    Some(&before[start - count..])
}

fn is_blank(glyph: &Glyph) -> bool {
    matches!(glyph.text, " " | TAB)
}

fn blank(glyph: &Glyph) -> char {
    if glyph.text == TAB { '\t' } else { ' ' }
}

/// Find the text of a cell on a row that starts at this column and shows this
/// part of the cell.
fn cell_text(
    text: &mut Vec<CellText>,
    column: usize,
    glyphs: &[Glyph],
    part: Range<usize>,
    mut at: usize,
) {
    let own = |blanks: &[Glyph]| blanks.iter().filter(|g| !g.added).map(blank).collect();
    let mut join = blanks(glyphs, part.start).map(own);
    let mut line = &glyphs[part.clone()];
    // The next row has the blanks at its break.
    while part.end < glyphs.len()
        && let Some((last, rest)) = line.split_last()
        && is_blank(last)
    {
        line = rest;
    }
    let first = text.len();
    let mut open = false;
    for glyph in line {
        let columns = at..at + glyph.cells;
        at = columns.end;
        if glyph.added {
            open = false;
        } else if open && let Some(last) = text.last_mut() {
            last.columns.end = columns.end;
        } else {
            open = true;
            let join = join.take();
            text.push(CellText {
                column,
                columns,
                join,
            });
        }
    }
    if text.len() == first {
        text.push(CellText {
            column,
            columns: 0..0,
            join,
        });
    }
}

/// Find the tabs of a row whose text starts at this column.
fn tabs(line: &[Glyph], mut column: usize) -> Vec<usize> {
    let mut tabs = Vec::new();
    for glyph in line {
        if glyph.text == TAB {
            tabs.push(column);
        }
        column += glyph.cells;
    }
    tabs
}

#[derive(Default)]
struct Writer {
    rows: Vec<TextRow>,
    /// The row above the first one, when another writer made it.
    above: Option<Rc<TextRow>>,
}

impl Writer {
    /// Add a row that starts at a byte of the source.
    fn push<'a>(
        &mut self,
        source: usize,
        parts: impl IntoIterator<Item = (&'a str, TextStyle)>,
        background: Option<&'static str>,
    ) {
        let next = self
            .rows
            .last()
            .or(self.above.as_deref())
            .map_or(1, TextRow::next_offset);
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

    /// The last row is a decoration, without text of the source.
    fn fill(&mut self) {
        if let Some(row) = self.rows.pop() {
            let row = row.fill(self.rows.last().or(self.above.as_deref()));
            self.rows.push(row);
        }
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
        // A row without text comes before the text at its offset.
        let place = |row: &TextRow| (row.offset, row.filler.is_none(), row.filler);
        assert!(rows.windows(2).all(|w| place(&w[0]) < place(&w[1])));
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
    fn rows_know_which_line_breaks_come_from_wrapping() {
        let joins = |rows: Vec<TextRow>| -> Vec<_> {
            let row = |row: TextRow| (row.inset, row.join);
            rows.into_iter().map(row).collect()
        };
        let join = |blanks: &str| Some(blanks.to_owned());
        let text = "one two\nabcdefghi";
        let expected = [(0, None), (0, join(" ")), (0, None), (0, join(""))];
        assert_eq!(joins(TextFormat::Plain.message_rows(text, 5)), expected);
        assert_eq!(joins(TextFormat::Markdown.rows(text, 5)), expected);
        assert_eq!(
            joins(TextFormat::Plain.rows("abc def\ng", 4))[1..],
            [(0, join(" ")), (0, None)]
        );
        // Only wrapped rows hide the indent of a list. Code never shows its margin.
        let list = joins(TextFormat::Markdown.rows("- one two", 12));
        assert_eq!(list, [(0, None)]);
        let list = joins(TextFormat::Markdown.rows("- one two three", 12));
        assert_eq!(list, [(0, None), (2, join(" "))]);
        let code = joins(TextFormat::Markdown.rows("```\na\nb\n```", 12));
        assert_eq!(code, [(1, None), (1, None)]);
        let code = joins(TextFormat::Markdown.rows("```\nabc  def\n```", 7));
        assert_eq!(code, [(1, None), (1, join("  "))]);
        let quote = joins(TextFormat::Markdown.rows("> a\n>\n> - b", 12));
        assert_eq!(quote, [(2, None), (2, None), (2, None)]);
        // The space moves to the next row unless words stay together.
        let text = "\ta\tb\t c";
        for (rows, blanks, rest) in [
            (TextFormat::Plain.rows(text, 14), "\t", " c"),
            (TextFormat::Plain.message_rows(text, 14), "\t ", "c"),
        ] {
            assert_eq!(rows[0].tabs, [0, 5, 10]);
            assert_eq!(rows[1].join, join(blanks));
            assert_eq!(rows[1].text, rest);
        }
        let code = TextFormat::Markdown.rows("```\n\ta\n```", 12);
        assert_eq!(code[0].tabs, [1]);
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
