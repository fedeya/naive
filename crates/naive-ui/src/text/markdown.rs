//! Markdown for a terminal. Incomplete text renders too, because replies are
//! painted while they arrive. The HTML formatter lays out its blocks here too.
use std::{borrow::Cow, cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use pulldown_cmark::{
    Alignment, BlockQuoteKind, BrokenLinkCallback, CodeBlockKind, DefaultBrokenLinkCallback, Event,
    HeadingLevel, Options, Parser, Tag, TagEnd,
};

use super::{
    Cells, Glyph, MUTED, Run, TextAction, TextRow, TextStyle, Writer, blocks::Above, cell_runs,
    cell_source, cell_text, glyphs, joined, tabs, wrap,
};

const MARKER: TextStyle = TextStyle::tone("accent");
const CODE: TextStyle = TextStyle::tone("markdown.code");
const LINK: TextStyle = TextStyle::tone("markdown.link");

const BAR: &str = "▎ ";
/// A table column can break words longer than this.
const WORD: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaId {
    Integer(i64),
    Text(Arc<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownMedia {
    pub id: Option<MediaId>,
    pub url: Option<Arc<str>>,
    pub offset: Option<usize>,
    pub size: (u32, u32),
    pub bounds: (u16, u16),
    pub action: Option<Arc<str>>,
}

#[derive(PartialEq)]
pub struct MatchedMedia {
    pub spec: MarkdownMedia,
    pub row: usize,
    pub col: usize,
    pub(super) pure: bool,
    pub source: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSlot {
    pub index: usize,
    pub column: usize,
    pub width: usize,
    pub height: usize,
    pub row: usize,
}

type MediaLayout<'a> = (&'a [MatchedMedia], Option<(u16, u16)>);

impl MatchedMedia {
    fn fit(&self, width: usize, cell: Option<(u16, u16)>) -> (usize, usize) {
        let (cols, rows) = self.spec.bounds;
        let (w, h) = super::Thumbnail::fit_cells(
            self.spec.size,
            (width.clamp(1, cols.into()) as u16, rows),
            cell.unwrap_or((1, 2)),
        );
        (w.into(), h.into())
    }
}

impl MediaSlot {
    fn place(self, media: &[MatchedMedia], drawn: &mut TextRow) {
        if let Some(action) = &media[self.index].spec.action {
            drawn.actions.push(TextAction {
                range: self.column..self.column + self.width,
                value: Arc::clone(action),
                underline: false,
            });
        }
        if let Some(cells) = &mut drawn.cells {
            cells.media.push(self);
        }
    }
}

enum CellLine {
    Text(Range<usize>),
    Image(MediaSlot),
}

enum Container {
    /// The style of its bar.
    Quote(TextStyle),
    /// The marker goes on the first row, and the others align with its text.
    Item {
        marker: Option<String>,
        width: usize,
    },
}

#[derive(Default)]
struct Table<'a> {
    alignments: Vec<Alignment>,
    /// The first row names the columns.
    header: bool,
    header_image: bool,
    rows: Vec<Vec<Vec<Run<'a>>>>,
}

#[derive(Default)]
struct Renderer<'a> {
    media: MediaLayout<'a>,
    pending: Vec<&'a MatchedMedia>,
    blank_lines: Vec<(usize, Vec<&'a MatchedMedia>)>,
    actions: &'a [TextAction],
    /// The whole message, if the events come from Markdown. Their ranges are bytes
    /// of it, a link shows where it leads when its label does not, and a fence at
    /// its end can still grow.
    source: Option<&'a str>,
    logical: bool,
    writer: Writer,
    /// Where the current event starts in the source.
    at: usize,
    /// The row and the column of the cell to draw, in a table without a box.
    cell: Option<(usize, usize)>,
    width: usize,
    containers: Vec<Container>,
    /// The next number of each open list.
    lists: Vec<Option<u64>>,
    runs: Vec<Run<'a>>,
    bold: usize,
    italic: usize,
    muted: usize,
    links: Vec<(String, usize)>,
    heading: Option<HeadingLevel>,
    code: Option<Code<'a>>,
    table: Option<Table<'a>>,
    /// Leave an empty row before the next block.
    gap: bool,
    /// True when rows were already emitted before this renderer's slice.
    has_prior_rows: bool,
    /// Depth of open block-level tags, used to record safe streaming checkpoints.
    depth: usize,
    checkpoints: Vec<Checkpoint>,
    /// Whether the last block that opened is HTML or code. They keep their line
    /// breaks, so one that arrives later can add a row to the end of a quote.
    literal: bool,
}

struct Code<'a> {
    language: String,
    runs: Vec<Run<'a>>,
}

impl<'a> Table<'a> {
    /// The names of the columns and the rows of a table drawn as a list.
    fn records(&self) -> (&[Vec<Run<'a>>], &[Vec<Vec<Run<'a>>>]) {
        match self.rows.split_first() {
            Some((labels, body)) if self.header && !self.header_image && !body.is_empty() => {
                (labels, body)
            }
            _ => (&[], &self.rows),
        }
    }
}

/// Without enough room for some text, containers leave no indentation.
fn indent(width: usize, indent: usize) -> usize {
    if indent + 8 > width { 0 } else { indent }
}

/// What the borders and margins of a box leave for the text of its columns.
fn box_room(width: usize, indent: usize, columns: usize) -> usize {
    width.saturating_sub(indent + 3 * columns + 1)
}

type Part = (String, TextStyle);

#[derive(Clone, Copy)]
struct Checkpoint {
    /// Reused before a blank line in the new text, which is also always between
    /// two characters. Most candidates fail that check, before a long comparison.
    byte_end: usize,
    row_end: usize,
    gap: bool,
}

struct PrefixCache {
    width: usize,
    text: String,
    actions: Vec<TextAction>,
    rows: Vec<Rc<TextRow>>,
    checkpoints: Vec<Checkpoint>,
}

const PREFIX_CACHE_LIMIT: usize = 8;

#[cfg(test)]
thread_local! {
    /// How many texts this thread wrapped.
    pub(super) static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    static PREFIXES: RefCell<Vec<PrefixCache>> = const { RefCell::new(Vec::new()) };
}

fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
}

pub(super) fn parse_events<'a>(
    text: &'a str,
) -> impl Iterator<Item = (Event<'a>, Range<usize>)> + 'a {
    events(text, parser(text, None::<DefaultBrokenLinkCallback>))
}

/// The callback finds the links that the text itself does not define.
pub(super) fn parser<'a, F: BrokenLinkCallback<'a>>(
    text: &'a str,
    links: Option<F>,
) -> Parser<'a, F> {
    Parser::new_with_broken_link_callback(text, markdown_options(), links)
}

pub(super) fn events<'a, F: BrokenLinkCallback<'a>>(
    text: &'a str,
    parser: Parser<'a, F>,
) -> impl Iterator<Item = (Event<'a>, Range<usize>)> {
    parser.into_offset_iter().map(move |(event, range)| {
        let range = match &event {
            Event::Code(code) => code_source(text, code, range),
            _ => range,
        };
        (event, range)
    })
}

/// The source of inline code without its delimiters. It has a backslash before
/// every pipe that a table escapes. Code on several lines keeps its delimiters.
fn code_source(text: &str, code: &str, range: Range<usize>) -> Range<usize> {
    let span = &text[range.clone()];
    let fence = span.len() - span.trim_start_matches('`').len();
    let inside = |margin: usize| {
        let part = margin..span.len().saturating_sub(margin);
        let shown = span.get(part.clone())?;
        let escaped = || shown.split("\\|").eq(code.split('|'));
        let same = shown == code || (shown.len() > code.len() && escaped());
        same.then(|| range.start + part.start..range.start + part.end)
    };
    inside(fence)
        .or_else(|| inside(fence + 1))
        .unwrap_or(range.clone())
}

/// Whether the last line of a top-level code block closes its fence, by the
/// rule of the parser, which also ends an open fence at the end of the text.
/// When in doubt it doesn't, which only costs a layout.
fn closed_fence(block: &str) -> bool {
    let block = block.trim_start_matches(' ');
    let Some(marker @ ('`' | '~')) = block.chars().next() else {
        return false;
    };
    let opening = block.len() - block.trim_start_matches(marker).len();
    let Some((_, line)) = block.rsplit_once('\n') else {
        return false;
    };
    let fence = line.trim_start_matches(' ');
    let indent = line.len() - fence.len();
    let fence = fence.trim_end_matches(' ');
    indent <= 3 && fence.len() >= opening && fence.chars().all(|c| c == marker)
}

fn actions_before(actions: &[TextAction], cut: usize) -> Option<&[TextAction]> {
    let idx = actions.partition_point(|a| a.range.end <= cut);
    if actions.get(idx).is_some_and(|a| a.range.start < cut) {
        return None;
    }
    Some(&actions[..idx])
}

pub(super) fn rows(text: &str, width: usize, actions: &[TextAction]) -> Vec<TextRow> {
    rows_shared(text, width, actions, None)
        .into_iter()
        .map(|row| Rc::try_unwrap(row).unwrap_or_else(|row| (*row).clone()))
        .collect()
}

pub(super) fn logical_lines(text: &str) -> Vec<TextRow> {
    logical_layout(parse_events(text), &[], Some(text))
}

pub(super) fn logical_layout<'a>(
    events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>,
    actions: &'a [TextAction],
    source: Option<&'a str>,
) -> Vec<TextRow> {
    let renderer = Renderer {
        actions,
        source,
        logical: true,
        width: usize::MAX,
        ..Default::default()
    };
    renderer.draw(events)
}

/// The rows of one top-level block of a message. Without a width they are logical
/// lines. The last row above matters if its position reaches into this block.
pub(super) fn block_layout<'a>(
    events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>,
    width: Option<usize>,
    place: Above,
    above: Option<&TextRow>,
    actions: &'a [TextAction],
    source: &'a str,
    media: MediaLayout<'a>,
) -> Vec<TextRow> {
    let above = above.map(|row| {
        Rc::new(TextRow {
            offset: row.offset,
            filler: row.filler,
            ..Default::default()
        })
    });
    let renderer = Renderer {
        writer: Writer {
            rows: Vec::new(),
            above,
        },
        actions,
        source: Some(source),
        logical: width.is_none(),
        width: width.unwrap_or(usize::MAX),
        media,
        gap: place == Above::Gap,
        has_prior_rows: place != Above::Nothing,
        ..Default::default()
    };
    renderer.draw(events)
}

/// A table without text only has rows when its box fits, so it needs a width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct EmptyTable {
    /// The columns that the quotes around it take.
    indent: usize,
    columns: usize,
}

impl EmptyTable {
    fn fits(self, width: usize) -> bool {
        let indent = indent(width, self.indent);
        box_room(width, indent, self.columns) >= self.columns
    }
}

/// At which widths a block has any rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Drawn {
    Always,
    /// Where one of these fits, or never without them. Sorted.
    Tables(Arc<[EmptyTable]>),
}

impl Default for Drawn {
    fn default() -> Self {
        Self::Tables(Arc::default())
    }
}

impl Drawn {
    pub(super) fn at(&self, width: Option<usize>) -> bool {
        match self {
            Self::Always => true,
            Self::Tables(tables) => {
                width.is_some_and(|width| tables.iter().any(|table| table.fits(width)))
            }
        }
    }

    /// Whether either has rows.
    pub(super) fn or(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Tables(a), Self::Tables(b)) => {
                if b.iter().all(|table| a.binary_search(table).is_ok()) {
                    return self.clone();
                }
                let mut tables = [&a[..], &b[..]].concat();
                tables.sort_unstable();
                tables.dedup();
                Self::Tables(tables.into())
            }
            _ => Self::Always,
        }
    }
}

/// Find whether a top-level block has rows, without wrapping its text. This stops
/// at the first text, whatever its size.
pub(super) fn drawn<'a>(
    events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>,
    source: &'a str,
) -> Drawn {
    let mut renderer = Renderer {
        source: Some(source),
        logical: true,
        width: usize::MAX,
        ..Default::default()
    };
    let mut tables = Vec::new();
    for (event, range) in events {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Item) | Event::Rule => return Drawn::Always,
            Event::End(TagEnd::Table) => {
                if let Some(table) = renderer.table.take() {
                    if table.records().1.len() > 1 {
                        return Drawn::Always;
                    }
                    tables.push(EmptyTable {
                        indent: 2 * renderer.containers.len(),
                        columns: table.alignments.len(),
                    });
                }
            }
            _ => {}
        }
        renderer.event(event, range);
        let text = |run: &Run| renderer.table.is_some() || !run.text.trim().is_empty();
        if !renderer.writer.rows.is_empty() || renderer.runs.last().is_some_and(text) {
            return Drawn::Always;
        }
    }
    tables.sort_unstable();
    tables.dedup();
    Drawn::Tables(tables.into())
}

pub(super) fn rows_tail(text: &str, width: usize, tail: Option<usize>) -> Vec<Rc<TextRow>> {
    rows_shared(text, width, &[], tail)
}

fn rows_shared(
    text: &str,
    width: usize,
    actions: &[TextAction],
    tail: Option<usize>,
) -> Vec<Rc<TextRow>> {
    let slice_tail = |mut rows: Vec<Rc<TextRow>>| {
        if let Some(limit) = tail
            && rows.len() > limit
        {
            return rows.split_off(rows.len() - limit);
        }
        rows
    };
    if text.len() > 256 && !text.contains("]:") {
        let cached = PREFIXES.with(|cache| {
            let cache = cache.borrow();
            for entry in cache.iter().rev() {
                if entry.width != width {
                    continue;
                }
                for cp in entry.checkpoints.iter().rev() {
                    if text
                        .as_bytes()
                        .get(cp.byte_end..)
                        .is_some_and(|rest| rest.starts_with(b"\n\n"))
                        && text.as_bytes()[..cp.byte_end] == entry.text.as_bytes()[..cp.byte_end]
                        && let Some(cur_actions) = actions_before(actions, cp.byte_end)
                        && let Some(old_actions) = actions_before(&entry.actions, cp.byte_end)
                        && cur_actions == old_actions
                    {
                        return Some((
                            *cp,
                            entry.rows[..cp.row_end].to_vec(),
                            entry
                                .checkpoints
                                .iter()
                                .copied()
                                .take_while(|c| c.byte_end <= cp.byte_end)
                                .collect::<Vec<_>>(),
                        ));
                    }
                }
            }
            None
        });

        if let Some((cp, mut prefix_rows, mut checkpoints)) = cached {
            let cut = cp.byte_end;
            let suffix = &text[cut..];
            let mut renderer = Renderer {
                actions,
                width,
                gap: cp.gap,
                has_prior_rows: !prefix_rows.is_empty(),
                writer: Writer {
                    rows: Vec::new(),
                    above: prefix_rows.last().cloned(),
                },
                source: Some(text),
                ..Default::default()
            };
            for (event, range) in parse_events(suffix) {
                renderer.event(event, range.start + cut..range.end + cut);
            }
            let base_rows = prefix_rows.len();
            prefix_rows.extend(renderer.writer.rows.into_iter().map(Rc::new));
            for mut new_cp in renderer.checkpoints {
                new_cp.row_end += base_rows;
                checkpoints.push(new_cp);
            }
            if !checkpoints.is_empty() {
                let stored = PrefixCache {
                    width,
                    text: text.to_owned(),
                    actions: actions.to_vec(),
                    rows: prefix_rows.clone(),
                    checkpoints,
                };
                PREFIXES.with(|cache| {
                    let mut cache = cache.borrow_mut();
                    cache.retain(|e| {
                        !(e.width == width
                            && text.starts_with(
                                &e.text[..e.checkpoints.last().map_or(0, |c| c.byte_end)],
                            ))
                    });
                    if cache.len() >= PREFIX_CACHE_LIMIT {
                        cache.remove(0);
                    }
                    cache.push(stored);
                });
            }
            if prefix_rows.is_empty() {
                return vec![Rc::new(TextRow::plain(1, String::new()))];
            }
            return slice_tail(prefix_rows);
        }

        let mut renderer = Renderer {
            actions,
            width,
            source: Some(text),
            ..Default::default()
        };
        for (event, range) in parse_events(text) {
            renderer.event(event, range);
        }
        let rows: Vec<Rc<TextRow>> = renderer.writer.rows.into_iter().map(Rc::new).collect();
        if !renderer.checkpoints.is_empty() {
            let stored = PrefixCache {
                width,
                text: text.to_owned(),
                actions: actions.to_vec(),
                rows: rows.clone(),
                checkpoints: renderer.checkpoints,
            };
            PREFIXES.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= PREFIX_CACHE_LIMIT {
                    cache.remove(0);
                }
                cache.push(stored);
            });
        }
        if rows.is_empty() {
            return vec![Rc::new(TextRow::plain(1, String::new()))];
        }
        return slice_tail(rows);
    }

    let rows: Vec<Rc<TextRow>> = layout(parse_events(text), width, actions, Some(text))
        .into_iter()
        .map(Rc::new)
        .collect();
    if rows.is_empty() {
        return vec![Rc::new(TextRow::plain(1, String::new()))];
    }
    slice_tail(rows)
}

pub(super) fn layout<'a>(
    events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>,
    width: usize,
    actions: &'a [TextAction],
    source: Option<&'a str>,
) -> Vec<TextRow> {
    let renderer = Renderer {
        actions,
        source,
        width,
        ..Default::default()
    };
    renderer.draw(events)
}

/// The label and color of a GitHub alert.
fn alert(kind: BlockQuoteKind) -> (&'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("Note", "markdown.note"),
        BlockQuoteKind::Tip => ("Tip", "markdown.tip"),
        BlockQuoteKind::Important => ("Important", "markdown.important"),
        BlockQuoteKind::Warning => ("Warning", "markdown.warning"),
        BlockQuoteKind::Caution => ("Caution", "markdown.caution"),
    }
}

impl<'a> Renderer<'a> {
    fn draw(mut self, events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>) -> Vec<TextRow> {
        for (event, range) in events {
            self.event(event, range);
        }
        self.writer.rows
    }

    fn event(&mut self, event: Event<'a>, range: Range<usize>) {
        self.at = range.start;
        match event {
            Event::Start(tag) => {
                self.depth += 1;
                self.literal = matches!(tag, Tag::HtmlBlock | Tag::CodeBlock(_));
                self.start(tag, range);
            }
            Event::End(tag) => {
                let safe = self.depth == 1
                    && match tag {
                        TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Table => true,
                        TagEnd::BlockQuote(_) => !self.literal,
                        TagEnd::CodeBlock => (self.source.and_then(|text| text.get(range.clone())))
                            .is_some_and(closed_fence),
                        _ => false,
                    };
                self.end(tag, range.clone());
                self.depth = self.depth.saturating_sub(1);
                if safe && self.containers.is_empty() && self.lists.is_empty() {
                    self.checkpoints.push(Checkpoint {
                        byte_end: range.end,
                        row_end: self.writer.rows.len(),
                        gap: self.gap,
                    });
                }
            }
            Event::Text(text) => {
                let style = self.style();
                let run = Run {
                    text: text.into(),
                    source: range,
                    style,
                    added: false,
                    single: false,
                };
                match &mut self.code {
                    Some(code) => code.runs.push(run),
                    None => self.runs.push(run),
                }
            }
            Event::Code(text) => {
                let style = TextStyle {
                    tone: CODE.tone,
                    ..self.style()
                };
                self.code(text.into(), range, style);
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                let tag = text.trim_end_matches([' ', '/', '>']);
                let text = if tag.eq_ignore_ascii_case("<br") {
                    "\n".into()
                } else {
                    text.into()
                };
                let style = self.style();
                self.runs.push(Run {
                    text,
                    source: range,
                    style,
                    added: false,
                    single: false,
                });
            }
            Event::SoftBreak | Event::HardBreak
                if self.logical
                    && !self.media.0.is_empty()
                    && self.table.is_none()
                    && self.links.is_empty() =>
            {
                self.flush_line(range.start, true)
            }
            Event::SoftBreak | Event::HardBreak => self.runs.push(Run {
                text: "\n".into(),
                source: range,
                style: TextStyle::default(),
                added: false,
                single: false,
            }),
            Event::Rule => {
                self.separate();
                let (_, rest) = self.prefixes();
                self.rule(range.start, &rest);
                self.gap = true;
            }
            Event::TaskListMarker(done) => {
                if let Some(Container::Item { marker, width }) = self.containers.last_mut() {
                    *marker = Some(if done { "☑ " } else { "☐ " }.into());
                    *width = 2;
                }
            }
            _ => {}
        }
    }

    /// A table removes the backslash of every pipe in its code, so each pipe
    /// starts another run.
    fn code(&mut self, text: Cow<'a, str>, source: Range<usize>, style: TextStyle) {
        let run = |text, source| Run {
            text,
            source,
            style,
            added: false,
            single: false,
        };
        let pipes = text.matches('|').count();
        if self.table.is_none() || pipes == 0 || text.len() + pipes != source.len() {
            return self.runs.push(run(text, source));
        }
        let (mut from, mut at) = (0, source.start);
        let ends = text.match_indices('|').map(|(pipe, _)| pipe);
        for end in ends.chain([text.len()]) {
            let source = at..at + end - from;
            at = source.end + 1;
            if !source.is_empty() {
                self.runs
                    .push(run(text[from..end].to_owned().into(), source));
            }
            from = end;
        }
    }

    fn start(&mut self, tag: Tag<'a>, range: Range<usize>) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.separate(),
            Tag::Heading { level, .. } => {
                self.separate();
                self.heading = Some(level);
            }
            Tag::BlockQuote(kind) => {
                self.flush(range.start);
                self.separate();
                let label = kind.map(alert);
                let tone = label.map_or(MUTED.tone, |(_, tone)| tone);
                self.containers
                    .push(Container::Quote(TextStyle::tone(tone)));
                if let Some((label, tone)) = label {
                    let (first, _) = self.prefixes();
                    let style = TextStyle {
                        bold: true,
                        ..TextStyle::tone(tone)
                    };
                    self.push(range.start, &first, [(label, style)], None);
                    self.writer.rows.last_mut().unwrap().inset = quoted(&first);
                }
            }
            Tag::CodeBlock(kind) => {
                self.flush(range.start);
                self.separate();
                let language = match &kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([' ', ',', '\t']).next().unwrap_or("")
                    }
                    CodeBlockKind::Indented => "",
                };
                self.code = Some(Code {
                    language: language.to_ascii_lowercase(),
                    runs: vec![],
                });
            }
            Tag::List(first) => {
                self.flush(range.start);
                self.separate();
                self.lists.push(first);
            }
            Tag::Item => {
                self.separate();
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => match self.lists.len() {
                        0 | 1 => "• ",
                        2 => "◦ ",
                        _ => "▪ ",
                    }
                    .into(),
                };
                self.containers.push(Container::Item {
                    width: marker.chars().count(),
                    marker: Some(marker),
                });
            }
            Tag::Table(alignments) => {
                self.separate();
                self.table = Some(Table {
                    alignments,
                    ..Default::default()
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.header |= matches!(tag, Tag::TableHead);
                    table.rows.push(vec![]);
                }
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.muted += 1,
            Tag::Link { dest_url, .. } => {
                self.links.push((dest_url.into_string(), self.runs.len()));
            }
            Tag::Image { dest_url, .. } => {
                if let Some(table) = &mut self.table
                    && table.header
                    && table.rows.len() == 1
                {
                    table.header_image = true;
                }
                self.links.push((dest_url.into_string(), self.runs.len()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => {
                self.flush(range.start);
                self.gap = true;
            }
            TagEnd::Heading(_) => {
                self.flush(range.start);
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.flush(range.start);
                self.containers.pop();
                self.gap = true;
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    self.code_block(code, range.start);
                }
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.gap |= self.lists.is_empty();
            }
            TagEnd::Item => {
                self.flush(range.start);
                if self.has_marker() {
                    let (first, _) = self.prefixes();
                    self.push(range.start, &first, [], None);
                    if self.logical {
                        self.writer.rows.last_mut().unwrap().inset = cells(&first);
                    }
                }
                self.containers.pop();
            }
            TagEnd::TableCell => {
                let mut cell = std::mem::take(&mut self.runs);
                if let Some(source) = self.source {
                    cell = cell_runs(source, cell);
                }
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    let all = self.media.0;
                    let start = all.partition_point(|m| m.source.start < range.start);
                    let end = all.partition_point(|m| m.source.start < range.end);
                    self.media.0 = &all[start..end];
                    self.draw_table(table, range.start);
                    self.media.0 = all;
                }
                self.gap = true;
            }
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.muted -= 1,
            TagEnd::Link | TagEnd::Image => {
                let Some((url, first)) = self.links.pop() else {
                    return;
                };
                if self.source.is_none() {
                    return;
                }
                if self.logical
                    && self.table.is_none()
                    && !self.media.0.is_empty()
                    && let Ok(i) = self
                        .media
                        .0
                        .binary_search_by_key(&range.start, |m| m.source.start)
                {
                    self.pending.push(&self.media.0[i]);
                    return;
                }
                let label: String = self.runs[first..].iter().map(|r| &*r.text).collect();
                if url.starts_with("http") && !url.ends_with(&label) {
                    let at = range.end - 1;
                    self.runs.extend([
                        Run {
                            text: " (".into(),
                            source: at..at,
                            style: MUTED,
                            added: true,
                            single: false,
                        },
                        Run {
                            text: url.into(),
                            source: at..range.end,
                            style: MUTED,
                            added: true,
                            single: false,
                        },
                        Run {
                            text: ")".into(),
                            source: at..at,
                            style: MUTED,
                            added: true,
                            single: false,
                        },
                    ]);
                }
            }
            _ => {}
        }
    }

    fn style(&self) -> TextStyle {
        let tone = if !self.links.is_empty() {
            LINK.tone
        } else if self.muted > 0 {
            MUTED.tone
        } else if matches!(self.heading, Some(HeadingLevel::H1 | HeadingLevel::H2)) {
            "markdown.heading"
        } else {
            ""
        };
        TextStyle {
            tone,
            bold: self.bold > 0 || self.heading.is_some(),
            italic: self.italic > 0,
        }
    }

    /// What precedes the first row of a block and the rest of them.
    fn prefixes(&mut self) -> (Vec<Part>, Vec<Part>) {
        let (mut first, mut rest) = (vec![], vec![]);
        for container in &mut self.containers {
            match container {
                Container::Quote(style) => {
                    first.push((BAR.into(), *style));
                    rest.push((BAR.into(), *style));
                }
                Container::Item { marker, width } => {
                    let spaces = (" ".repeat(*width), TextStyle::default());
                    first.push(marker.take().map_or(spaces.clone(), |m| {
                        let style = if m == "☐ " { MUTED } else { MARKER };
                        (m, style)
                    }));
                    rest.push(spaces);
                }
            }
        }
        if !rest.is_empty() && self.indent() == 0 {
            return (vec![], vec![]);
        }
        (first, rest)
    }

    /// The columns that the open containers take before the text.
    fn indent(&self) -> usize {
        let width = |container: &Container| match container {
            Container::Quote(_) => 2,
            Container::Item { width, .. } => *width,
        };
        indent(self.width, self.containers.iter().map(width).sum())
    }

    fn rule(&mut self, source: usize, prefix: &[Part]) {
        if self.logical {
            self.push(source, prefix, [], None);
            let row = self.writer.rows.last_mut().unwrap();
            row.inset = cells(prefix);
            row.rule = true;
        } else {
            let line = "─".repeat(self.width.saturating_sub(cells(prefix)));
            self.push(source, prefix, [(line.as_str(), MUTED)], None);
        }
    }

    fn push<'b>(
        &mut self,
        source: usize,
        prefix: &'b [Part],
        parts: impl IntoIterator<Item = (&'b str, TextStyle)>,
        background: Option<&'static str>,
    ) {
        let inset = prefix.iter().map(|(text, style)| (text.as_str(), *style));
        self.writer.push(source, inset.chain(parts), background);
        if self.logical
            && let Some(Some(next)) = self.lists.last()
            && let Some((marker, _)) = prefix.last()
            && matches!(marker.as_str(), "☑ " | "☐ ")
            && let Some(row) = self.writer.rows.last_mut()
        {
            let check = if marker == "☑ " { 'x' } else { ' ' };
            row.ordered_task = Some(format!("{}. [{check}]", next - 1).into_boxed_str());
        }
    }

    fn separate(&mut self) {
        if std::mem::take(&mut self.gap) && (self.has_prior_rows || !self.writer.rows.is_empty()) {
            let mut bars: Vec<_> = (self.containers.iter())
                .filter_map(|container| match container {
                    Container::Quote(style) => Some((BAR, *style)),
                    Container::Item { .. } => None,
                })
                .collect();
            let inset = 2 * bars.len();
            if let Some((bar, _)) = bars.last_mut() {
                *bar = BAR.trim_end();
            }
            self.writer.push(self.at, bars, None);
            self.writer.fill();
            self.writer.rows.last_mut().unwrap().inset = inset;
        }
    }

    fn has_marker(&self) -> bool {
        matches!(
            self.containers.last(),
            Some(Container::Item {
                marker: Some(_),
                ..
            })
        )
    }

    fn flush(&mut self, source: usize) {
        self.flush_line(source, false);
    }

    fn flush_line(&mut self, source: usize, continues: bool) {
        let mut runs = std::mem::take(&mut self.runs);
        while runs.last().is_some_and(|run| run.text.trim().is_empty()) {
            runs.pop();
        }
        let pending = std::mem::take(&mut self.pending);
        if continues && runs.is_empty() {
            self.blank_lines.push((source, pending));
            return;
        }
        for (at, images) in std::mem::take(&mut self.blank_lines) {
            if images.is_empty() && !runs.is_empty() {
                self.block(&[], at, None);
            } else {
                self.media_lines(images, &[], !runs.is_empty() || self.has_marker());
            }
        }
        let standalone = matches!(pending.as_slice(), [image] if image.pure
            && runs.iter().all(|r| r.text.trim().is_empty() || image.source.contains(&r.source.start)));
        if !standalone && !runs.is_empty() {
            self.block(&runs, source, None);
        }
        let replaces = if runs.is_empty() {
            self.has_marker()
        } else {
            standalone
        };
        self.media_lines(pending, if standalone { &runs } else { &[] }, replaces);
    }

    fn media_lines(&mut self, images: Vec<&MatchedMedia>, label: &[Run], replaces: bool) {
        for (i, image) in images.into_iter().enumerate() {
            self.media_line(image, label);
            if !replaces || i > 0 {
                self.writer.fill();
            }
        }
    }

    fn media_line(&mut self, image: &MatchedMedia, label: &[Run]) {
        let (prefix, _) = self.prefixes();
        let alt: String = label
            .iter()
            .filter(|run| !run.added)
            .map(|run| &*run.text)
            .collect();
        self.push(
            image.source.start,
            &prefix,
            [(alt.trim(), TextStyle::default())],
            None,
        );
        let row = self.writer.rows.last_mut().unwrap();
        row.inset = cells(&prefix);
        row.media = Some(Box::new(image.spec.clone()));
    }

    fn block(&mut self, runs: &[Run], source: usize, code: Option<&str>) {
        #[cfg(test)]
        LAYOUTS.with(|layouts| layouts.set(layouts.get() + 1));
        let (first, rest) = self.prefixes();
        let mut glyphs = glyphs(runs);
        let is_diff = matches!(code, Some("diff" | "patch"));
        if let Some(language) = code
            && !is_diff
        {
            super::syntax::highlight(&mut glyphs, language);
        }
        let margin = usize::from(code.is_some() && !self.logical);
        let first_cells = cells(&first);
        let rest_cells = cells(&rest);
        let first_quoted = quoted(&first);
        let rest_quoted = quoted(&rest);
        let room = self.width.saturating_sub(rest_cells + 2 * margin).max(1);
        let mut diff = None;
        for (index, range) in wrap(&glyphs, room, code.is_none()).into_iter().enumerate() {
            let at = glyphs.get(range.start).map_or(source, |g| g.source);
            if is_diff && (range.start == 0 || glyphs[range.start - 1].text == "\n") {
                let sign = glyphs.get(range.start).map(|g| g.text);
                diff = match sign {
                    Some("+") => Some("diff.added"),
                    Some("-") => Some("diff.removed"),
                    _ => None,
                };
            }
            let join = joined(&glyphs, range.start);
            let line = &glyphs[range.clone()];
            let (prefix, prefix_cells, prefix_quoted) = if index == 0 {
                (&first, first_cells, first_quoted)
            } else {
                (&rest, rest_cells, rest_quoted)
            };
            let padding = [(" ", TextStyle::default())].into_iter().take(margin);
            let logical = self.logical;
            self.push(
                at,
                prefix,
                padding.chain(line.iter().map(|g| (g.shown(logical), g.style))),
                code.map(|_| diff.unwrap_or("code")),
            );
            let row = self.writer.rows.last_mut().unwrap();
            row.tabs = tabs(line, prefix_cells + margin);
            row.inset = if self.logical || join.is_some() || code.is_some() {
                prefix_cells + margin
            } else {
                prefix_quoted
            };
            row.heading = self.heading.map(|level| level as u8);
            row.join = join;
            row.map_actions(self.actions, line, prefix_cells + margin);
            if let Some((number, column)) = self.cell {
                let mut text = Vec::with_capacity(1);
                cell_text(&mut text, column, &glyphs, range.clone(), prefix_cells);
                let mut sources = Vec::new();
                if self.source.is_some() {
                    let start = prefix.iter().map(|(text, _)| text.len()).sum();
                    let cells = prefix_cells;
                    cell_source(&mut sources, column, &glyphs, range, cells, start, logical);
                }
                row.cells = Some(Box::new(Cells {
                    row: number,
                    text,
                    sources: sources.into(),
                    ..Default::default()
                }));
            }
        }
    }

    fn code_block(&mut self, mut code: Code<'a>, source: usize) {
        if let Some(last) = code.runs.last_mut() {
            let text = last.text.strip_suffix('\n').unwrap_or(&last.text);
            let end = text.strip_suffix('\r').unwrap_or(text).len();
            last.source.end -= (last.text.len() - end).min(last.source.len());
            last.text = last.text[..end].to_owned().into();
        }
        let meta = if !code.language.is_empty() {
            let text: String = code.runs.iter().map(|run| run.text.as_ref()).collect();
            Some(Arc::new(super::CodeBlock {
                language: code.language.as_str().into(),
                text: text.into(),
            }))
        } else {
            None
        };
        let start = self.writer.rows.len();
        self.block(&code.runs, source, Some(&code.language));
        if let Some(meta) = meta {
            for row in &mut self.writer.rows[start..] {
                row.code_block = Some(Arc::clone(&meta));
            }
        }
    }

    fn draw_table(&mut self, mut table: Table, source: usize) {
        let (media, cell_size) = self.media;
        table.header_image |= media.iter().any(|m| m.row == 0);
        if self.logical {
            return self.records(&table, source);
        }
        let mut rows: Vec<Vec<Vec<Glyph>>> = Vec::new();
        for row in &table.rows {
            rows.push(row.iter().map(|cell| glyphs(cell)).collect());
        }
        for image in media.iter().filter(|m| m.pure) {
            rows[image.row][image.col].clear();
        }
        for glyph in (rows.iter_mut().take(table.header.into()).flatten()).flatten() {
            glyph.style.bold = true;
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let size = |glyphs: &[Glyph]| glyphs.iter().map(|g| g.cells).sum::<usize>();
        let (mut widths, mut words) = (vec![1; columns], vec![1; columns]);
        for row in &rows {
            for (column, cell) in row.iter().enumerate() {
                for line in cell.split(|g| g.text == "\n") {
                    widths[column] = widths[column].max(size(line));
                    for word in line.split(|g| g.text == " ") {
                        words[column] = words[column].max(size(word).min(WORD));
                    }
                }
            }
        }
        let room = box_room(self.width, self.indent(), columns);
        for image in media {
            let natural = image.fit(usize::MAX, cell_size).0;
            widths[image.col] = widths[image.col].max(natural);
            words[image.col] = words[image.col].max(natural.min(WORD));
        }
        if words.iter().sum::<usize>() > room {
            return self.records(&table, source);
        }
        let (first, rest) = self.prefixes();
        let floors_sum = |height: usize| -> usize {
            widths
                .iter()
                .zip(&words)
                .map(|(width, word)| width.div_ceil(height).max(*word))
                .sum()
        };
        let (mut low, mut high) = (1, widths.iter().copied().max().unwrap_or(1));
        while low < high {
            let middle = (low + high) / 2;
            if floors_sum(middle) > room {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let floors: Vec<usize> = widths
            .iter()
            .zip(&words)
            .map(|(width, word)| width.div_ceil(low).max(*word))
            .collect();
        let mut spare = room - floors.iter().sum::<usize>();
        let mut order: Vec<_> = (0..columns).collect();
        order.sort_by_key(|column| widths[*column] - floors[*column]);
        for (i, column) in order.into_iter().enumerate() {
            let available = if media.is_empty() {
                spare
            } else {
                spare.div_ceil(columns - i)
            };
            let extra = available.min(widths[column] - floors[column]);
            widths[column] = floors[column] + extra;
            spare -= extra;
        }
        let mut lines: Vec<Vec<_>> = rows
            .iter()
            .map(|row| {
                let cells = row.iter().zip(&widths);
                cells
                    .map(|(cell, width)| {
                        wrap(cell, *width, true)
                            .into_iter()
                            .map(CellLine::Text)
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .collect();
        for (index, image) in media.iter().enumerate() {
            let cell = &mut lines[image.row][image.col];
            if image.pure {
                cell.clear();
            }
            let (width, height) = image.fit(widths[image.col], cell_size);
            let spare = widths[image.col] - width;
            let column = match table.alignments.get(image.col) {
                Some(Alignment::Right) => spare,
                Some(Alignment::Center) => spare / 2,
                _ => 0,
            };
            cell.extend((1..=height).map(|row| {
                CellLine::Image(MediaSlot {
                    index,
                    column,
                    width,
                    height,
                    row,
                })
            }));
        }
        let tall = lines.iter().flatten().any(|cell| cell.len() > 1);
        let rule = |left: &str, middle: &str, right: &str| {
            let line: Vec<_> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
            format!("{left}{}{right}", line.join(middle))
        };
        let indent = self::cells(&rest);
        let mut start = indent + 2;
        let columns: Arc<[_]> = (widths.iter())
            .map(|width| {
                let column = start..start + width;
                start += width + 3;
                column
            })
            .collect();
        let border = |renderer: &mut Self, prefix: &[Part], line: String, row: usize| {
            renderer.push(source, prefix, [(line.as_str(), MUTED)], None);
            renderer.writer.fill();
            renderer.writer.rows.last_mut().unwrap().cells = Some(Box::new(Cells {
                row,
                ..Default::default()
            }));
        };
        border(self, &first, rule("┌", "┬", "┐"), 0);
        let max_pad = widths.iter().copied().max().unwrap_or(0);
        let spaces = " ".repeat(max_pad);
        let mut parts: Vec<(&str, TextStyle)> = Vec::new();
        let mut sources = Vec::new();
        let prefix_bytes: usize = rest.iter().map(|(text, _)| text.len()).sum();
        for (index, (row, wrapped)) in rows.iter().zip(&lines).enumerate() {
            let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
            for line in 0..height {
                parts.clear();
                parts.push(("│ ", MUTED));
                let mut bytes = prefix_bytes + "│ ".len();
                sources.clear();
                let mut at = None;
                let mut slots = Vec::new();
                let mut targets = Vec::new();
                let (mut found, mut breaks) = (Vec::with_capacity(widths.len()), Vec::new());
                for (column, width) in widths.iter().enumerate() {
                    let range = match wrapped.get(column).and_then(|c| c.get(line)) {
                        Some(CellLine::Text(part)) => Some(part.clone()),
                        Some(CellLine::Image(slot)) => {
                            slots.push(MediaSlot {
                                column: columns[column].start + slot.column,
                                ..*slot
                            });
                            None
                        }
                        None => None,
                    };
                    let drawn = range.is_some();
                    let part = range.unwrap_or_default();
                    let cell = row.get(column).map_or(&[][..], |cell| cell);
                    let text = &cell[part.clone()];
                    at = at.or(text.first().map(|g| g.source));
                    let space = width.saturating_sub(size(text));
                    let left = match table.alignments.get(column) {
                        Some(Alignment::Right) => space,
                        Some(Alignment::Center) => space / 2,
                        _ => 0,
                    };
                    let start = columns[column].start + left;
                    if !self.actions.is_empty() {
                        targets.push((start, text));
                    }
                    bytes += left;
                    if self.source.is_some() && drawn {
                        let part = part.clone();
                        bytes = cell_source(&mut sources, column, cell, part, start, bytes, false);
                    }
                    if !text.is_empty() {
                        cell_text(&mut found, column, cell, part, start);
                        breaks.extend(tabs(text, start));
                    }
                    if left > 0 {
                        parts.push((&spaces[..left], TextStyle::default()));
                    }
                    parts.extend(text.iter().map(|g| (g.text, g.style)));
                    let right = space - left;
                    if right > 0 {
                        parts.push((&spaces[..right], TextStyle::default()));
                    }
                    let border = if column + 1 < widths.len() {
                        " │ "
                    } else {
                        " │"
                    };
                    bytes += right + border.len();
                    parts.push((border, MUTED));
                }
                self.push(at.unwrap_or(source), &rest, parts.iter().copied(), None);
                let drawn = self.writer.rows.last_mut().unwrap();
                for (offset, text) in targets {
                    drawn.map_actions(self.actions, text, offset);
                }
                drawn.tabs = breaks;
                drawn.cells = Some(Box::new(Cells {
                    row: index,
                    columns: columns.clone(),
                    text: found,
                    sources: sources.as_slice().into(),
                    media: vec![],
                }));
                for slot in slots {
                    slot.place(media, drawn);
                }
            }
            if index + 1 < rows.len() && (tall || (index == 0 && table.header)) {
                border(self, &rest, rule("├", "┼", "┤"), index);
            }
        }
        border(self, &rest, rule("└", "┴", "┘"), rows.len() - 1);
    }

    /// A table too narrow for its columns lists the cells of each row under the
    /// name of their column.
    fn records(&mut self, table: &Table, source: usize) {
        let (labels, body) = table.records();
        let mut at = source;
        let header = table.rows.len() - body.len();
        for (index, row) in body.iter().enumerate() {
            let (number, from) = (header + index, self.writer.rows.len());
            if index > 0 {
                let (_, rest) = self.prefixes();
                self.rule(at, &rest);
                self.writer.fill();
                self.writer.rows.last_mut().unwrap().cells = Some(Box::new(Cells {
                    row: number,
                    ..Default::default()
                }));
            }
            let mut empty = Vec::new();
            for (column, cell) in row.iter().enumerate() {
                at = cell.first().map_or(at, |run| run.source.start);
                let (media, cell_size) = self.media;
                let first = media.partition_point(|m| (m.row, m.col) < (number, column));
                let images = media[first..]
                    .iter()
                    .take_while(|m| (m.row, m.col) == (number, column));
                let pure = images.clone().any(|m| m.pure);
                let label_runs = cell;
                let cell = if pure { &[][..] } else { cell.as_slice() };
                let label = labels.get(column).into_iter().flatten().map(|run| Run {
                    text: run.text.replace('\n', " ").into(),
                    source: at..at,
                    style: TextStyle {
                        bold: true,
                        ..run.style
                    },
                    added: true,
                    single: run.single,
                });
                let mut runs: Vec<Run> = label.collect();
                if !runs.is_empty() {
                    let text = if cell.is_empty() { ":" } else { ": " };
                    runs.push(Run {
                        text: text.into(),
                        source: at..at,
                        style: MUTED,
                        added: true,
                        single: false,
                    });
                }
                runs.extend(cell.iter().cloned());
                if runs.is_empty() {
                    cell_text(&mut empty, column, &[], 0..0, 0);
                } else {
                    self.cell = Some((number, column));
                    self.block(&runs, at, None);
                    self.cell = None;
                }
                for (i, image) in images.enumerate() {
                    if self.logical {
                        self.media_line(image, if pure { label_runs } else { &[] });
                        continue;
                    }
                    let (first_prefix, rest) = self.prefixes();
                    let x = cells(&rest);
                    let (width, height) = image.fit(self.width.saturating_sub(x), cell_size);
                    let blank = " ".repeat(width);
                    for row in 1..=height {
                        let prefix = if row == 1 { &first_prefix } else { &rest };
                        self.push(at, prefix, [(blank.as_str(), TextStyle::default())], None);
                        let drawn = self.writer.rows.last_mut().unwrap();
                        drawn.cells = Some(Box::new(Cells {
                            row: number,
                            ..Default::default()
                        }));
                        MediaSlot {
                            index: first + i,
                            column: x,
                            width,
                            height,
                            row,
                        }
                        .place(media, drawn);
                    }
                }
            }
            if let Some(cells) = (self.writer.rows[from..].last_mut())
                .and_then(|row| row.cells.as_mut())
                .filter(|_| !empty.is_empty())
            {
                cells.text.extend(empty);
            }
        }
    }
}

/// The columns that quote bars take before the text.
fn quoted(prefix: &[Part]) -> usize {
    2 * prefix.iter().take_while(|(text, _)| text == BAR).count()
}

fn cells(parts: &[Part]) -> usize {
    use unicode_width::UnicodeWidthStr;
    parts.iter().map(|(text, _)| text.width()).sum()
}

#[cfg(test)]
mod tests {
    use super::super::{
        CellText, TAB, TextFormat,
        tests::{ordered, texts},
    };
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    fn render(text: &str, width: usize) -> Vec<TextRow> {
        let rows = TextFormat::Markdown.rows(text, width);
        ordered(&rows);
        mapped(text, &rows);
        rows
    }

    /// Every column that has a source leads back to itself.
    fn mapped(text: &str, rows: &[TextRow]) {
        for row in rows {
            let width = row.text.replace('\t', TAB).width();
            let mut column = 0;
            while column < width + 2 {
                let Some(found) = row.cell_at_column(column) else {
                    column += 1;
                    continue;
                };
                assert_eq!(found.columns.start, column, "{:?}", row.text);
                assert!(found.columns.end <= width, "{:?}", row.text);
                assert!(text.get(found.source.clone()).is_some());
                for byte in found.source.clone() {
                    let back = row.cell_at_source(byte).unwrap();
                    assert_eq!(back, found, "{:?}", row.text);
                }
                column = found.columns.end;
            }
            let positions: Vec<_> = row.cell_positions().collect();
            let drawn = positions.iter().filter(|found| !found.columns.is_empty());
            let columns = (0..width).filter_map(|column| row.cell_at_column(column));
            let mut columns: Vec<_> = columns.collect();
            columns.dedup();
            assert!(columns.iter().eq(drawn), "{:?}", row.text);
            for found in positions {
                let back = row.cell_at_source(found.source.start);
                assert_eq!(back, Some(found), "{:?}", row.text);
            }
        }
    }

    /// Part of the source of a cell.
    enum Piece {
        /// Each character shows as it is.
        Text(&'static str),
        /// All of it shows as one character.
        Entity(&'static str, &'static str),
        /// Escapes, marks and addresses.
        Markup(&'static str),
    }
    use Piece::{Entity, Markup, Text};

    /// A character of a table, without looking at any layout.
    struct Character {
        cell: (usize, usize),
        source: Range<usize>,
        shown: String,
    }

    /// Write a table and list the characters of its cells.
    fn table(prefix: &str, rows: &[Vec<Vec<Piece>>]) -> (String, Vec<Character>, Vec<usize>) {
        let rest = if prefix == "- " { "  " } else { prefix };
        let mut text = format!("Before.\n\n{prefix}");
        let (mut characters, mut hidden) = (vec![], vec![]);
        for (row, cells) in rows.iter().enumerate() {
            if row > 0 {
                text.push_str(rest);
            }
            for (column, cell) in cells.iter().enumerate() {
                text.push_str("| ");
                for piece in cell {
                    let start = text.len();
                    let mut show = |source, shown: &str| {
                        characters.push(Character {
                            cell: (row, column),
                            source,
                            shown: shown.into(),
                        });
                    };
                    match piece {
                        Text(part) => {
                            for (at, glyph) in part.grapheme_indices(true) {
                                show(start + at..start + at + glyph.len(), glyph);
                            }
                            text.push_str(part);
                        }
                        Entity(source, shown) => {
                            show(start..start + source.len(), shown);
                            text.push_str(source);
                        }
                        Markup(source) => {
                            hidden.extend(start..start + source.len());
                            text.push_str(source);
                        }
                    }
                }
                text.push(' ');
            }
            text.push_str("|\n");
            if row == 0 {
                text.push_str(&format!("{rest}|---|:-:|--:|\n"));
            }
        }
        text.push_str("\nAfter.");
        (text, characters, hidden)
    }

    fn pieces() -> Vec<Vec<Vec<Piece>>> {
        vec![
            vec![
                vec![Text("Name")],
                vec![Markup("**"), Text("Not"), Markup("**"), Text("es")],
                vec![Text("#")],
            ],
            vec![
                vec![Text("日本 語e\u{301}ñ 👩🏽‍💻")],
                vec![
                    Text("see "),
                    Markup("["),
                    Text("the "),
                    Markup("**"),
                    Text("d"),
                    Markup("\\"),
                    Text("]o"),
                    Markup("\\"),
                    Text("|cs"),
                    Markup("**"),
                    Text(" "),
                    Markup("`"),
                    Text("c d"),
                    Markup("`](https://example.com/a\\|b)"),
                    Text("  and   more"),
                ],
                vec![Entity("<br>", "\n"), Entity("&amp;", "&"), Text(" 1")],
            ],
            vec![
                vec![],
                vec![
                    Markup("\\"),
                    Text("| "),
                    Markup("\\"),
                    Text("* "),
                    Markup("\\"),
                    Text("\\ "),
                    Markup("\\"),
                    Text("[ "),
                    Markup("*"),
                    Text("it"),
                    Markup("*"),
                    Text(" "),
                    Markup("~~"),
                    Text("old"),
                    Markup("~~"),
                ],
                vec![],
            ],
            vec![
                vec![Text("a_very_long_identifier_that_never_fits_one_line")],
                vec![
                    Markup("`"),
                    Text("x"),
                    Markup("\\"),
                    Text("|"),
                    Markup("\\"),
                    Text("|界 y"),
                    Markup("`"),
                    Text(" "),
                    Markup("`` "),
                    Text("`q`"),
                    Markup(" ``"),
                ],
                vec![Text("tab\tend"), Entity("<br>", "\n"), Text("next")],
            ],
        ]
    }

    /// Characters that several events make, and entities that show several.
    fn split_pieces() -> Vec<Vec<Vec<Piece>>> {
        vec![
            vec![vec![Text("A")], vec![Text("B")], vec![Text("C")]],
            vec![
                vec![Entity("👩&zwj;💻", "👩‍💻"), Text("z")],
                vec![Text("*️⃣ x")],
                vec![Text("abcdefg"), Entity("&fjlig;", "fj")],
            ],
            vec![
                vec![Entity("&#9;", "\t"), Text("x")],
                vec![Entity("e**\u{301}", "e\u{301}"), Text("b"), Markup("**")],
                vec![
                    Entity("&nGg;", "⋙\u{338}"),
                    Text("界"),
                    Entity("&#x1f1e6;🇷", "🇦🇷"),
                ],
            ],
            vec![
                vec![Entity("&fjlig;\u{301}", "fj\u{301}"), Text("🇧🇷")],
                vec![],
                vec![
                    Text("#️⃣#️⃣"),
                    Entity("&ThickSpace;", "\u{205f}\u{200a}"),
                    Text("y"),
                ],
            ],
        ]
    }

    /// The symbol that a row shows on these columns.
    fn symbol(row: &TextRow, columns: Range<usize>) -> String {
        let mut at = 0;
        let mut text = String::new();
        for glyph in row.text.graphemes(true) {
            if columns.contains(&at) {
                text.push_str(glyph);
            }
            at += glyph.width();
        }
        text
    }

    /// Every row of a box ends at the same column, as a terminal draws it.
    fn aligned(rows: &[TextRow]) {
        let width = |text: &str| -> usize { text.graphemes(true).map(|g| g.width()).sum() };
        let rows = rows.iter().filter(|row| row.cells.is_some());
        let widths: std::collections::BTreeSet<_> = rows
            .flat_map(|row| {
                let spans = row.spans().map(|(text, _)| width(text)).sum();
                [width(&row.text), spans]
            })
            .collect();
        assert_eq!(widths.len(), 1, "{widths:?}");
    }

    #[test]
    fn a_byte_of_a_cell_is_the_same_character_at_any_width() {
        let (mut boxes, mut lists) = (0, 0);
        for (prefix, pieces) in ["", "> ", "- "]
            .into_iter()
            .flat_map(|prefix| [(prefix, pieces()), (prefix, split_pieces())])
        {
            let (text, characters, hidden) = table(prefix, &pieces);
            let mut carried: Vec<_> = characters.iter().map(|c| c.source.start).collect();
            for width in [90, 34, 52, 90, 24].into_iter().chain(1..100) {
                let rows = render(&text, width);
                let list = !rows.iter().any(|row| row.text.contains('┌'));
                (boxes, lists) = (boxes + usize::from(!list), lists + usize::from(list));
                if !list {
                    aligned(&rows);
                }
                let mut drawn = 0;
                for (character, carried) in characters.iter().zip(&mut carried) {
                    let found = TextRow::find_cell_source(&rows, *carried);
                    if list && character.cell.0 == 0 {
                        assert_eq!(found, None, "{width}");
                        continue;
                    }
                    let (index, found) = found.unwrap_or_else(|| {
                        panic!(
                            "{prefix}{width}: {:?} {:?}",
                            character.shown, character.source
                        )
                    });
                    let holds = |row: &&TextRow| row.cell_at_source(*carried).is_some();
                    assert_eq!(rows.iter().filter(holds).count(), 1);
                    let cells = rows[index].cells.as_ref().unwrap();
                    assert_eq!((cells.row, found.column), character.cell);
                    assert_eq!(found.source, character.source);
                    if found.columns.is_empty() {
                        assert!(matches!(&*character.shown, " " | "\n"));
                        assert_eq!(rows[index + 1].cells.as_ref().unwrap().row, cells.row);
                        continue;
                    }
                    let shown = symbol(&rows[index], found.columns.clone());
                    assert_eq!(shown, character.shown.replace('\t', TAB), "{prefix}{width}");
                    for column in found.columns.clone() {
                        let back = rows[index].cell_at_column(column);
                        assert_eq!(back.as_ref(), Some(&found));
                    }
                    drawn += found.columns.len();
                    *carried = found.source.start;
                }
                let columns = rows.iter().flat_map(|row| {
                    (0..row.text.width()).filter(|column| row.cell_at_column(*column).is_some())
                });
                assert_eq!(columns.count(), drawn, "{prefix}{width}");
                for byte in &hidden {
                    assert_eq!(TextRow::find_cell_source(&rows, *byte), None);
                }
            }
            let last = characters.iter().map(|character| character.source.start);
            assert!(last.eq(carried));
        }
        assert!(boxes > 60 && lists > 60, "{boxes} {lists}");
    }

    /// Replace the columns without a source.
    fn masked(row: &TextRow) -> String {
        let mut at = 0;
        let glyph = |glyph: &str| {
            let width = glyph.width();
            let found = row.cell_at_column(at);
            at += width;
            match found {
                Some(_) => glyph.replace(' ', "_"),
                None => "·".repeat(width),
            }
        };
        row.text.graphemes(true).map(glyph).collect()
    }

    #[test]
    fn what_the_layout_adds_to_a_table_has_no_source() {
        let text = "| Name | Notes |\n|:-:|--:|\n\
            | 日本 | a [l\\|k](https://example.com/x) b |\n| | `c` |";
        let show = |width| -> Vec<_> {
            let rows = render(text, width);
            let rows = rows.iter().map(|row| (row.text.clone(), masked(row)));
            rows.collect()
        };
        let boxed = [
            (
                "┌──────┬─────────────────────────────────┐",
                "··········································",
            ),
            (
                "│ Name │                           Notes │",
                "··Name·····························Notes··",
            ),
            (
                "├──────┼─────────────────────────────────┤",
                "··········································",
            ),
            (
                "│ 日本 │ a l|k (https://example.com/x) b │",
                "··日本···a_l|k························_b··",
            ),
            (
                "│      │                               c │",
                "·······································c··",
            ),
            (
                "└──────┴─────────────────────────────────┘",
                "··········································",
            ),
        ];
        let list = [
            ("Name: 日本", "······日本"),
            ("Notes: a l|k ", "·······a_l|k·"),
            ("(https://examp", "··············"),
            ("le.com/x) b", "·········_b"),
            ("──────────────", "··············"),
            ("Name:", "·····"),
            ("Notes: c", "·······c"),
        ];
        let owned = |(text, mask): &(&str, &str)| ((*text).into(), (*mask).into());
        assert_eq!(show(52), boxed.iter().map(owned).collect::<Vec<_>>());
        assert_eq!(show(14), list.iter().map(owned).collect::<Vec<_>>());
    }

    #[test]
    fn marks_and_entities_keep_their_columns_across_styles() {
        for cell in [
            "a_\u{301}b",
            "*\u{fe0f}\u{20e3} x",
            "e**\u{301}**b",
            "&fjlig;x",
            "🇦**🇷** y",
            "\u{301}a",
            "a\u{200b} b \u{1b}c \u{85}d",
            "`` ` `` ` a\\|` `\\\\|` \\`x\\|y`",
            "<br>a<br><br>b",
        ] {
            let text = format!("| {cell} | x |\n|---|---|\n| | {cell} |\n| y | |");
            for width in 1..40 {
                render(&text, width);
            }
        }
    }

    #[test]
    fn pipes_in_the_code_of_a_table_point_to_the_pipe() {
        let text = "| `` ` `` | `a\\|b` | `\\\\|` |\n|---|---|---|";
        let row = &render(text, 40)[1];
        assert_eq!(row.text, "│ ` │ a|b │ \\| │");
        let sources = [2, 6, 7, 8, 12, 13].map(|column| {
            let source = row.cell_at_column(column).unwrap().source;
            (source.start, &text[source])
        });
        let expected = [
            (5, "`"),
            (13, "a"),
            (15, "|"),
            (16, "b"),
            (22, "\\"),
            (24, "|"),
        ];
        assert_eq!(sources, expected);
    }

    #[test]
    fn a_character_of_several_events_keeps_the_borders_in_place() {
        for (cell, source, columns) in [
            ("👩&zwj;💻z", "👩&zwj;💻", 2..4),
            ("*️⃣ x", "*️⃣", 2..4),
            ("&fjlig;z", "&fjlig;", 2..4),
            ("&#9;x", "&#9;", 2..6),
        ] {
            let text = format!("| {cell} | X |\n|---|---|");
            let row = &render(&text, 40)[1];
            let found = row.cell_at_column(2).unwrap();
            assert_eq!((&text[found.source], found.columns), (source, columns));
            let border = symbol_at(row, "│", 1);
            assert_eq!(row.cell_at_column(border), None, "{cell}");
            let x = row.cell_at_column(border + 2).unwrap();
            assert_eq!(&text[x.source], "X", "{cell}");
            assert_eq!(row.cell_at_column(symbol_at(row, "│", 2)), None);
        }
    }

    /// The column of a repeated symbol, as a terminal draws the row.
    fn symbol_at(row: &TextRow, symbol: &str, index: usize) -> usize {
        let mut at = 0;
        let columns = row.text.graphemes(true).filter_map(|glyph| {
            let start = at;
            at += glyph.width();
            (glyph == symbol).then_some(start)
        });
        columns.collect::<Vec<_>>()[index]
    }

    #[test]
    fn an_entity_with_several_characters_stays_on_one_row() {
        let text = "| abcdefg&fjlig; | X |\n|---|---|\n| abcdefg&fjlig; | Y |";
        let entity = text.rfind("&fjlig;").unwrap();
        for width in 1..30 {
            let rows = render(text, width);
            let holds = |row: &&TextRow| row.cell_at_source(entity).is_some();
            let rows: Vec<_> = rows.iter().filter(holds).collect();
            assert_eq!(rows.len(), 1, "{width}");
            let found = rows[0].cell_at_source(entity).unwrap();
            assert_eq!(symbol(rows[0], found.columns), "fj", "{width}");
        }
    }

    #[test]
    fn a_tab_from_an_entity_is_one_character_without_a_width() {
        let text = "| A | B |\n|---|---|\n| &#9;x | y |";
        let rows = logical_lines(text);
        mapped(text, &rows);
        assert_eq!(rows[0].text, "A: \tx");
        let found: Vec<_> = (rows[0].cell_positions())
            .map(|found| (&text[found.source], found.columns))
            .collect();
        assert_eq!(found, [("&#9;", 3..7), ("x", 7..8)]);
    }

    #[test]
    fn a_reader_without_a_width_finds_cells_too() {
        let text = "> | A | B |\n> |---|---|\n> | x\ty | **z** |";
        let rows = logical_lines(text);
        mapped(text, &rows);
        assert_eq!(rows[0].text, "▎ A: x\ty");
        let y = text.find('y').unwrap();
        let (index, found) = TextRow::find_cell_source(&rows, y).unwrap();
        assert_eq!((index, found.columns), (0, 10..11));
        let (index, found) = TextRow::find_cell_source(&rows, text.find('z').unwrap()).unwrap();
        assert_eq!((index, found.columns), (1, 5..6));
        assert_eq!(rows[0].cell_at_column(0), None);
    }

    #[test]
    fn only_table_cells_have_a_source_map() {
        let text = "one **two**\n\n- three\n\n```\nfour\n```\n\n| a |\n|---|\n\nfive";
        let rows = render(text, 40);
        for (word, found) in [
            ("two", false),
            ("four", false),
            ("a |", true),
            ("five", false),
        ] {
            let at = text.find(word).unwrap();
            assert_eq!(
                TextRow::find_cell_source(&rows, at).is_some(),
                found,
                "{word}"
            );
        }
    }

    #[test]
    fn syntax_survives_streaming_wrapping_and_nested_markdown() {
        let text = "> ```RS,ignore\n> fn log() {\n>     /* e\u{301}🍊\n>     still a comment */\n>     let n = 42;\n> }";
        for suffix in ["", "\n> ```"] {
            let rows = render(&format!("{text}{suffix}"), 18);
            let spans = || rows.iter().flat_map(TextRow::spans);
            assert!(spans().any(|(s, style)| s == "fn" && style.tone == "syntax.keyword"));
            assert!(spans().any(|(s, style)| s == "42" && style.tone == "syntax.number"));
            assert!(
                spans().any(|(s, style)| s.contains("still") && style.tone == "syntax.comment")
            );
            assert!(
                spans()
                    .any(|(s, style)| s.contains("e\u{301}🍊") && style.tone == "syntax.comment")
            );
            let last = rows.last().unwrap();
            assert_eq!(last.offset, text.find('}').unwrap() + 1);
            assert!(rows.iter().all(|r| r.background == Some("code")));
        }
    }

    #[test]
    fn unknown_fences_keep_plain_text_and_language_aliases_work() {
        for language in ["", "unknown", "python", "Py"] {
            let rows = render(&format!("```{language}\nreturn\t\"é\"\x1b"), 40);
            assert_eq!(texts(&rows), [" return    \"é\"�"]);
            let colored = rows[0]
                .spans()
                .any(|(s, style)| s.contains("é") && style.tone == "syntax.string");
            assert_eq!(colored, matches!(language, "python" | "Py"));
        }
    }

    #[test]
    fn blocks_keep_their_spacing_and_structure() {
        let text = "# Plan\n\nFirst line\nsecond **line**\n\n- one\n- two\n  1. deep\n  2. er\n- [x] done\n\n> quoted\n>\n> more\n\n---\nVec<T> and a \\* b &amp; c";
        assert_eq!(
            texts(&render(text, 20)),
            [
                "Plan",
                "First line",
                "second line",
                "",
                "• one",
                "• two",
                "  1. deep",
                "  2. er",
                "☑ done",
                "",
                "▎ quoted",
                "▎",
                "▎ more",
                "",
                "────────────────────",
                "",
                "Vec<T> and a * b & c",
            ]
        );
        assert_eq!(texts(&render("- a\n\n- b", 20)), ["• a", "", "• b"]);
        assert_eq!(
            texts(&render("- a\n  - b\n    - c\n      - d", 20)),
            ["• a", "  ◦ b", "    ▪ c", "      ▪ d"]
        );
    }

    #[test]
    fn alerts_color_their_label_and_bar() {
        let rows = render("> [!WARNING]\n> Back up\n>\n> > first\n\n> [!NO] plain", 20);
        assert_eq!(
            texts(&rows),
            [
                "▎ Warning",
                "▎ Back up",
                "▎",
                "▎ ▎ first",
                "",
                "▎ [!NO] plain"
            ]
        );
        let tone = |row: usize| rows[row].spans().next().unwrap().1.tone;
        assert_eq!((tone(0), tone(2)), ("markdown.warning", "markdown.warning"));
        assert_eq!(rows[3].spans().nth(1).unwrap().1.tone, "muted");
        assert_eq!(tone(5), "muted");
    }

    #[test]
    fn every_row_of_a_heading_has_its_level() {
        let rows = render("## one two\ntext\n#### deep", 5);
        let levels: Vec<_> = rows.iter().map(|row| row.heading).collect();
        assert_eq!(levels, [Some(2), Some(2), None, None, Some(4)]);
    }

    #[test]
    fn logical_markdown_retains_structure_before_reflow() {
        let rows = logical_lines(
            "> 1. hello\n\n---\n\n| A | B |\n| --- | --- |\n| one | two |\n| three | four |\n\n```make\n\tbuild\n```",
        );
        assert_eq!(rows[0].inset, 5);
        assert!(rows.iter().any(|r| r.rule && r.text.is_empty()));
        assert!(rows.iter().any(|r| r.text == "B: two"));
        let separator = rows.iter().find(|r| r.rule && r.cells.is_some()).unwrap();
        assert!(separator.text.is_empty() && separator.filler.is_some());
        assert_eq!(separator.cells.as_ref().unwrap().row, 2);
        assert_eq!(rows.last().unwrap().text, "\tbuild");
    }

    #[test]
    fn words_wrap_under_their_marker_and_remember_their_source() {
        let text = "- alpha beta gamma\n- superlongword";
        let rows = render(text, 12);
        assert_eq!(
            texts(&rows),
            ["• alpha beta", "  gamma", "• superlongw", "  ord"]
        );
        assert_eq!(rows[1].offset, text.find("gamma").unwrap() + 1);
        assert_eq!(rows[2].offset, text.find("super").unwrap() + 1);
    }

    #[test]
    fn actions_follow_visible_cells_across_styles_wrapping_and_table_alignment() {
        let text = "- 界 [**go**](file) and `src/file`";
        let actions = ["[**go**](file)", "src/file"].map(|value| {
            let start = text.find(value).unwrap();
            TextAction {
                range: start..start + value.len(),
                value: value.into(),
                underline: true,
            }
        });
        let rows = rows(text, 12, &actions);
        assert_eq!(rows[0].actions[0].range, 5..7);
        assert_eq!(rows[1].actions[0].range, 2..10);
        assert_eq!(&*rows[1].actions[0].value, "src/file");

        let text = "a | heading\n--- | ---:\nx | target";
        let action = TextAction {
            range: text.find("target").unwrap()..text.len(),
            value: "pick".into(),
            underline: false,
        };
        let table = super::rows(text, 40, std::slice::from_ref(&action));
        let row = &table[table.len() - 2];
        assert_eq!(row.actions.len(), 1);
        assert_eq!(row.actions[0].range, 7..13);
        let table = super::rows(text, 8, &[action]);
        assert_eq!(texts(&table), ["a: x", "heading:", "target"]);
        assert_eq!(table[2].actions[0].range, 0..6);
    }

    #[test]
    fn inline_styles_and_links_are_visible() {
        let text =
            "**bold** *it* `code` [docs](https://a.dev/x) [main.rs](/app/main.rs) <https://b.dev>";
        let rows = render(text, 200);
        let spans: Vec<_> = rows[0].spans().collect();
        let find = |text: &str| spans.iter().find(|(t, _)| *t == text).unwrap().1;
        assert!(find("bold").bold && find("it").italic);
        assert_eq!(find("code").tone, "markdown.code");
        assert_eq!(find("docs").tone, "markdown.link");
        assert_eq!(find(" (https://a.dev/x)").tone, "muted");
        assert!(rows[0].text.ends_with(" main.rs https://b.dev"));
    }

    #[test]
    fn code_keeps_its_spaces_and_renders_before_the_fence_closes() {
        let text = "Run:\n```rust\nfn a() {\n\n    b\n}\n";
        for text in [text.to_owned(), format!("{text}```\nafter")] {
            let rows = render(&text, 30);
            let code: Vec<_> = rows.iter().filter(|r| r.background.is_some()).collect();
            let lines: Vec<_> = code.iter().map(|r| r.text.as_str()).collect();
            assert_eq!(lines, [" fn a() {", " ", "     b", " }"]);
            assert_eq!(code[2].offset, text.find("    b").unwrap() + 1);
        }
        let rows = render("```diff\n-old\n+new\n same\n```", 30);
        let backgrounds: Vec<_> = rows.iter().map(|r| r.background.unwrap()).collect();
        assert_eq!(backgrounds, ["diff.removed", "diff.added", "code"]);
        assert_eq!(texts(&render("```\n```", 30)), [" "]);
    }

    #[test]
    fn tables_have_a_box_and_wrap_their_cells() {
        let text = "| Name | Count |\n|---|--:|\n| a long name | 1 |\n| b | 22 |";
        assert_eq!(
            texts(&render(text, 40)),
            [
                "┌─────────────┬───────┐",
                "│ Name        │ Count │",
                "├─────────────┼───────┤",
                "│ a long name │     1 │",
                "│ b           │    22 │",
                "└─────────────┴───────┘",
            ]
        );
        let rows = render(text, 20);
        assert_eq!(
            texts(&rows),
            [
                "┌──────────┬───────┐",
                "│ Name     │ Count │",
                "├──────────┼───────┤",
                "│ a long   │     1 │",
                "│ name     │       │",
                "├──────────┼───────┤",
                "│ b        │    22 │",
                "└──────────┴───────┘",
            ]
        );
        let tone = |row: usize| rows[row].spans().next().unwrap().1.tone;
        assert_eq!((tone(0), tone(3)), ("muted", "muted"));
        assert!(
            rows[1]
                .spans()
                .any(|(text, style)| text == "Name" && style.bold)
        );
        assert!(
            rows[3]
                .spans()
                .any(|(text, style)| text.starts_with("a long") && !style.bold)
        );
        let cells = |row: usize| rows[row].cells.clone().unwrap();
        assert_eq!((cells(0).row, cells(2).row, cells(5).row), (0, 0, 1));
        let border = |row: &usize| cells(*row).columns.is_empty() && cells(*row).text.is_empty();
        assert!([0, 2, 5, 7].iter().all(border));
        assert_eq!((cells(3).row, cells(4).row, cells(6).row), (1, 1, 2));
        let bounds = [3, 4, 6].map(|row| cells(row).columns);
        assert!(bounds.iter().all(|columns| **columns == [2..10, 13..18]));
        let text = |column, columns, join: Option<&str>| CellText {
            column,
            columns,
            join: join.map(Into::into),
        };
        assert_eq!(cells(3).text, [text(0, 2..8, None), text(1, 17..18, None)]);
        assert_eq!(cells(4).text, [text(0, 2..6, Some(" "))]);
        assert_eq!(
            texts(&render("- | a | b |\n  |:-:|---|", 20)),
            ["• ┌───┬───┐", "  │ a │ b │", "  └───┴───┘"]
        );
    }

    /// The text of the cells is the same in a box and in a list. The rows know
    /// which part of them is a label or an address.
    #[test]
    fn cells_have_the_same_text_in_a_box_and_in_a_list() {
        let text = "| Name | Notes |\n|---|--:|\n\
            | alpha | see [the docs](https://example.com/a/long/page) and  more |\n\
            | | superlongidentifierhere<br>next |\n| x\\|y &amp; `code` | |\n";
        let expected = [
            ((1, 0), "alpha"),
            ((1, 1), "see the docs and  more"),
            ((2, 0), ""),
            ((2, 1), "superlongidentifierhere\nnext"),
            ((3, 0), "x|y & code"),
            ((3, 1), ""),
        ];
        let mut boxes = 0;
        for width in 5..70 {
            let mut cells = std::collections::BTreeMap::<_, String>::new();
            let rows = render(text, width);
            boxes += usize::from(rows[0].text.starts_with('┌'));
            for row in &rows {
                let drawn = row.cells.as_ref().unwrap();
                let mut first = std::collections::BTreeSet::new();
                for column in 0..drawn.columns.len() {
                    cells.entry((drawn.row, column)).or_default();
                }
                for part in &drawn.text {
                    let known = cells.contains_key(&(drawn.row, part.column));
                    let cell = cells.entry((drawn.row, part.column)).or_default();
                    if first.insert(part.column) && known && !cell.is_empty() {
                        cell.push_str(part.join.as_deref().unwrap_or("\n"));
                    }
                    let columns = row.text.chars().skip(part.columns.start);
                    cell.extend(columns.take(part.columns.len()));
                }
            }
            let body = cells.range((1, 0)..).map(|(at, text)| (*at, &**text));
            assert_eq!(body.collect::<Vec<_>>(), expected, "{width}");
        }
        assert!((20..50).contains(&boxes), "{boxes}");
    }

    #[test]
    fn columns_share_the_width_to_keep_the_table_short() {
        let text = "| Task | Why | Status |\n|---|---|---|\n| Draw the box | Borders make the grid easy to scan and separate it from the prose | in progress |";
        assert_eq!(
            texts(&render(text, 50)),
            [
                "┌─────────┬────────────────────────┬─────────────┐",
                "│ Task    │ Why                    │ Status      │",
                "├─────────┼────────────────────────┼─────────────┤",
                "│ Draw    │ Borders make the grid  │ in progress │",
                "│ the box │ easy to scan and       │             │",
                "│         │ separate it from the   │             │",
                "│         │ prose                  │             │",
                "└─────────┴────────────────────────┴─────────────┘",
            ]
        );
        let text = "| File | Note |\n|---|---|\n| crates/naive-ui/src/text/markdown.rs | short words here |";
        assert_eq!(
            texts(&render(text, 34)),
            [
                "┌────────────────────┬───────────┐",
                "│ File               │ Note      │",
                "├────────────────────┼───────────┤",
                "│ crates/naive-ui/sr │ short     │",
                "│ c/text/markdown.rs │ words     │",
                "│                    │ here      │",
                "└────────────────────┴───────────┘",
            ]
        );
    }

    #[test]
    fn narrow_tables_list_each_row_under_its_column_names() {
        let text = "| Name | Count |\n|---|--:|\n| a long name | 1 |\n| b | |";
        let rows = render(text, 14);
        assert_eq!(
            texts(&rows),
            [
                "Name: a long ",
                "name",
                "Count: 1",
                "──────────────",
                "Name: b",
                "Count:",
            ]
        );
        assert!(rows[0].spans().eq([
            (
                "Name",
                TextStyle {
                    bold: true,
                    ..Default::default()
                }
            ),
            (": ", MUTED),
            ("a long ", TextStyle::default()),
        ]));
        assert_eq!(rows[0].offset, text.find("a long").unwrap() + 1);
        let columns = |row: &TextRow| row.cells.as_ref().map(|cells| cells.columns.len());
        assert!(rows.iter().all(|row| columns(row) == Some(0)));
        assert_eq!(
            texts(&render("| Name | Count |\n|---|---|", 9)),
            ["Name", "Count"]
        );
        let nested = render("> - | Name | Count |\n>   |---|---|\n>   | a | 1 |", 14);
        assert_eq!(texts(&nested), ["▎ • Name: a", "▎   Count: 1"]);
    }

    #[test]
    fn any_prefix_of_a_reply_renders_at_any_width() {
        let text = "## T\r\n1. a **b\n   - c `d` | e\n\n     ```py\n     x = 1\n     ```\n> > q\n\n| a | b |\n|:-:|---|\n| 🍊<br>x | [l](http://x) |\n\n<div>\nhi\n</div>\n\n![i](http://y)\n* * *\n";
        for end in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
            for width in [1, 2, 7, 12, 80] {
                render(&text[..end], width);
            }
        }
        let deep = format!("{}end", "> ".repeat(500));
        assert!(render(&deep, 20).iter().any(|r| r.text.contains("end")));
    }

    /// Compare every field of the rows with a layout that reuses nothing. The
    /// tail has no actions, so it starts from other cached rows.
    fn assert_fresh(text: &str, width: usize, actions: &[TextAction]) {
        let fresh = layout(parse_events(text), width, actions, Some(text));
        assert_eq!(
            format!("{:#?}", rows(text, width, actions)),
            format!("{fresh:#?}"),
            "{text:?}"
        );
        let plain = layout(parse_events(text), width, &[], Some(text));
        let last = &plain[plain.len().saturating_sub(5)..];
        assert_eq!(
            format!("{:#?}", rows_tail(text, width, Some(5))),
            format!("{last:#?}"),
            "{text:?}"
        );
    }

    #[test]
    fn a_cached_prefix_needs_the_same_text_and_actions() {
        let table = format!("| A |\n|---|\n| {} |", "one ".repeat(80));
        let action = |range: Range<usize>, value: &str| TextAction {
            range,
            value: value.into(),
            underline: true,
        };
        let (cell, end) = (table.find("one").unwrap(), table.len());
        let cell = cell..cell + 3;
        let more = format!("{table}\n\nSee src/a.rs");
        let link = end + 6..more.len();
        for width in [60, 13] {
            for actions in [
                vec![],
                vec![action(cell.clone(), "one"), action(link.clone(), "a")],
                vec![action(cell.clone(), "two"), action(link.clone(), "a")],
                vec![action(end - 4..end + 3, "both")],
            ] {
                assert_fresh(&table, width, &actions[..actions.len().min(1)]);
                assert_fresh(&more, width, &actions);
            }
            assert_fresh(&table, width, &[]);
            assert_fresh(&format!("{}🍊\n\nend", &table[..end - 2]), width, &[]);
            assert_fresh(&table[..end - 9], width, &[]);
            assert_fresh(&table.replacen("one", "two", 1), width, &[]);
        }
    }

    /// Send a message in two parts, cut at any place, and then the next lines.
    fn assert_streams(text: &str) {
        let show = |end: usize, width| {
            let text = &text[..end];
            let links: Vec<_> = text
                .match_indices("src/a.rs")
                .map(|(at, link)| TextAction {
                    range: at..at + link.len(),
                    value: format!("{link}:{at}").into(),
                    underline: true,
                })
                .collect();
            assert_fresh(text, width, &links);
        };
        let ends = |from| (from..=text.len()).filter(|i| text.is_char_boundary(*i));
        for cut in ends(257) {
            for width in [60, 13] {
                PREFIXES.with(|cache| cache.borrow_mut().clear());
                show(cut, width);
                for end in ends(cut + 1).step_by(9).take(4) {
                    show(end, width);
                }
                show(text.len(), width);
            }
        }
    }

    #[test]
    fn blank_lines_keep_an_open_fence_open() {
        let prose = "See src/a.rs. ".repeat(20);
        for (open, body, close) in [
            (
                "```rust",
                "fn a() {}\n\n\n    // 界🍊 e\u{301}\n\n# b",
                "```",
            ),
            ("~~~", "one\n\n```\n\ntwo\n\n~~\n\nthree", "~~~~  "),
            (
                "````md",
                "```\n\nsrc/a.rs\n\n```\n\n    ````\n\nend",
                "  ````",
            ),
            ("```", "```\u{a0}\n\n``` x\n\n```\t\n\n/* a\n\n b */", "```"),
            ("  ~~~", "\n\n~~~ x\n\n~~~`\n\nend", "   ~~~"),
        ] {
            let text = format!("{prose}\n\n{open}\n{body}\n{close}\n\nAfter src/a.rs\n\n> end");
            assert_streams(&text);
            assert_streams(&text.replace('\n', "\r\n"));
        }
    }

    #[test]
    fn only_a_closing_fence_ends_a_code_block() {
        for text in [
            "```\ncode\n```",
            "```rust\n\n```  ",
            "~~~\n~~~~~",
            "  ````\n```\n   ````",
            "```\r\ncode\r\n```",
        ] {
            assert!(closed_fence(text), "{text:?}");
        }
        for text in [
            "",
            "```",
            "``````",
            "```\n",
            "```\ncode",
            "```\n``",
            "```\n~~~",
            "```\n    ```",
            "```\n\t```",
            "```\n``` x",
            "```\n```\u{a0}",
            "```\n``` \t",
            "```\ncode\n```\n",
            "````\n```\n\n",
            "    ```\n    code",
            "code\n```",
        ] {
            assert!(!closed_fence(text), "{text:?}");
        }
    }

    /// The cuts of the last layout that the cache kept.
    fn cuts() -> Vec<usize> {
        PREFIXES.with(|cache| {
            let cache = cache.borrow();
            let cuts = cache.last().unwrap().checkpoints.iter();
            cuts.map(|cut| cut.byte_end).collect()
        })
    }

    #[test]
    fn a_closed_fence_is_still_reused() {
        let text = format!("```\n{}\n```", "code ".repeat(60));
        rows(&text, 60, &[]);
        assert_eq!(cuts(), [text.len()]);
        let more = text.clone() + "\n\nend";
        assert_fresh(&more, 60, &[]);
        assert_eq!(cuts(), [text.len(), more.len()]);
    }

    #[test]
    fn a_quote_that_ends_in_html_or_code_is_laid_out_again() {
        let prose = "See src/a.rs. ".repeat(20);
        let stream = |quote: &str| {
            PREFIXES.with(|cache| cache.borrow_mut().clear());
            let text = format!("{prose}\n\n{quote}");
            rows(&text, 60, &[]);
            let reused = cuts().contains(&text.len());
            assert_streams(&format!("{text}\n\nmore src/a.rs"));
            reused
        };
        for quote in [
            "> <!--",
            "> <!--foo-->",
            "> <pre>ok</pre>",
            "> <div>",
            "> > <!--",
            "> text\n> <pre>",
            "> - <div>",
            "> [!NOTE]\n> <?xml",
            "> ```\n>  ",
            "> > ~~~\n> > a\n> >\n> >",
        ] {
            assert!(!stream(quote), "{quote:?}");
        }
        for quote in [
            "> text",
            "> a Vec<T> and <b>",
            "> > deep",
            "> <div>\n>\n> text",
            "> <!--foo-->\n> - item",
            "> ```\n> a\n> ```\n> text",
        ] {
            assert!(stream(quote), "{quote:?}");
        }
    }

    #[test]
    fn rows_without_text_never_take_a_byte_from_the_text() {
        let text = "one two three\n\nfour five six\n\n> quoted words here\n>\n> and more\n\n\
            | A | B |\n|---|---|\n| some long cell | x |\n| next | another cell |\n\n\
            - item\n\n- other item\n\n---\n\n```\ncode here\n```\n\nlast words";
        for width in 6..60 {
            let rows = render(text, width);
            ordered(&rows);
            for (i, row) in rows.iter().enumerate() {
                let drawn = row.text.trim_matches([' ', '▎']);
                let border = row
                    .cells
                    .as_ref()
                    .is_some_and(|cells| cells.columns.is_empty() && cells.text.is_empty());
                let line = drawn.starts_with('─') && row.offset < text.find("---\n\n```").unwrap();
                assert_eq!(
                    row.filler.is_some(),
                    drawn.is_empty() || border || line,
                    "{drawn}"
                );
                if drawn.is_empty() {
                    let next = &rows[i + 1];
                    assert!(row.offset <= next.offset && row.offset > rows[i - 1].offset);
                    assert_eq!(
                        &text[row.offset - 2..row.offset - 1],
                        if row.text.is_empty() { "\n" } else { " " }
                    );
                }
            }
        }
    }

    #[test]
    fn streaming_prefix_cache_matches_uncached_layout() {
        let block = "## Heading\n\nSome **bold** prose with `code` and [link](https://example.com/a).\n\n\
            > Quoted paragraph\n>\n> Second quote line\n\n\
            | A | B |\n|---|---|\n| 1 | 2 |\n\n\
            ```rust\nfn demo() -> usize {\n    42\n}\n```\n\n\
                indented_one()\n\n";
        let mut growing = String::new();
        for _ in 0..4 {
            growing.push_str(block);
            let cached = rows(&growing, 60, &[]);
            let fresh = layout(parse_events(&growing), 60, &[], Some(&growing));
            assert_eq!(cached.len(), fresh.len());
            for (a, b) in cached.iter().zip(&fresh) {
                assert_eq!((a.offset, a.filler), (b.offset, b.filler));
                assert_eq!(a.text, b.text);
                assert_eq!(a.background, b.background);
                assert_eq!(a.heading, b.heading);
                assert_eq!(a.inset, b.inset);
                assert_eq!(a.cells, b.cells);
                assert!(a.spans().eq(b.spans()));
            }
            let tail = rows_tail(&growing, 60, Some(5));
            assert_eq!(tail.len(), 5);
            for (a, b) in tail.iter().zip(&fresh[fresh.len() - 5..]) {
                assert_eq!(a.text, b.text);
                assert_eq!(a.offset, b.offset);
            }
        }
    }
}
