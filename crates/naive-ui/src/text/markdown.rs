//! Markdown for a terminal. Incomplete text renders too, because replies are
//! painted while they arrive. The HTML formatter lays out its blocks here too.
use std::ops::Range;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use super::{
    Cells, Glyph, MUTED, Run, TextAction, TextRow, TextStyle, Writer, glyphs, joined, tabs, wrap,
};

const MARKER: TextStyle = TextStyle::tone("accent");
const CODE: TextStyle = TextStyle::tone("markdown.code");
const LINK: TextStyle = TextStyle::tone("markdown.link");

const BAR: &str = "▎ ";
/// A table column can break words longer than this.
const WORD: usize = 12;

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
    actions: &'a [TextAction],
    /// Show where a link leads when its label does not.
    urls: bool,
    writer: Writer,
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
    /// Per-table layout requests in document order.
    column_widths: &'a [Option<u16>],
    /// Leave an empty row before the next block.
    gap: bool,
}

struct Code<'a> {
    language: String,
    runs: Vec<Run<'a>>,
}

type Part = (String, TextStyle);

pub(super) fn rows(text: &str, width: usize, actions: &[TextAction]) -> Vec<TextRow> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let events = Parser::new_ext(text, options).into_offset_iter();
    let events = events.map(|(event, range)| {
        // Inline code includes its backticks in the parser range.
        let range = if let Event::Code(code) = &event
            && let Some(offset) = text[range.clone()].find(code.as_ref())
        {
            let start = range.start + offset;
            start..start + code.len()
        } else {
            range
        };
        (event, range)
    });
    let rows = layout(events, width, actions, true, &[]);
    if rows.is_empty() {
        return vec![TextRow::plain(1, String::new())];
    }
    rows
}

pub(super) fn layout<'a>(
    events: impl IntoIterator<Item = (Event<'a>, Range<usize>)>,
    width: usize,
    actions: &'a [TextAction],
    urls: bool,
    column_widths: &'a [Option<u16>],
) -> Vec<TextRow> {
    let mut renderer = Renderer {
        actions,
        column_widths,
        urls,
        width,
        ..Default::default()
    };
    for (event, range) in events {
        renderer.event(event, range);
    }
    renderer.writer.rows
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
    fn event(&mut self, event: Event<'a>, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range),
            Event::Text(text) => {
                let style = self.style();
                let run = Run {
                    text: text.into(),
                    source: range,
                    style,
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
                self.runs.push(Run {
                    text: text.into(),
                    source: range,
                    style,
                });
            }
            // Prose often has generics such as Vec<T>, which look like tags.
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
                });
            }
            // Agents break lines on purpose.
            Event::SoftBreak | Event::HardBreak => self.runs.push(Run {
                text: "\n".into(),
                source: range,
                style: TextStyle::default(),
            }),
            Event::Rule => {
                self.separate();
                let (_, rest) = self.prefixes();
                let line = "─".repeat(self.width.saturating_sub(cells(&rest)));
                self.push(range.start, &rest, [(line.as_str(), MUTED)], None);
                self.gap = true;
            }
            // The box takes the place of the bullet.
            Event::TaskListMarker(done) => {
                if let Some(Container::Item { marker, width }) = self.containers.last_mut() {
                    *marker = Some(if done { "☑ " } else { "☐ " }.into());
                    *width = 2;
                }
            }
            // Disabled extensions.
            _ => {}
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
                // An empty item still shows its marker.
                if let Some(Container::Item {
                    marker: Some(_), ..
                }) = self.containers.last()
                {
                    let (first, _) = self.prefixes();
                    self.push(range.start, &first, [], None);
                }
                self.containers.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.runs);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    let minimum = self.column_widths.split_off_first().copied().flatten();
                    self.draw_table(table, range.start, minimum);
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
                if !self.urls {
                    return;
                }
                let label: String = self.runs[first..].iter().map(|r| &*r.text).collect();
                // Local references already say where they point.
                if url.starts_with("http") && !url.ends_with(&label) {
                    // Empty source ranges keep the added punctuation out of click targets.
                    let at = range.end - 1;
                    self.runs.extend([
                        Run {
                            text: " (".into(),
                            source: at..at,
                            style: MUTED,
                        },
                        Run {
                            text: url.into(),
                            source: at..range.end,
                            style: MUTED,
                        },
                        Run {
                            text: ")".into(),
                            source: at..at,
                            style: MUTED,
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
        let indent = self.containers.iter().map(width).sum::<usize>();
        // Deep nesting in a narrow window must leave room for the text.
        if indent + 8 > self.width { 0 } else { indent }
    }

    fn push<'b>(
        &mut self,
        source: usize,
        prefix: &'b [Part],
        parts: impl IntoIterator<Item = (&'b str, TextStyle)>,
        background: Option<&'static str>,
    ) {
        let prefix = prefix.iter().map(|(text, style)| (text.as_str(), *style));
        self.writer.push(source, prefix.chain(parts), background);
    }

    fn separate(&mut self) {
        if std::mem::take(&mut self.gap) && !self.writer.rows.is_empty() {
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
            self.writer.push(0, bars, None);
            self.writer.rows.last_mut().unwrap().inset = inset;
        }
    }

    fn flush(&mut self, source: usize) {
        let mut runs = std::mem::take(&mut self.runs);
        // An HTML block ends with its line break.
        while runs.last().is_some_and(|run| run.text.trim().is_empty()) {
            runs.pop();
        }
        if !runs.is_empty() {
            self.block(&runs, source, None);
        }
    }

    fn block(&mut self, runs: &[Run], source: usize, code: Option<&str>) {
        let (first, rest) = self.prefixes();
        let mut glyphs = glyphs(runs);
        let is_diff = matches!(code, Some("diff" | "patch"));
        if let Some(language) = code
            && !is_diff
        {
            super::syntax::highlight(&mut glyphs, language);
        }
        // Code has a margin on both sides of its background.
        let margin = usize::from(code.is_some());
        let room = self.width.saturating_sub(cells(&rest) + 2 * margin).max(1);
        let mut diff = None;
        for (index, range) in wrap(&glyphs, room, code.is_none()).into_iter().enumerate() {
            let at = glyphs.get(range.start).map_or(source, |g| g.source);
            // A wrapped line keeps the color of its first row.
            if is_diff && (range.start == 0 || glyphs[range.start - 1].text == "\n") {
                let sign = glyphs.get(range.start).map(|g| g.text);
                diff = match sign {
                    Some("+") => Some("diff.added"),
                    Some("-") => Some("diff.removed"),
                    _ => None,
                };
            }
            let join = joined(&glyphs, range.start);
            let line = &glyphs[range];
            let prefix = if index == 0 { &first } else { &rest };
            let padding = [(" ", TextStyle::default())].into_iter().take(margin);
            self.push(
                at,
                prefix,
                padding.chain(line.iter().map(|g| (g.text, g.style))),
                code.map(|_| diff.unwrap_or("code")),
            );
            let row = self.writer.rows.last_mut().unwrap();
            row.tabs = tabs(line, cells(prefix) + margin);
            // Copied prose keeps its list markers. Code has to run as it is.
            row.inset = if join.is_some() || code.is_some() {
                cells(prefix) + margin
            } else {
                quoted(prefix)
            };
            row.heading = self.heading.map(|level| level as u8);
            row.join = join;
            row.map_actions(self.actions, line, cells(prefix) + margin);
        }
    }

    fn code_block(&mut self, mut code: Code<'a>, source: usize) {
        // The line break before the closing fence is not part of the code.
        if let Some(last) = code.runs.last_mut() {
            let text = last.text.strip_suffix('\n').unwrap_or(&last.text);
            let end = text.strip_suffix('\r').unwrap_or(text).len();
            last.source.end -= (last.text.len() - end).min(last.source.len());
            last.text = last.text[..end].to_owned().into();
        }
        self.block(&code.runs, source, Some(&code.language));
    }

    fn table_widths(rows: &[Vec<Vec<Glyph>>], columns: usize, room: usize) -> Option<Vec<usize>> {
        let size = |glyphs: &[Glyph]| glyphs.iter().map(|g| g.cells).sum::<usize>();
        // What each column takes on one line, and its longest word.
        let (mut widths, mut words) = (vec![1; columns], vec![1; columns]);
        for row in rows {
            for (column, cell) in row.iter().enumerate() {
                for line in cell.split(|g| g.text == "\n") {
                    widths[column] = widths[column].max(size(line));
                    for word in line.split(|g| g.text == " ") {
                        words[column] = words[column].max(size(word).min(WORD));
                    }
                }
            }
        }
        if words.iter().sum::<usize>() > room {
            return None;
        }
        // Find the shortest table that fits. A column that wraps into that many
        // lines needs this much room, and never less than its longest word.
        let floors = |height: usize| {
            let column = |(width, word): (&usize, &usize)| width.div_ceil(height).max(*word);
            widths.iter().zip(&words).map(column).collect::<Vec<_>>()
        };
        let (mut low, mut high) = (1, widths.iter().copied().max().unwrap_or(1));
        while low < high {
            let middle = (low + high) / 2;
            if floors(middle).iter().sum::<usize>() > room {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let floors = floors(low);
        // The room left over goes first to the columns closest to one line.
        let mut spare = room - floors.iter().sum::<usize>();
        let mut order: Vec<_> = (0..columns).collect();
        order.sort_by_key(|column| widths[*column] - floors[*column]);
        for column in order {
            let extra = spare.min(widths[column] - floors[column]);
            widths[column] = floors[column] + extra;
            spare -= extra;
        }
        Some(widths)
    }

    fn draw_table(&mut self, table: Table, source: usize, minimum: Option<u16>) {
        let mut rows: Vec<Vec<Vec<Glyph>>> = Vec::new();
        for row in &table.rows {
            rows.push(row.iter().map(|cell| glyphs(cell)).collect());
        }
        for glyph in (rows.iter_mut().take(table.header.into()).flatten()).flatten() {
            glyph.style.bold = true;
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let size = |glyphs: &[Glyph]| glyphs.iter().map(|g| g.cells).sum::<usize>();
        // Every cell has a border and a space on each side.
        let room = self.width.saturating_sub(self.indent() + 3 * columns + 1);
        let widths = if let Some(minimum) = minimum {
            let width = room / columns;
            if width < usize::from(minimum.max(1)) {
                return self.records(&table, source);
            }
            (0..columns)
                .map(|i| width + usize::from(i < room % columns))
                .collect()
        } else if let Some(widths) = Self::table_widths(&rows, columns, room) {
            widths
        } else {
            return self.records(&table, source);
        };
        let (first, rest) = self.prefixes();
        let lines: Vec<Vec<_>> = rows
            .iter()
            .map(|row| {
                let cells = row.iter().zip(&widths);
                cells
                    .map(|(cell, width)| wrap(cell, *width, true))
                    .collect()
            })
            .collect();
        // Rows of several lines need a rule to stay apart.
        let tall = minimum.is_some() || lines.iter().flatten().any(|cell| cell.len() > 1);
        let rule = |left: &str, middle: &str, right: &str| {
            let line: Vec<_> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
            format!("{left}{}{right}", line.join(middle))
        };
        // Copying a selection takes the text of the cells and leaves the box.
        let indent = self::cells(&rest);
        let mut start = indent + 2;
        let columns: Vec<_> = (widths.iter())
            .map(|width| {
                let column = start..start + width;
                start += width + 3;
                column
            })
            .collect();
        let border = |renderer: &mut Self, prefix: &[Part], line: String, row: usize| {
            renderer.push(source, prefix, [(line.as_str(), MUTED)], None);
            renderer.writer.rows.last_mut().unwrap().cells = Some(Cells {
                row,
                columns: Vec::new(),
            });
        };
        border(self, &first, rule("┌", "┬", "┐"), 0);
        for (index, (row, wrapped)) in rows.iter().zip(&lines).enumerate() {
            let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
            for line in 0..height {
                let mut parts: Vec<(String, TextStyle)> = vec![("│ ".into(), MUTED)];
                let mut at = None;
                let mut targets = Vec::new();
                for (column, width) in widths.iter().enumerate() {
                    let range = wrapped.get(column).and_then(|c| c.get(line)).cloned();
                    let text = range.map_or(&[][..], |range| &row[column][range]);
                    at = at.or(text.first().map(|g| g.source));
                    let space = width.saturating_sub(size(text));
                    let left = match table.alignments.get(column) {
                        Some(Alignment::Right) => space,
                        Some(Alignment::Center) => space / 2,
                        _ => 0,
                    };
                    if !self.actions.is_empty() {
                        targets.push((columns[column].start + left, text));
                    }
                    parts.push((" ".repeat(left), TextStyle::default()));
                    parts.extend(text.iter().map(|g| (g.text.to_owned(), g.style)));
                    parts.push((" ".repeat(space - left), TextStyle::default()));
                    let border = if column + 1 < widths.len() {
                        " │ "
                    } else {
                        " │"
                    };
                    parts.push((border.into(), MUTED));
                }
                let parts = parts.iter().map(|(text, style)| (text.as_str(), *style));
                self.push(at.unwrap_or(source), &rest, parts, None);
                let drawn = self.writer.rows.last_mut().unwrap();
                for (offset, text) in targets {
                    drawn.map_actions(self.actions, text, offset);
                }
                drawn.cells = Some(Cells {
                    row: index,
                    columns: columns.clone(),
                });
            }
            if index + 1 < rows.len() && (tall || (index == 0 && table.header)) {
                border(self, &rest, rule("├", "┼", "┤"), index);
            }
        }
        border(self, &rest, rule("└", "┴", "┘"), rows.len() - 1);
    }

    /// List the cells of each row under the name of their column.
    fn records(&mut self, table: &Table, source: usize) {
        // Repeated labels are synthetic and cannot carry an image target.
        let (labels, body) = match table.rows.split_first() {
            Some((labels, body)) if table.header && !table.header_image && !body.is_empty() => {
                (&labels[..], body)
            }
            _ => (&[][..], &table.rows[..]),
        };
        let mut at = source;
        for (index, row) in body.iter().enumerate() {
            if index > 0 {
                let (_, rest) = self.prefixes();
                let line = "─".repeat(self.width.saturating_sub(cells(&rest)));
                self.push(at, &rest, [(line.as_str(), MUTED)], None);
            }
            for (column, cell) in row.iter().enumerate() {
                at = cell.first().map_or(at, |run| run.source.start);
                // The name has no place of its own in the source of this row.
                let label = labels.get(column).into_iter().flatten().map(|run| Run {
                    text: run.text.replace('\n', " ").into(),
                    source: at..at,
                    style: TextStyle {
                        bold: true,
                        ..run.style
                    },
                });
                let mut runs: Vec<Run> = label.collect();
                if !runs.is_empty() {
                    let text = if cell.is_empty() { ":" } else { ": " };
                    runs.push(Run {
                        text: text.into(),
                        source: at..at,
                        style: MUTED,
                    });
                }
                runs.extend(cell.iter().cloned());
                if !runs.is_empty() {
                    self.block(&runs, at, None);
                }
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
        TextFormat,
        tests::{ordered, texts},
    };
    use super::*;

    fn render(text: &str, width: usize) -> Vec<TextRow> {
        let rows = TextFormat::Markdown.rows(text, width);
        ordered(&rows);
        rows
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
        // A table without room for its columns keeps its targets too.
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
        // A selection reads the cells of a row, on however many lines.
        let cells = |row: usize| rows[row].cells.clone().unwrap();
        let columns = vec![2..10, 13..18];
        assert_eq!((cells(0).row, cells(2).row, cells(5).row), (0, 0, 1));
        assert!(
            [0, 2, 5, 7]
                .iter()
                .all(|row| cells(*row).columns.is_empty())
        );
        assert_eq!(
            cells(3),
            Cells {
                row: 1,
                columns: columns.clone()
            }
        );
        assert_eq!(
            cells(4),
            Cells {
                row: 1,
                columns: columns.clone()
            }
        );
        assert_eq!(cells(6), Cells { row: 2, columns });
        // A header alone, as it arrives, and a list marker before the box.
        assert_eq!(
            texts(&render("- | a | b |\n  |:-:|---|", 20)),
            ["• ┌───┬───┐", "  │ a │ b │", "  └───┴───┘"]
        );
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
        // Only a word longer than a column should have breaks.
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
        assert!(rows.iter().all(|row| row.cells.is_none()));
        // Without names or rows to put under them, the cells stand alone.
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
        // Deeply nested input neither overflows nor loses its text.
        let deep = format!("{}end", "> ".repeat(500));
        assert!(render(&deep, 20).iter().any(|r| r.text.contains("end")));
    }
}
