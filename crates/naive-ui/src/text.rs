//! Turn text into styled rows. Each row remembers its byte in the source, so a
//! reading position survives another width or another format.
use std::{
    borrow::{Borrow, Cow},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
use unicode_width::UnicodeWidthStr;

mod ansi;
mod blocks;
mod diff;
mod html;
mod markdown;
mod syntax;
mod thumbnail;
pub use ansi::ansi_rows;
pub use blocks::{BlockDelta, BlockKind, MarkdownBlock, MarkdownBlocks, ResolvedBlock};
pub use diff::{DiffLine, parse_diff};
pub use html::{HtmlRows, html_lines, html_rows};
pub use markdown::{MarkdownMedia, MatchedMedia, MediaId, MediaSlot};
pub use syntax::highlight_rows;
pub use thumbnail::{Graphic, PixelRow, Pixels, Section, Thumbnail, Viewport};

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

/// Metadata shared across the rendered rows of a language-tagged code block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlock {
    pub language: Arc<str>,
    pub text: Arc<str>,
}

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
    pub media: Option<Box<MarkdownMedia>>,
    pub background: Option<&'static str>,
    /// The level of the heading this row belongs to.
    pub heading: Option<u8>,
    /// Leading columns added by the layout, such as line numbers.
    pub inset: usize,
    ordered_task: Option<Box<str>>,
    /// A horizontal separator sized by the reader.
    pub rule: bool,
    /// Columns where a tab of the source became `TAB`.
    pub tabs: Vec<usize>,
    /// Blanks where wrapping broke the line before this row. None starts a line
    /// of the source.
    pub join: Option<String>,
    /// Where this row draws the cells of a table.
    pub cells: Option<Box<Cells>>,
    /// The fenced code block this row belongs to, when tagged with a language.
    pub code_block: Option<Arc<CodeBlock>>,
}

/// The cells that a row of a table shows on one row of the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cells {
    pub media: Vec<MediaSlot>,
    /// The row of the table. A row that wraps keeps its number on every line,
    /// and a border has the number of the row before it.
    pub row: usize,
    /// The columns of each cell in a box, without its border and margins. A
    /// border has none, and neither has a table drawn as a list.
    pub columns: Arc<[Range<usize>]>,
    /// Where this row shows text of the cells, in either layout.
    pub text: Vec<CellText>,
    /// Where that text comes from, in the order of the source. Only Markdown
    /// has one.
    sources: Box<[CellSource]>,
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

/// A character of a table cell, both in the source and on a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellPosition {
    /// The number of the cell in its row.
    pub column: usize,
    /// Empty if the character takes no columns, such as a blank or a line break
    /// where the cell wraps. It stays at the end of the row above the break.
    pub columns: Range<usize>,
    /// Zero-based bytes. An entity is one character. The backslash of an escape
    /// and the marks of a style or a link are only part of a character that they
    /// split.
    pub source: Range<usize>,
}

/// Consecutive columns of a cell that show consecutive bytes of the source.
/// Tables can have many, so the positions are narrow.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CellSource {
    column: u32,
    columns: Range<u32>,
    source: Range<u32>,
    /// The first byte in the text of the row.
    text: u32,
    /// The row has the same bytes as the source. Otherwise all the columns show
    /// one character, such as a tab or an entity.
    verbatim: bool,
}

impl CellSource {
    fn new(column: usize, glyph: &Glyph, start: usize, text: usize) -> Option<Self> {
        let narrow = |value: usize| u32::try_from(value).ok();
        let source = narrow(glyph.source)?;
        Some(Self {
            column: narrow(column)?,
            columns: narrow(start)?..narrow(start + glyph.cells)?,
            source: source..source.checked_add(glyph.bytes)?,
            text: narrow(text)?,
            verbatim: glyph.verbatim,
        })
    }

    /// Add what follows on the same row, if one range can describe both.
    fn extend(&mut self, next: &Self) -> bool {
        let adjacent = (self.column, self.columns.end, self.source.end)
            == (next.column, next.columns.start, next.source.start);
        let same = self.verbatim && next.verbatim && adjacent;
        if same {
            self.columns.end = next.columns.end;
            self.source.end = next.source.end;
        }
        same
    }

    /// The characters of this range, given the text of its row.
    fn characters<'a>(&self, row: &'a str) -> impl Iterator<Item = CellPosition> + use<'a> {
        let wide = |range: &Range<u32>| range.start as usize..range.end as usize;
        let (column, columns, source) = (
            self.column as usize,
            wide(&self.columns),
            wide(&self.source),
        );
        let text = self.text as usize;
        let text = row.get(text..text + source.len());
        let text = text.filter(|_| self.verbatim).unwrap_or_default();
        let whole = (!self.verbatim).then(|| CellPosition {
            column,
            columns: columns.clone(),
            source: source.clone(),
        });
        let mut at = columns.start;
        let glyphs = text.grapheme_indices(true);
        whole.into_iter().chain(glyphs.map(move |(byte, glyph)| {
            let start = at;
            at += glyph.width();
            let byte = source.start + byte;
            CellPosition {
                column,
                columns: start..at,
                source: byte..byte + glyph.len(),
            }
        }))
    }
}

pub struct LogicalLine<'a> {
    pub inset: &'a str,
    pub prefix: Vec<(&'a str, TextStyle)>,
    pub continuation: Option<(String, &'static str)>,
    pub spans: Vec<LogicalSpan<'a>>,
    pub actions: Vec<TextAction>,
}

pub struct LogicalSpan<'a> {
    pub text: &'a str,
    pub display: Option<&'a str>,
    pub style: TextStyle,
    pub action: Option<usize>,
}

impl TextRow {
    pub fn logical_line(&self) -> LogicalLine<'_> {
        let (inset, continuation) = self
            .logical_prefix()
            .map(|(s, rest)| (s, Some(rest)))
            .unwrap_or_default();
        let mut skip = inset.len();
        let mut prefix = Vec::new();
        let mut spans = Vec::new();
        let mut tone = "muted";
        let mut marker = 0;
        let mut actions = Vec::new();
        let mut column = self.inset;
        let mut glyphs = self.text[inset.len()..].graphemes(true);
        let mut byte = 0;
        let mut offset = |target| {
            while column < target {
                let Some(g) = glyphs.next() else { break };
                column += if g == "\t" { 4 } else { g.width() };
                byte += g.len();
            }
            byte
        };
        for a in &self.actions {
            actions.push(TextAction {
                range: offset(a.range.start)..offset(a.range.end),
                ..a.clone()
            });
        }
        let mut pos = 0;
        let mut index = 0;
        for (text, style) in self.spans() {
            let cut = skip.min(text.len());
            skip -= cut;
            let (part, mut body) = text.split_at(cut);
            if !part.is_empty() {
                if part.contains('▎') {
                    tone = style.tone;
                }
                if self.decorative_prefix() || self.media.is_some() {
                    prefix.push((part, style));
                } else {
                    for (text, display) in self.markers(part) {
                        marker += text.len();
                        spans.push(LogicalSpan {
                            text,
                            display,
                            style,
                            action: None,
                        });
                    }
                }
            }
            while !body.is_empty() {
                while actions.get(index).is_some_and(|a| a.range.end <= pos) {
                    index += 1;
                }
                let (end, action) = match actions.get(index) {
                    Some(a) if a.range.contains(&pos) => (a.range.end, Some(index)),
                    Some(a) => (a.range.start, None),
                    None => (pos + body.len(), None),
                };
                let (text, rest) = body.split_at((end - pos).min(body.len()));
                spans.push(LogicalSpan {
                    text,
                    display: None,
                    style,
                    action,
                });
                pos += text.len();
                body = rest;
            }
        }
        for a in &mut actions {
            a.range.start += marker;
            a.range.end += marker;
        }
        LogicalLine {
            inset,
            prefix,
            continuation: continuation.map(|s| (s, tone)),
            spans,
            actions,
        }
    }

    /// The characters of table cells on this row, from left to right. Read them
    /// all with this instead of asking for every column or byte.
    pub fn cell_positions(&self) -> impl Iterator<Item = CellPosition> + '_ {
        self.cell_positions_with_offsets().map(|(pos, _)| pos)
    }

    /// Byte starts in the rendered row disambiguate zero-width marks after
    /// added text, such as the destination of a link.
    pub fn cell_positions_with_offsets(&self) -> impl Iterator<Item = (CellPosition, usize)> + '_ {
        let sources = self.cells.iter().flat_map(|cells| &cells.sources);
        sources.flat_map(|source| {
            source.characters(&self.text).map(move |pos| {
                let offset =
                    source.text as usize + (pos.source.start - source.source.start as usize);
                (pos, offset)
            })
        })
    }

    /// The character of a table cell at a column of this row. None where the
    /// layout adds something, such as a border, a margin, the name of a column
    /// or the address of a link, and outside a Markdown table.
    pub fn cell_at_column(&self, column: usize) -> Option<CellPosition> {
        let sources = &self.cells.as_ref()?.sources;
        let inside = |source: &&CellSource| {
            (source.columns.start as usize..source.columns.end as usize).contains(&column)
        };
        let mut characters = sources.iter().find(inside)?.characters(&self.text);
        characters.find(|character| character.columns.contains(&column))
    }

    /// The character of a table cell that has a zero-based byte of the source.
    /// None if this row doesn't have it.
    pub fn cell_at_source(&self, byte: usize) -> Option<CellPosition> {
        let sources = &self.cells.as_ref()?.sources;
        let inside = |source: &&CellSource| {
            (source.source.start as usize..source.source.end as usize).contains(&byte)
        };
        let mut characters = sources.iter().find(inside)?.characters(&self.text);
        characters.find(|character| character.source.contains(&byte))
    }

    /// The first of these rows that has a zero-based byte of the source in a
    /// table cell, by its index. The rows are consecutive and share a layout.
    /// A list repeats the header as names of the columns, which have no source,
    /// so only a box finds those bytes.
    pub fn find_cell_source<R: Borrow<Self>>(
        rows: &[R],
        byte: usize,
    ) -> Option<(usize, CellPosition)> {
        let mut past = None;
        for (index, row) in rows.iter().enumerate() {
            let row = row.borrow();
            let Some(cells) = &row.cells else { continue };
            let Some(first) = cells.sources.first() else {
                continue;
            };
            if first.source.start as usize > byte && *past.get_or_insert(cells.row) != cells.row {
                return None;
            }
            if let Some(found) = row.cell_at_source(byte) {
                return Some((index, found));
            }
        }
        None
    }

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

    /// The initial decoration of a logical line and its equal-width continuation.
    fn logical_prefix(&self) -> Option<(&str, String)> {
        if self.inset == 0 {
            return None;
        }
        let mut rest = String::new();
        let (mut cells, mut skip) = (0, 0);
        for glyph in self.text.graphemes(true) {
            if cells >= self.inset {
                break;
            }
            skip += glyph.len();
            cells += glyph.width();
            if glyph == "▎" {
                rest.push_str(glyph)
            } else {
                rest.extend(std::iter::repeat_n(' ', glyph.width()))
            }
        }
        Some((&self.text[..skip], rest))
    }

    fn decorative_prefix(&self) -> bool {
        self.background.is_some() || self.rule
    }

    /// Split a styled piece of a Markdown inset into source and optional display.
    fn markers<'a>(
        &'a self,
        mut part: &'a str,
    ) -> impl Iterator<Item = (&'a str, Option<&'a str>)> {
        std::iter::from_fn(move || {
            if part.is_empty() {
                return None;
            }
            let marker = |c| match c {
                '•' | '◦' | '▪' => Some("-"),
                '☑' => Some(self.ordered_task.as_deref().unwrap_or("- [x]")),
                '☐' => Some(self.ordered_task.as_deref().unwrap_or("- [ ]")),
                '▎' => Some(">"),
                _ => None,
            };
            let first = part.chars().next()?;
            let source = marker(first);
            let len = if source.is_some() {
                first.len_utf8()
            } else {
                part.find(|c| marker(c).is_some()).unwrap_or(part.len())
            };
            let (shown, rest) = part.split_at(len);
            part = rest;
            Some((source.unwrap_or(shown), source.map(|_| shown)))
        })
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

/// A reader supplies its own width, so keep logical lines and their
/// structural decorations separate until it mounts the document.
pub fn markdown_lines(text: &str) -> Vec<TextRow> {
    markdown::logical_lines(text)
}

pub fn markdown_lines_with_actions(text: &str, actions: &[TextAction]) -> Vec<TextRow> {
    markdown::logical_layout(markdown::parse_events(text), actions, Some(text))
}

/// Recover a header hidden by the record layout. Remove only the body
/// so reference definitions and the original header offsets survive.
pub fn markdown_table_header(text: &str) -> Option<(usize, bool, Vec<TextRow>)> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let mut events = Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter();
    let (columns, table) = events.find_map(|(event, range)| match event {
        Event::Start(Tag::Table(columns)) => Some((columns.len(), range)),
        _ => None,
    })?;
    let body = events
        .find_map(|(event, range)| {
            matches!(event, Event::Start(Tag::TableRow)).then_some(range.start)
        })
        .unwrap_or(table.end);
    let header = [&text[..body], &text[table.end..]].concat();
    Some((columns, body < table.end, markdown_lines(&header)))
}

pub fn markdown_tail(text: &str, width: usize, tail: Option<usize>) -> Vec<TextRow> {
    let rows = markdown_rows(text, width);
    let start = rows.len().saturating_sub(tail.unwrap_or(usize::MAX));
    rows.into_iter().skip(start).collect()
}

/// There is always at least one row.
pub fn markdown_rows(text: &str, width: usize) -> Vec<TextRow> {
    let rows = markdown::rows(text, width.max(1), &[]);
    if rows.is_empty() {
        return vec![TextRow::plain(1, String::new())];
    }
    rows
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

pub(crate) fn tab_width(column: usize, width: usize) -> usize {
    (TAB.len() - column % TAB.len()).min(width.max(1))
}

fn expand_tabs(glyphs: &mut [Glyph], width: usize) {
    let mut col = 0;
    for glyph in glyphs {
        if glyph.tab {
            glyph.cells = tab_width(col, width);
            glyph.text = &TAB[..glyph.cells];
        }
        if glyph.text == "\n" {
            col = 0
        } else {
            col += glyph.cells
        }
    }
}

/// Wrapped rows with each fragment linked to its original style.
pub fn wrap_spans(spans: &[crate::Span], width: usize) -> Vec<Vec<(usize, String)>> {
    let runs: Vec<_> = spans
        .iter()
        .enumerate()
        .map(|(index, span)| Run {
            text: Cow::Borrowed(&span.text),
            source: index..index,
            style: TextStyle::default(),
            added: false,
            single: false,
        })
        .collect();
    let mut glyphs = glyphs(&runs);
    expand_tabs(&mut glyphs, width);
    wrap(&glyphs, width.max(1), true)
        .into_iter()
        .map(|range| {
            glyphs[range]
                .chunk_by(|a, b| a.source == b.source)
                .map(|group| (group[0].source, group.iter().map(|g| g.text).collect()))
                .collect()
        })
        .collect()
}

/// Styled text, usually copied from the source without changes.
#[derive(Clone)]
struct Run<'a> {
    text: Cow<'a, str>,
    source: Range<usize>,
    style: TextStyle,
    /// The layout adds this text, even if a click on it leads to the source.
    added: bool,
    /// Lay it out as one character, whatever its source has.
    single: bool,
}

struct Glyph<'a> {
    tab: bool,
    text: &'a str,
    cells: usize,
    source: usize,
    /// How many bytes of the source it shows.
    bytes: u32,
    /// The source has the same text.
    verbatim: bool,
    synthetic: bool,
    added: bool,
    style: TextStyle,
}

impl<'a> Glyph<'a> {
    /// A reader without a width expands the tabs itself.
    fn shown(&self, logical: bool) -> &'a str {
        if logical && self.tab { "\t" } else { self.text }
    }
}

fn glyphs<'a>(runs: &'a [Run]) -> Vec<Glyph<'a>> {
    let mut glyphs = Vec::new();
    for run in runs {
        let exact = run.text.len() == run.source.len();
        let whole = u32::try_from(run.source.len()).unwrap_or(u32::MAX);
        let glyph = |(at, source): (usize, &'a str)| {
            let text = match source {
                "\n" | "\r\n" => "\n",
                text => visible(text),
            };
            Glyph {
                tab: source == "\t",
                text,
                cells: if text == "\n" { 0 } else { text.width() },
                source: run.source.start + if exact { at } else { 0 },
                bytes: if exact { source.len() as u32 } else { whole },
                verbatim: exact && !run.single && std::ptr::eq(text, source),
                synthetic: run.source.is_empty(),
                added: run.added,
                style: run.style,
            }
        };
        if run.single {
            glyphs.push(glyph((0, &run.text)));
        } else {
            glyphs.extend(run.text.grapheme_indices(true).map(glyph));
        }
    }
    glyphs
}

/// Prepare the text of a cell, so that no character is split and each one has a
/// source of its own. An entity can show several characters, which stay together.
/// Several events can also make one character, such as an emoji with an entity.
fn cell_runs<'a>(source: &str, mut runs: Vec<Run<'a>>) -> Vec<Run<'a>> {
    for run in &mut runs {
        run.single = !run.added && source.get(run.source.clone()) != Some(&*run.text);
    }
    let ascii = |[a, b]: &[Run; 2]| {
        let (before, after) = (a.text.as_bytes().last(), b.text.as_bytes().first());
        before.is_none_or(u8::is_ascii) && after.is_none_or(u8::is_ascii)
    };
    if runs.array_windows().all(ascii) {
        return runs;
    }
    let mut joined = Vec::with_capacity(runs.len());
    for group in runs.chunk_by(|a, b| !a.added && !b.added) {
        join(group, &mut joined);
    }
    joined
}

fn join<'a>(runs: &[Run<'a>], joined: &mut Vec<Run<'a>>) {
    let text: String = runs.iter().map(|run| &*run.text).collect();
    let mut end = 0;
    let ends: Vec<_> = (runs.iter())
        .map(|run| {
            end += run.text.len();
            end
        })
        .collect();
    let whole =
        |end: &usize| GraphemeCursor::new(*end, text.len(), true).is_boundary(&text, 0) == Ok(true);
    if ends.iter().all(whole) {
        return joined.extend_from_slice(runs);
    }
    let mut start = 0;
    for (at, glyph) in text.grapheme_indices(true) {
        let end = at + glyph.len();
        let last = ends.partition_point(|other| *other < end);
        if runs[last].single && end < ends[last] {
            continue;
        }
        let first = ends.partition_point(|other| *other <= start);
        let skipped = start + runs[first].text.len() - ends[first];
        joined.push(Run {
            text: text[start..end].to_owned().into(),
            source: runs[first].source.start + skipped..runs[last].source.end - (ends[last] - end),
            style: runs[first].style,
            added: false,
            single: true,
        });
        start = end;
    }
}

/// Break at spaces when possible, or anywhere for code.
fn wrap(glyphs: &[Glyph], width: usize, words: bool) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut start, mut cells, mut space, mut cells_at_space) = (0, 0, None, 0);
    let mut i = 0;
    while let Some(glyph) = glyphs.get(i) {
        let full = i > start && cells + glyph.cells > width;
        if glyph.text == "\n" || (full && words && !glyph.tab && glyph.text == " ") {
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
            if !glyph.tab && glyph.text == " " && i > start {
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
    glyph.tab || glyph.text == " "
}

fn blank(glyph: &Glyph) -> char {
    if glyph.tab { '\t' } else { ' ' }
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

/// Find the source of a cell on a row, like `cell_text`. The row has this part of
/// the cell from a byte of its text. Return the byte after it.
fn cell_source(
    sources: &mut Vec<CellSource>,
    column: usize,
    glyphs: &[Glyph],
    part: Range<usize>,
    mut at: usize,
    mut text: usize,
    logical: bool,
) -> usize {
    let mut add = |glyph: &Glyph, start, text| {
        if !glyph.added
            && let Some(next) = CellSource::new(column, glyph, start, text)
            && !sources.last_mut().is_some_and(|last| last.extend(&next))
        {
            sources.push(next);
        }
    };
    for glyph in &glyphs[part.clone()] {
        add(glyph, at, text);
        at += glyph.cells;
        text += glyph.shown(logical).len();
    }
    if let Some(broken) = glyphs.get(part.end)
        && matches!(broken.text, "\n" | " ")
    {
        let hidden = Glyph {
            text: "",
            cells: 0,
            verbatim: false,
            ..*broken
        };
        add(&hidden, at, text);
    }
    text
}

/// Find the tabs of a row whose text starts at this column.
fn tabs(line: &[Glyph], mut column: usize) -> Vec<usize> {
    let mut tabs = Vec::new();
    for glyph in line {
        if glyph.tab {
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
    ) -> &mut TextRow {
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
        self.rows.push_mut(row)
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
        let place = |row: &TextRow| (row.offset, row.filler.is_none(), row.filler);
        assert!(rows.windows(2).all(|w| place(&w[0]) < place(&w[1])));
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
        assert_eq!(joins(markdown_rows(text, 5)), expected);
        let list = joins(markdown_rows("- one two", 12));
        assert_eq!(list, [(0, None)]);
        let list = joins(markdown_rows("- one two three", 12));
        assert_eq!(list, [(0, None), (2, join(" "))]);
        let code = joins(markdown_rows("```\na\nb\n```", 12));
        assert_eq!(code, [(1, None), (1, None)]);
        let code = joins(markdown_rows("```\nabc  def\n```", 7));
        assert_eq!(code, [(1, None), (1, join("  "))]);
        let quote = joins(markdown_rows("> a\n>\n> - b", 12));
        assert_eq!(quote, [(2, None), (2, None), (2, None)]);
        let code = markdown_rows("```\n\ta\n```", 12);
        assert_eq!(code[0].tabs, [1]);
    }

    #[test]
    fn wrapped_styles_and_plain_text_share_document_tab_stops() {
        let spans = ["a", "\t界", "b"].map(|s| crate::Span {
            text: s.into(),
            ..Default::default()
        });
        let rows = wrap_spans(&spans, 5);
        assert_eq!(rows[0][1].1, "   ");
        assert_eq!(rows[1][0].0, 1);
        let mut doc = crate::vim::document::Document::default();
        let text = "a\t界b";
        let expected = doc.append(text.into(), 5);
        let plain = ansi_rows(text, 5);
        assert_eq!(rows.len(), expected.len());
        assert_eq!(plain.len(), expected.len());
        for ((row, (_, plain)), (byte, shown)) in rows.iter().zip(plain).zip(expected) {
            assert_eq!(
                row.iter()
                    .map(|(_, text)| text.as_str())
                    .collect::<String>(),
                shown
            );
            assert_eq!((plain.offset, plain.text), (byte + 1, shown));
        }
    }

    #[test]
    fn plain_text_keeps_graphemes_and_original_offsets() {
        let rows: Vec<_> = highlight_rows("e\u{301}🍊a\r\nb\x1b", "", 3)
            .into_iter()
            .map(|(_, r)| r)
            .collect();
        assert_eq!(texts(&rows), ["e\u{301}🍊", "a", "b\u{FFFD}"]);
        assert_eq!((rows[1].offset, rows[2].offset), (8, 11));
        assert_eq!(texts(&markdown_rows("", 10)), [""]);
    }
}
