//! Markdown for a terminal. Incomplete text renders too, because replies are
//! painted while they arrive. The HTML formatter lays out its blocks here too.
use std::ops::Range;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use super::{
    Glyph, MUTED, Run, TextAction, TextRow, TextStyle, Writer, glyphs, joined, tabs, wrap,
};

const MARKER: TextStyle = TextStyle::tone("accent");
const CODE: TextStyle = TextStyle::tone("markdown.code");
const LINK: TextStyle = TextStyle::tone("markdown.link");

const BAR: &str = "▎ ";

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
    let rows = layout(events, width, actions, true);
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
) -> Vec<TextRow> {
    let mut renderer = Renderer {
        actions,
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
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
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
                    self.draw_table(table, range.start);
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
        // Deep nesting in a narrow window must leave room for the text.
        if cells(&rest) + 8 > self.width {
            return (vec![], vec![]);
        }
        (first, rest)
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

    fn draw_table(&mut self, table: Table, source: usize) {
        let (_, rest) = self.prefixes();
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
        let mut widths = vec![1; columns];
        for row in &rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                for line in cell.split(|g| g.text == "\n") {
                    *width = (*width).max(line.iter().map(|g| g.cells).sum());
                }
            }
        }
        // Shrink the widest columns first, down to something readable.
        let room = self.width.saturating_sub(cells(&rest) + 3 * (columns - 1));
        let mut cap = room;
        while cap > 5 && widths.iter().map(|w| (*w).min(cap)).sum::<usize>() > room {
            cap -= 1;
        }
        for width in &mut widths {
            *width = (*width).min(cap.max(1));
        }
        if widths.iter().sum::<usize>() > room {
            // Too many columns to align. Keep each row together instead.
            for row in &table.rows {
                let mut runs: Vec<Run> = Vec::new();
                for cell in row {
                    if !runs.is_empty() {
                        let at = runs.last().map_or(source, |r| r.source.start);
                        runs.push(Run {
                            text: " │ ".into(),
                            source: at..at,
                            style: MUTED,
                        });
                    }
                    runs.extend(cell.iter().cloned());
                }
                self.block(&runs, source, None);
            }
            return;
        }
        for (index, row) in rows.iter().enumerate() {
            let cells: Vec<_> = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| wrap(cell, *width, true))
                .collect();
            let height = cells.iter().map(Vec::len).max().unwrap_or(1);
            for line in 0..height {
                let mut parts: Vec<(String, TextStyle)> = Vec::new();
                let mut at = None;
                let mut offset = self::cells(&rest);
                let mut targets = Vec::new();
                for (column, width) in widths.iter().enumerate() {
                    if column > 0 {
                        parts.push((" │ ".into(), MUTED));
                    }
                    let range = cells.get(column).and_then(|c| c.get(line)).cloned();
                    let text = range.map_or(&[][..], |range| &row[column][range]);
                    at = at.or(text.first().map(|g| g.source));
                    let space = width.saturating_sub(text.iter().map(|g| g.cells).sum());
                    let left = match table.alignments.get(column) {
                        Some(Alignment::Right) => space,
                        Some(Alignment::Center) => space / 2,
                        _ => 0,
                    };
                    if !self.actions.is_empty() {
                        targets.push((offset + left, text));
                        offset += width + 3;
                    }
                    parts.push((" ".repeat(left), TextStyle::default()));
                    parts.extend(text.iter().map(|g| (g.text.to_owned(), g.style)));
                    if column + 1 < columns {
                        parts.push((" ".repeat(space - left), TextStyle::default()));
                    }
                }
                let parts = parts.iter().map(|(text, style)| (text.as_str(), *style));
                self.push(at.unwrap_or(source), &rest, parts, None);
                let row = self.writer.rows.last_mut().unwrap();
                for (offset, text) in targets {
                    row.map_actions(self.actions, text, offset);
                }
            }
            if index == 0 && table.header {
                let line: Vec<_> = widths.iter().map(|w| "─".repeat(*w)).collect();
                self.push(source, &rest, [(line.join("─┼─").as_str(), MUTED)], None);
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
        let table = super::rows(text, 40, &[action]);
        let row = table.last().unwrap();
        assert_eq!(row.actions.len(), 1);
        assert_eq!(row.actions[0].range, 5..11);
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
    fn tables_align_shrink_and_give_up_gracefully() {
        let text = "| Name | Count |\n|---|--:|\n| a long name | 1 |\n| b | 22 |";
        assert_eq!(
            texts(&render(text, 40)),
            [
                "Name        │ Count",
                "────────────┼──────",
                "a long name │     1",
                "b           │    22",
            ]
        );
        assert_eq!(
            texts(&render(text, 14)),
            [
                "Name   │ Count",
                "───────┼──────",
                "a long │     1",
                "name   │      ",
                "b      │    22",
            ]
        );
        let narrow = render(text, 9);
        assert!(narrow.iter().any(|r| r.text.contains("name")));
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
