//! HTML fragments for plugin views. A fragment becomes the same blocks as
//! Markdown, so both look alike. Nothing loads resources or executes scripts.
use std::{collections::BTreeMap, ops::Range};

use html5ever::{ParseOpts, parse_document, tendril::TendrilSink, tree_builder::TreeBuilderOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Tag, TagEnd,
};

use super::{TextAction, TextRow, markdown};

/// Enough for any real table. Empty cells cost memory.
const MAX_SPAN: usize = 32;
/// Deeper quotes and lists cannot be told apart, and every row repeats them.
const MAX_DEPTH: usize = 64;

pub struct HtmlRows {
    pub rows: Vec<TextRow>,
    /// Image sources on each rendered row. The caller decides which to load.
    pub images: BTreeMap<usize, Vec<String>>,
}

/// A fragment without visible content has no rows.
pub fn html_rows(html: &str, width: usize) -> HtmlRows {
    project(html, Some(width))
}

pub fn html_lines(html: &str) -> HtmlRows {
    project(html, None)
}

fn project(html: &str, width: Option<usize>) -> HtmlRows {
    let options = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let dom = parse_document(RcDom::default(), options).one(html);
    let mut reader = Reader::default();
    reader.read(&dom.document);
    let rows = match width {
        Some(width) => markdown::layout(reader.events, width.max(1), &reader.images, None),
        None => markdown::logical_layout(reader.events, &reader.images, None),
    };
    let mut images = BTreeMap::<usize, Vec<String>>::new();
    for (index, row) in rows.iter().enumerate() {
        for image in &row.actions {
            let sources = images.entry(index).or_default();
            if !sources.iter().any(|source| **source == *image.value) {
                sources.push(image.value.to_string());
            }
        }
    }
    HtmlRows { rows, images }
}

/// Untrusted markup can nest deeper than the call stack, so the pending work is
/// a list instead of recursion.
enum Step {
    Node(Handle),
    Row { row: Handle, header: bool },
    StartCell,
    EndCell { span: usize },
    End(TagEnd),
}

#[derive(Default)]
struct Reader {
    events: Vec<(Event<'static>, Range<usize>)>,
    images: Vec<TextAction>,
    /// Visible bytes so far. They stand in for a position in the source.
    at: usize,
    /// The current block has text.
    inline: bool,
    /// The next space would start a line or follow another one.
    blank: bool,
    /// The event that ends in a space, which a line break removes.
    space: Option<usize>,
    /// Open quotes, lists and items.
    depth: usize,
    /// A list item without content. A checkbox replaces its marker.
    item: bool,
    /// Cells hold lines of text, so the blocks inside them become lines.
    cell: bool,
    /// What the next text of a cell starts with.
    newline: bool,
    marker: &'static str,
}

impl Reader {
    fn read(&mut self, document: &Handle) {
        let mut steps = vec![Step::Node(document.clone())];
        self.blank = true;
        while let Some(step) = steps.pop() {
            match step {
                Step::Node(node) => self.node(&node, &mut steps),
                Step::Row { row, header } => self.row(&row, header, &mut steps),
                Step::StartCell => {
                    self.cell = true;
                    self.push(Event::Start(Tag::TableCell));
                }
                Step::EndCell { span } => {
                    self.trim();
                    (self.cell, self.newline, self.inline) = (false, false, false);
                    self.marker = "";
                    for _ in 0..span {
                        self.push(Event::End(TagEnd::TableCell));
                    }
                }
                Step::End(tag) => self.end(tag),
            }
        }
        self.close();
    }

    fn node(&mut self, node: &Handle, steps: &mut Vec<Step>) {
        if let NodeData::Text { contents } = &node.data {
            return self.text(&contents.borrow());
        }
        let name = element(node);
        match name {
            "head" | "script" | "style" | "svg" | "template" => return,
            "p" if has_class(node, "markdown-alert-title") => return,
            "br" if self.inline => {
                self.trim();
                return self.push(Event::HardBreak);
            }
            "hr" => {
                self.close();
                if !self.cell {
                    self.push(Event::Rule);
                }
                return;
            }
            "img" => return self.image(node),
            "input" => return self.checkbox(node),
            "pre" => return self.preformatted(node),
            "code" | "kbd" | "samp" | "tt" => return self.code(&content(node).replace('\n', " ")),
            "table" if !self.cell => return self.table(node, steps),
            "a" => {
                if let Some(url) = attribute(node, "href") {
                    self.open(steps, link(url));
                }
            }
            "em" | "i" | "cite" => self.open(steps, Tag::Emphasis),
            "strong" | "b" => self.open(steps, Tag::Strong),
            "del" | "s" | "strike" => self.open(steps, Tag::Strikethrough),
            "td" | "th" => self.text(" "),
            _ => {
                if let Some(tag) = block(node, name) {
                    self.block(steps, tag);
                    if matches!(name, "summary" | "dt") {
                        self.open(steps, Tag::Strong);
                    }
                }
            }
        }
        steps.extend(node.children.borrow().iter().rev().cloned().map(Step::Node));
    }

    fn open(&mut self, steps: &mut Vec<Step>, tag: Tag<'static>) {
        steps.push(Step::End(tag.to_end()));
        self.push(Event::Start(tag));
    }

    fn block(&mut self, steps: &mut Vec<Step>, mut tag: Tag<'static>) {
        if self.cell {
            self.close();
            steps.push(Step::End(TagEnd::Paragraph));
            match tag {
                Tag::Item => self.marker = "• ",
                Tag::Heading { .. } => self.open(steps, Tag::Strong),
                _ => {}
            }
            return;
        }
        if matches!(tag, Tag::BlockQuote(_) | Tag::List(_) | Tag::Item) {
            if self.depth == MAX_DEPTH {
                tag = Tag::Paragraph;
            } else {
                self.depth += 1;
            }
        }
        if matches!(tag, Tag::BlockQuote(_) | Tag::List(_)) {
            self.trim();
            self.inline = false;
        } else {
            self.close();
        }
        self.item = tag == Tag::Item || (self.item && tag == Tag::Paragraph);
        self.open(steps, tag);
    }

    fn end(&mut self, tag: TagEnd) {
        use TagEnd::*;
        if matches!(tag, Strong | Emphasis | Strikethrough | Link) {
            return self.push(Event::End(tag));
        }
        if self.cell {
            return self.close();
        }
        if matches!(tag, BlockQuote(_) | List(_) | Item) {
            self.depth -= 1;
        }
        if matches!(tag, List(_) | Table) {
            self.close();
        } else {
            self.trim();
            (self.inline, self.item) = (false, false);
        }
        self.push(Event::End(tag));
    }

    fn table(&mut self, table: &Handle, steps: &mut Vec<Step>) {
        self.close();
        let mut rows = vec![];
        for child in table.children.borrow().iter() {
            match element(child) {
                "caption" => {
                    self.text(&content(child));
                    self.close();
                }
                name @ ("thead" | "tbody" | "tfoot") => {
                    let children = child.children.borrow();
                    let found = children.iter().filter(|row| !cells(row).is_empty());
                    rows.extend(found.map(|row| (row.clone(), name == "thead")));
                }
                _ => {}
            }
        }
        let Some((first, head)) = rows.first() else {
            return;
        };
        let first = cells(first);
        let header = *head || first.iter().all(|cell| element(cell) == "th");
        let alignments = first
            .iter()
            .flat_map(|cell| std::iter::repeat_n(alignment(cell), span(cell)));
        self.open(steps, Tag::Table(alignments.collect()));
        for (index, (row, _)) in rows.into_iter().enumerate().rev() {
            let header = header && index == 0;
            steps.push(Step::Row { row, header });
        }
    }

    fn row(&mut self, row: &Handle, header: bool, steps: &mut Vec<Step>) {
        self.push(Event::Start(match header {
            true => Tag::TableHead,
            false => Tag::TableRow,
        }));
        for cell in cells(row).iter().rev() {
            steps.push(Step::EndCell { span: span(cell) });
            steps.extend(cell.children.borrow().iter().rev().cloned().map(Step::Node));
            steps.push(Step::StartCell);
        }
    }

    fn image(&mut self, node: &Handle) {
        let alt = attribute(node, "alt").unwrap_or_default();
        let mut alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
        if alt.is_empty() {
            alt = "Image".into();
        }
        let source = attribute(node, "src").unwrap_or_default();
        self.start();
        if !source.is_empty() {
            self.images.push(TextAction {
                range: self.at..self.at + alt.len(),
                value: source.as_str().into(),
                underline: false,
            });
        }
        self.push(Event::Start(Tag::Image {
            link_type: LinkType::Inline,
            dest_url: source.into(),
            title: "".into(),
            id: "".into(),
        }));
        self.visible(alt, Event::Text);
        self.push(Event::End(TagEnd::Image));
    }

    fn checkbox(&mut self, node: &Handle) {
        if attribute(node, "type").as_deref() != Some("checkbox") {
            return;
        }
        let done = attribute(node, "checked").is_some();
        let marker = if done { "☑ " } else { "☐ " };
        if self.item {
            self.item = false;
            self.push(Event::TaskListMarker(done));
        } else if !self.marker.is_empty() {
            self.marker = marker;
        } else {
            self.text(marker);
        }
    }

    fn code(&mut self, code: &str) {
        if !code.is_empty() {
            self.start();
            self.visible(code.into(), Event::Code);
        }
    }

    fn preformatted(&mut self, node: &Handle) {
        let text = content(node);
        if self.cell {
            for line in text.lines() {
                self.close();
                self.code(line);
            }
            return self.close();
        }
        self.trim();
        (self.inline, self.item) = (false, false);
        let kind = CodeBlockKind::Fenced(language(node).unwrap_or_default().into());
        self.push(Event::Start(Tag::CodeBlock(kind)));
        self.visible(text, Event::Text);
        self.push(Event::End(TagEnd::CodeBlock));
        self.blank = true;
    }

    /// Collapse white space like a browser.
    fn text(&mut self, text: &str) {
        let (mut out, mut blank) = (String::new(), self.blank);
        for char in text.chars() {
            let space = char.is_ascii_whitespace();
            if !space {
                out.push(char);
            } else if !blank {
                out.push(' ');
            }
            blank = space;
        }
        if out.is_empty() {
            return;
        }
        self.start();
        let space = out.ends_with(' ').then_some(self.events.len());
        self.visible(out, Event::Text);
        (self.space, self.blank) = (space, space.is_some());
    }

    fn start(&mut self) {
        if self.cell {
            if std::mem::take(&mut self.newline) {
                self.push(Event::HardBreak);
            }
            let marker = std::mem::take(&mut self.marker);
            if !marker.is_empty() {
                self.visible(marker.into(), Event::Text);
            }
        } else if !self.inline {
            self.push(Event::Start(Tag::Paragraph));
        }
        (self.inline, self.item) = (true, false);
    }

    /// End the text of the current block.
    fn close(&mut self) {
        self.trim();
        if self.cell {
            self.newline = self.inline;
        } else if std::mem::take(&mut self.inline) {
            self.push(Event::End(TagEnd::Paragraph));
        }
    }

    fn trim(&mut self) {
        self.blank = true;
        if let Some(index) = self.space.take()
            && let (Event::Text(text), range) = &mut self.events[index]
        {
            *text = text[..text.len() - 1].to_owned().into();
            range.end -= 1;
        }
    }

    fn visible(&mut self, text: String, event: fn(CowStr<'static>) -> Event<'static>) {
        let start = self.at;
        self.at += text.len();
        self.events.push((event(text.into()), start..self.at));
        (self.space, self.blank) = (None, false);
    }

    fn push(&mut self, event: Event<'static>) {
        self.events.push((event, self.at..self.at));
    }
}

/// The block an element starts. Unknown elements flow with the text.
fn block(node: &Handle, name: &str) -> Option<Tag<'static>> {
    let level = match name {
        "h1" => HeadingLevel::H1,
        "h2" => HeadingLevel::H2,
        "h3" => HeadingLevel::H3,
        "h4" => HeadingLevel::H4,
        "h5" => HeadingLevel::H5,
        "h6" => HeadingLevel::H6,
        "ul" => return Some(Tag::List(None)),
        "ol" => {
            let first = attribute(node, "start").and_then(|n| n.trim().parse::<u32>().ok());
            return Some(Tag::List(Some(first.unwrap_or(1).into())));
        }
        "li" => return Some(Tag::Item),
        "blockquote" => return Some(Tag::BlockQuote(None)),
        "div" => {
            let kinds = [
                ("markdown-alert-note", BlockQuoteKind::Note),
                ("markdown-alert-tip", BlockQuoteKind::Tip),
                ("markdown-alert-important", BlockQuoteKind::Important),
                ("markdown-alert-warning", BlockQuoteKind::Warning),
                ("markdown-alert-caution", BlockQuoteKind::Caution),
            ];
            let kind = kinds.into_iter().find(|(class, _)| has_class(node, class));
            return Some(kind.map_or(Tag::Paragraph, |(_, kind)| Tag::BlockQuote(Some(kind))));
        }
        "address" | "article" | "aside" | "center" | "dd" | "details" | "dl" | "dt"
        | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "header" | "main" | "nav"
        | "p" | "section" | "summary" | "table" | "tr" => return Some(Tag::Paragraph),
        _ => return None,
    };
    Some(Tag::Heading {
        level,
        id: None,
        classes: vec![],
        attrs: vec![],
    })
}

fn link(url: String) -> Tag<'static> {
    Tag::Link {
        link_type: LinkType::Inline,
        dest_url: url.into(),
        title: "".into(),
        id: "".into(),
    }
}

fn element(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn attribute(node: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    let attrs = attrs.borrow();
    let attr = attrs.iter().find(|attr| &*attr.name.local == name)?;
    Some(attr.value.to_string())
}

fn has_class(node: &Handle, class: &str) -> bool {
    attribute(node, "class").is_some_and(|names| names.split_whitespace().any(|n| n == class))
}

/// Highlighters name the language on the block, on its code or on a wrapper.
fn language(pre: &Handle) -> Option<String> {
    if let Some(language) = attribute(pre, "lang") {
        return Some(language);
    }
    let parent = pre.parent.take();
    pre.parent.set(parent.clone());
    let parent = parent.and_then(|parent| parent.upgrade());
    let mut nodes = vec![pre.clone()];
    nodes.extend(pre.children.borrow().iter().cloned());
    nodes.extend(parent);
    nodes.iter().find_map(|node| {
        let class = attribute(node, "class")?;
        class.split_whitespace().find_map(|name| {
            if let Some(language) = name.strip_prefix("language-") {
                return Some(language.to_owned());
            }
            let scope = name.strip_prefix("highlight-source-");
            let scope = scope.or_else(|| name.strip_prefix("highlight-text-"))?;
            scope.split('-').next().map(str::to_owned)
        })
    })
}

fn cells(row: &Handle) -> Vec<Handle> {
    let children = row.children.borrow();
    let cells = children
        .iter()
        .filter(|n| matches!(element(n), "td" | "th"));
    cells.cloned().collect()
}

fn span(cell: &Handle) -> usize {
    let span = attribute(cell, "colspan").and_then(|n| n.trim().parse().ok());
    span.unwrap_or(1).clamp(1, MAX_SPAN)
}

fn alignment(cell: &Handle) -> Alignment {
    let style = attribute(cell, "style").unwrap_or_default();
    let align = attribute(cell, "align").unwrap_or_default();
    match style
        .split_once("text-align:")
        .map_or(&*align, |(_, v)| v.trim_start())
    {
        value if value.starts_with("right") => Alignment::Right,
        value if value.starts_with("center") => Alignment::Center,
        _ => Alignment::None,
    }
}

/// The text of an element, with its white space.
fn content(node: &Handle) -> String {
    let mut text = String::new();
    let mut nodes = vec![node.clone()];
    while let Some(node) = nodes.pop() {
        if let NodeData::Text { contents } = &node.data {
            text.push_str(&contents.borrow());
        } else if element(&node) == "br" {
            text.push('\n');
        }
        nodes.extend(node.children.borrow().iter().rev().cloned());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ordered, texts};
    use super::*;
    use crate::TextFormat;
    use unicode_width::UnicodeWidthStr;

    fn render(html: &str, width: usize) -> HtmlRows {
        let html = html_rows(html, width);
        ordered(&html.rows);
        html
    }

    #[test]
    fn logical_html_preserves_image_positions_and_code_without_margins() {
        let html =
            html_lines(r#"<p>Before <img src="a.png" alt="after"></p><pre>foo&#9;bar</pre>"#);
        assert_eq!(html.rows[0].text, "Before after");
        assert_eq!(html.images[&0], ["a.png"]);
        assert_eq!(html.rows.last().unwrap().text, "foo\tbar");
    }

    #[test]
    fn html_keeps_nested_styles_and_ignores_invisible_content() {
        let html = render(
            r#"<style>hidden</style><p><strong><em>A &amp; B</em></strong> <a href="https://example.org">Docs</a><br><code>&lt;T&gt;</code> <img src="badge.svg" alt="P1"></p><!--metadata--><script>hidden()</script><svg><title>hidden</title></svg>"#,
            48,
        );
        assert_eq!(texts(&html.rows), ["A & B Docs", "<T> P1"]);
        assert_eq!(html.images[&1], ["badge.svg"]);
        let spans: Vec<_> = html.rows.iter().flat_map(TextRow::spans).collect();
        let find = |text: &str| spans.iter().find(|(s, _)| *s == text).unwrap().1;
        assert!(find("A & B").bold && find("A & B").italic);
        assert_eq!(find("Docs").tone, "markdown.link");
        assert_eq!(find("<T>").tone, "markdown.code");
        assert!(render("<!-- template -->\n<p> </p>", 48).rows.is_empty());
    }

    #[test]
    fn html_looks_like_the_same_markdown() {
        let markdown = "## Plan\n\nSome *text* and `code`\n\n- one\n  - two\n    1. three\n    2. four\n- [x] done\n- [ ] next\n\n> [!NOTE]\n> Careful\n\n> quote\n>\n> - item\n\n```rust\nfn a() {\n\n}\n```\n\n---\n\n| A | B |\n|---|--:|\n| x `y` | 10 |\n\nend";
        let html = r#"<h2>Plan</h2>
<p>Some <em>text</em>
  and <code>code</code> </p>
<ul><li>one <ul> <li>two
<ol><li>three</li> <li>four</li></ol></li></ul></li>
<li><input type="checkbox" checked=""> done</li><li><input type="checkbox"> next</li></ul>
<div class="markdown-alert markdown-alert-note"><p class="markdown-alert-title"><svg></svg>Note</p><p>Careful</p></div>
<blockquote><p>quote</p><ul><li>item</li></ul></blockquote>
<div class="highlight highlight-source-rust"><pre><span>fn</span> a() {

}</pre></div><hr>
<table><thead><tr><th>A</th><th align="right">B</th></tr></thead>
<tbody><tr><td>x <code>y</code></td><td>10</td></tr></tbody></table>end"#;
        for width in [7, 12, 30, 80] {
            let left = render(html, width).rows;
            let right = TextFormat::Markdown.rows(markdown, width);
            assert_eq!(texts(&left), texts(&right));
            for (left, right) in left.iter().zip(&right) {
                assert!(left.spans().eq(right.spans()), "{}", left.text);
                assert_eq!(left.background, right.background);
                assert_eq!(left.heading, right.heading);
            }
        }
    }

    #[test]
    fn blocks_without_paragraphs_keep_their_structure() {
        let html = "intro<div>a<div>b</div>c</div><ul><li><p>one</p></li><li><p><input type=checkbox> two</p></li></ul><ol start=9><li>nine<pre>x</pre></li></ol><details><summary>More</summary>text</details>";
        assert_eq!(
            texts(&render(html, 20).rows),
            [
                "intro", "", "a", "", "b", "", "c", "", "• one", "", "☐ two", "", "9. nine",
                "    x", "", "More", "", "text"
            ]
        );
    }

    #[test]
    fn cells_flatten_their_blocks_and_report_their_images() {
        let html = r#"<table><tr><td>a</td><td><p>one</p><ul><li>two</li><li><input type="checkbox" checked>three</li></ul><pre>x
y</pre></td></tr><tr><td colspan="2"><img src="a.png"></td></tr></table>"#;
        let html = render(html, 40);
        assert_eq!(
            texts(&html.rows),
            [
                "┌───────┬─────────┐",
                "│ a     │ one     │",
                "│       │ • two   │",
                "│       │ ☑ three │",
                "│       │ x       │",
                "│       │ y       │",
                "├───────┼─────────┤",
                "│ Image │         │",
                "└───────┴─────────┘",
            ]
        );
        assert_eq!(html.images[&7], ["a.png"]);
    }

    #[test]
    fn table_images_use_the_same_column_widths_as_their_labels() {
        let grid = "<table><tr><th>Before</th><th>After</th></tr><tr><td>old</td><td>new layout with notes</td></tr></table>";
        let pictures = grid.replace(">old<", "><img src='a' alt='old'><").replace(
            ">new layout with notes<",
            "><img src='b' alt='new layout with notes'><",
        );
        for width in [20, 28, 46, 80] {
            let table = render(&pictures, width);
            assert_eq!(texts(&table.rows), texts(&render(grid, width).rows));
            let first = &table.rows[3];
            let columns = &first.cells.as_ref().unwrap().columns;
            assert_eq!(columns.len(), 2);
            assert_eq!(first.actions[0].range.start, columns[0].start);
            assert_eq!(first.actions[1].range.start, columns[1].start);
        }
    }

    #[test]
    fn cells_have_no_place_in_the_markup() {
        let html = "<table><tr><th>a</th><th>b</th></tr><tr><td>one</td><td>two</td></tr></table>";
        for width in [6, 40] {
            let rows = render(html, width).rows;
            assert!(rows.iter().any(|row| row.text.contains("one")));
            for row in &rows {
                assert!((0..width).all(|column| row.cell_at_column(column).is_none()));
            }
        }
    }

    #[test]
    fn records_keep_a_header_image_once() {
        let html = r#"<table><tr><th><img src="icon" alt="key"></th></tr>
            <tr><td>one</td></tr><tr><td>two</td></tr></table>"#;
        let result = render(html, 6);
        assert_eq!(result.images[&0], ["icon"]);
        assert_eq!(
            texts(&result.rows),
            ["key", "──────", "one", "──────", "two"]
        );
    }

    #[test]
    fn untrusted_markup_renders_at_any_width() {
        let open = "<div><blockquote><ul><li><b>".repeat(400);
        let table = format!(
            "<table><tr><td>{}</td><td colspan=99999999>b</td></tr></table>",
            "<table><tr><td>a".repeat(50)
        );
        let broken = "<table>x<tr></tr></table><li>y</li><td>z</td></p><ol start=99999999999><li></ol><img><pre></pre><a>q";
        for html in [&*open, "", &table, broken, "<p>🍊e\u{301}界\t\u{1b}</p>"] {
            for width in [0, 1, 2, 7, 80] {
                for row in render(html, width).rows {
                    assert!(!row.text.contains(['\u{1b}', '\t']));
                    assert!(width < 80 || row.text.width() <= width, "{}", row.text);
                }
            }
        }
        assert!(
            texts(&render(&format!("{open}deep"), 20).rows)
                .concat()
                .contains("deep")
        );
    }

    #[test]
    fn fenced_code_blocks_in_html_and_markdown_expose_shared_metadata() {
        let github_html = r#"<p>Before</p>
<section class="js-render-needs-enrichment" data-type="mermaid">
  <div class="js-render-enrichment-target">
    <div class="render-plaintext-hidden">
      <pre lang="mermaid" class="notranslate">flowchart LR
  A["Lua"] --&gt; B["Rust"]
</pre>
    </div>
  </div>
  <span class="js-render-enrichment-loader"><svg><circle r="7"/></svg></span>
</section>
<p>After</p>"#;
        let html = html_lines(github_html);
        assert!(html.rows[0].code_block.is_none());
        let blocks: Vec<_> = html
            .rows
            .iter()
            .filter_map(|row| row.code_block.as_ref())
            .collect();
        assert_eq!(blocks.len(), 2);
        assert!(std::sync::Arc::ptr_eq(blocks[0], blocks[1]));
        assert_eq!(&*blocks[0].language, "mermaid");
        assert_eq!(
            &*blocks[0].text,
            "flowchart LR\n  A[\"Lua\"] --> B[\"Rust\"]"
        );
        assert!(html.rows.last().unwrap().code_block.is_none());

        let md = "Intro\n\n```Mermaid\nsequenceDiagram\n  A->>B: hi\n```\n\n```\nplain\n```\n";
        let rows = TextFormat::markdown_lines(md);
        let tagged: Vec<_> = rows
            .iter()
            .filter_map(|row| row.code_block.as_ref())
            .collect();
        assert_eq!(tagged.len(), 2);
        assert!(std::sync::Arc::ptr_eq(tagged[0], tagged[1]));
        assert_eq!(&*tagged[0].language, "mermaid");
        assert_eq!(&*tagged[0].text, "sequenceDiagram\n  A->>B: hi");
        assert!(
            rows.iter()
                .find(|row| row.text.contains("plain"))
                .unwrap()
                .code_block
                .is_none()
        );
    }
}
