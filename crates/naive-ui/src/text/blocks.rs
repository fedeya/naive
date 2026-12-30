//! A Markdown message as top-level blocks. While a reply streams, only the blocks
//! that the new text can still change are parsed again, and a reader lays out the
//! ones it shows.
use std::{collections::HashMap, fmt::Write, ops::Range, sync::Arc};

use pulldown_cmark::{BrokenLink, CowStr, DefaultBrokenLinkCallback, Event, LinkType, Tag};

use super::{
    TextAction, TextRow,
    markdown::{Drawn, block_layout, drawn, events, parse_events, parser},
};

/// The parser stops resolving references after they add this many bytes, or as
/// many as the message has.
const EXPANSION: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Paragraph,
    Heading,
    Code,
    Quote,
    List,
    Table,
    Rule,
    Html,
}

/// A paragraph, a whole list, a whole table or any other block that is not inside
/// another one.
#[derive(Clone, Debug)]
pub struct MarkdownBlock {
    /// Never reused by the same message. A block keeps it while it grows, and also
    /// if it becomes another kind of block at the same place.
    pub id: u64,
    /// Changes whenever the rows of this block can change.
    pub revision: u64,
    pub kind: BlockKind,
    /// Zero-based bytes of the message. Only a list has the indentation of its first
    /// line.
    /// Definitions of links between two blocks belong to neither.
    pub range: Range<usize>,
    /// Where the parser can start to find it, usually at its first line.
    from: usize,
    /// How much of the message the parser needs to find it.
    to: usize,
    /// The same for this block and all the ones above, or `usize::MAX` if one of
    /// them needs lines that have not arrived.
    reach: usize,
    /// How many blocks the parser finds before it from there. A line right below
    /// the definition of a link needs them, because an empty list item is a
    /// paragraph in that place.
    skip: usize,
    drawn: Drawn,
    /// Whether any block above has rows.
    above: Drawn,
    /// The block right above is a heading, which leaves no gap.
    heading: bool,
    /// It can have references, which depend on definitions anywhere in the message.
    brackets: bool,
    /// Unset until the message defines a link.
    links: Option<Links>,
}

/// What changed in the blocks after new text. Apply `removed`, then `inserted` in
/// order and then `updated`. The remaining blocks keep their identity, revision
/// and relative order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockDelta {
    /// How many blocks at the start have the same revision as before.
    pub unchanged: usize,
    /// Ascending indices of existing blocks with a new revision.
    pub updated: Vec<usize>,
    /// Ascending indices of new blocks.
    pub inserted: Vec<usize>,
    /// Identities of the blocks that are gone.
    pub removed: Vec<u64>,
    /// How many blocks were parsed again, even if they did not change.
    pub parsed: usize,
    /// Source bytes of the updated and inserted blocks. Laying them out takes time
    /// in proportion to this, so a reader can choose to keep its previous rows for
    /// a moment.
    pub pending: usize,
}

/// The empty row between two blocks belongs to the one below. Inside a quote, the
/// rows also depend on whether the message has any above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Above {
    Nothing,
    Rows,
    Gap,
}

#[derive(Debug, PartialEq, Eq)]
struct Definition {
    label: String,
    url: String,
    title: String,
    start: usize,
}

type Placed = (Event<'static>, Range<usize>);

struct Found {
    kind: BlockKind,
    range: Range<usize>,
    drawn: Drawn,
}

/// How the references of a block resolve against the whole message.
#[derive(Clone, Debug, Default)]
struct Links {
    found: HashMap<String, Option<Arc<Definition>>>,
    /// At least one reference has a definition.
    linked: bool,
    /// Bytes that its references add.
    expanded: usize,
    /// The block alone does not give the links of the message. It defines one that
    /// an earlier block defines in another way, or the parser may stop resolving
    /// references at another place.
    partial: bool,
    /// Whether the block alone has rows.
    drawn: Drawn,
    /// The block in the whole message, when a block alone can be `partial`.
    events: Option<Arc<[Placed]>>,
}

/// The top-level blocks of one message. Together, their rows are the rows of the
/// whole message, except that an empty message has no blocks and one empty row.
/// Another thread can lay them out while a reader keeps its previous rows.
#[derive(Clone, Debug, Default)]
pub struct MarkdownBlocks {
    text: String,
    blocks: Vec<MarkdownBlock>,
    /// In the order of the source. The first one with a label wins.
    definitions: Vec<Arc<Definition>>,
    /// Blocks with links have their events in the whole message.
    whole: bool,
    next: u64,
}

/// A standalone block retaining reference resolution from its parent message.
/// Positions in rendered cells are relative to the source slice at `base`.
#[derive(PartialEq)]
pub struct ResolvedBlock {
    pub base: usize,
    source: String,
    above: Drawn,
    heading: bool,
    events: Vec<Placed>,
    automatic_links: bool,
    actions: Vec<TextAction>,
}

fn placement(above: &Drawn, heading: bool, width: Option<usize>) -> Above {
    if !above.at(width) {
        Above::Nothing
    } else if heading {
        Above::Rows
    } else {
        Above::Gap
    }
}

impl ResolvedBlock {
    pub fn clear_actions(&mut self) {
        self.automatic_links = false;
        self.actions.clear();
    }

    /// Override link targets with byte ranges from the containing message.
    pub fn set_actions(&mut self, actions: &[TextAction]) {
        let mut combined: Vec<_> = actions
            .iter()
            .filter_map(|a| {
                let start = a.range.start.saturating_sub(self.base);
                let end = a.range.end.saturating_sub(self.base).min(self.source.len());
                (start < end).then(|| TextAction {
                    range: start..end,
                    value: Arc::clone(&a.value),
                    underline: a.underline,
                })
            })
            .collect();
        for action in self.actions.drain(..) {
            if !combined
                .iter()
                .any(|a| a.range.start < action.range.end && a.range.end > action.range.start)
            {
                combined.push(action);
            }
        }
        combined.sort_by_key(|a| a.range.start);
        self.actions = combined;
    }

    pub fn leading_gap(&self, width: Option<usize>) -> bool {
        placement(&self.above, self.heading, width) == Above::Gap
    }

    pub fn lines(&self) -> Vec<TextRow> {
        self.render(None)
    }

    pub fn rows(&self, width: usize) -> Vec<TextRow> {
        self.render(Some(width.max(1)))
    }

    fn render(&self, width: Option<usize>) -> Vec<TextRow> {
        block_layout(
            self.events.iter().cloned(),
            width,
            placement(&self.above, self.heading, width),
            None,
            &self.actions,
            &self.source,
            Default::default(),
        )
    }

    pub fn media_lines(&self, specs: &[super::MarkdownMedia]) -> Vec<TextRow> {
        let media = self.markdown_media(specs);
        block_layout(
            self.events.iter().cloned(),
            None,
            placement(&self.above, self.heading, None),
            None,
            &self.actions,
            &self.source,
            (&media, None),
        )
    }

    /// Specs are sorted by optional end offset, with URL-only defaults first.
    pub fn markdown_media(&self, specs: &[super::MarkdownMedia]) -> Vec<super::MatchedMedia> {
        use pulldown_cmark::TagEnd;
        if specs.is_empty() {
            return vec![];
        }
        let (urls, offsets) = specs.split_at(specs.partition_point(|m| m.offset.is_none()));
        let mut found = vec![];
        let (mut row, mut col, mut cell) = (0, 0, None);
        for (event, range) in &self.events {
            match event {
                Event::Start(Tag::Table(_)) => (row, col) = (0, 0),
                Event::Start(Tag::TableCell) => {
                    cell = self.source.get(range.clone()).map(str::trim)
                }
                Event::End(TagEnd::TableCell) => {
                    col += 1;
                    cell = None;
                }
                Event::End(TagEnd::TableRow | TagEnd::TableHead) => {
                    row += 1;
                    col = 0;
                }
                Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) => {
                    let end = Some(self.base + range.end);
                    let first = offsets.partition_point(|m| m.offset < end);
                    let matches = |m: &&super::MarkdownMedia| {
                        m.url.as_deref().is_none_or(|url| url == dest_url.as_ref())
                    };
                    let spec = offsets[first..]
                        .iter()
                        .take_while(|m| m.offset == end)
                        .find(matches)
                        .or_else(|| urls.iter().find(matches));
                    if let Some(spec) = spec {
                        let pure = matches!(event, Event::Start(Tag::Image { .. }))
                            && (cell.is_none() || cell == self.source.get(range.clone()));
                        let mut spec = spec.clone();
                        if cell.is_none()
                            && self.automatic_links
                            && spec.action.is_none()
                            && !dest_url.is_empty()
                        {
                            spec.action = Some(Arc::from(dest_url.as_ref()));
                        }
                        found.push(super::MatchedMedia {
                            spec,
                            row,
                            col,
                            pure,
                            source: range.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        found
    }

    pub fn table_rows(
        &self,
        width: usize,
        media: &[super::markdown::MatchedMedia],
        cell: Option<(u16, u16)>,
    ) -> Vec<TextRow> {
        let width = Some(width.max(1));
        block_layout(
            self.events.iter().cloned(),
            width,
            placement(&self.above, self.heading, width),
            None,
            &self.actions,
            &self.source,
            (media, cell),
        )
    }

    pub fn is_nested_table(&self) -> bool {
        let mut events = self.events.iter().map(|(event, _)| event);
        let Some(Event::Start(Tag::Table(_))) = events.find(|event| {
            !matches!(
                event,
                Event::Start(Tag::List(_) | Tag::Item | Tag::BlockQuote(_))
            )
        }) else {
            return false;
        };
        events.any(|e| matches!(e, Event::End(pulldown_cmark::TagEnd::Table)))
            && events.all(|e| matches!(e, Event::End(_)))
    }

    pub fn table_header(&self) -> Option<(usize, bool, Vec<TextRow>)> {
        let (Event::Start(Tag::Table(columns)), _) = self
            .events
            .iter()
            .find(|(e, _)| matches!(e, Event::Start(Tag::Table(_))))?
        else {
            return None;
        };
        let body = self
            .events
            .iter()
            .position(|(e, _)| matches!(e, Event::Start(Tag::TableRow)));
        let end = self
            .events
            .iter()
            .position(|(e, _)| matches!(e, Event::End(pulldown_cmark::TagEnd::Table)))?;
        let header = self.events[..body.unwrap_or(end)]
            .iter()
            .chain(&self.events[end..])
            .cloned();
        Some((
            columns.len(),
            body.is_some(),
            block_layout(
                header,
                None,
                Above::Nothing,
                None,
                &self.actions,
                &self.source,
                Default::default(),
            ),
        ))
    }
}

impl MarkdownBlocks {
    pub fn new(text: &str) -> Self {
        let mut blocks = Self::default();
        blocks.append(text);
        blocks
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn blocks(&self) -> &[MarkdownBlock] {
        &self.blocks
    }

    /// Add what arrived at the end of the message.
    pub fn append(&mut self, more: &str) -> BlockDelta {
        let shared = self.text.len();
        self.text.push_str(more);
        self.refresh(shared, more.is_empty())
    }

    /// Replace the message. Only what follows the first difference is parsed, so
    /// this can take a whole message that grows.
    pub fn update(&mut self, text: &str) -> BlockDelta {
        if let Some(more) = text.strip_prefix(self.text.as_str()) {
            return self.append(more);
        }
        let same = |(a, b): &(u8, u8)| a == b;
        let mut shared = self.text.bytes().zip(text.bytes()).take_while(same).count();
        while !text.is_char_boundary(shared) {
            shared -= 1;
        }
        self.text.truncate(shared);
        self.text.push_str(&text[shared..]);
        self.refresh(shared, false)
    }

    /// The rows of a block at a width, with the same offsets and cells as in the
    /// whole message. The ranges of the actions are bytes of the message.
    ///
    /// Pass the last row above this block. Some rows have no text of the message,
    /// such as a long address that wraps, and they can take positions past the end
    /// of their block. The row above only matters if its `offset` is greater than
    /// the start of the `range` of this block, so other rows can be reused.
    pub fn rows(
        &self,
        index: usize,
        width: usize,
        actions: &[TextAction],
        above: Option<&TextRow>,
    ) -> Vec<TextRow> {
        self.layout(index, Some(width.max(1)), actions, above)
    }

    /// The logical lines of a block, for a reader that wraps them itself. The row
    /// above matters as in `rows`.
    pub fn lines(&self, index: usize, above: Option<&TextRow>) -> Vec<TextRow> {
        self.layout(index, None, &[], above)
    }

    fn layout(
        &self,
        index: usize,
        width: Option<usize>,
        actions: &[TextAction],
        above: Option<&TextRow>,
    ) -> Vec<TextRow> {
        let block = &self.blocks[index];
        let place = placement(&block.above, block.heading, width);
        self.with_events(block, |events| {
            block_layout(
                events,
                width,
                place,
                above,
                actions,
                &self.text,
                Default::default(),
            )
        })
    }

    /// Detach one block for a document that can outlive or resize independently of the stream.
    pub fn resolved(&self, index: usize) -> ResolvedBlock {
        let block = &self.blocks[index];
        let base = block.from;
        let mut actions = Vec::new();
        let mut destinations = Vec::new();
        let events = self.with_events(block, |events| {
            events
                .map(|(event, range)| {
                    let range = range.start - base..range.end - base;
                    match &event {
                        Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                            destinations.push(Arc::<str>::from(dest_url.as_ref()))
                        }
                        Event::End(
                            pulldown_cmark::TagEnd::Link | pulldown_cmark::TagEnd::Image,
                        ) => {
                            destinations.pop();
                        }
                        Event::Text(_) | Event::Code(_) => {
                            if let Some(value) = destinations.last() {
                                actions.push(TextAction {
                                    range: range.clone(),
                                    value: Arc::clone(value),
                                    underline: false,
                                });
                            }
                        }
                        _ => {}
                    }
                    (event.into_static(), range)
                })
                .collect()
        });
        ResolvedBlock {
            base,
            source: self.source(block).into(),
            above: block.above.clone(),
            heading: block.heading,
            events,
            automatic_links: true,
            actions,
        }
    }

    fn with_events<'a, T>(
        &'a self,
        block: &'a MarkdownBlock,
        run: impl FnOnce(&mut dyn Iterator<Item = (Event<'a>, Range<usize>)>) -> T,
    ) -> T {
        let links = block.links.as_ref();
        if let Some(events) = links.and_then(|links| links.events.as_ref()) {
            return run(&mut events.iter().cloned());
        }
        let text = self.source(block);
        let links = links
            .map(|links| |link: BrokenLink| target(links.found.get(&*link.reference)?.as_deref()?));
        let mut events = numbered(events(text, parser(text, links)))
            .skip_while(|(number, ..)| *number < block.skip)
            .take_while(|(number, ..)| *number == block.skip)
            .map(|(_, event, range)| (event, range.start + block.from..range.end + block.from));
        run(&mut events)
    }

    /// This has the indentation, because the lines below are relative to it.
    fn source(&self, block: &MarkdownBlock) -> &str {
        &self.text[block.from..block.to]
    }

    /// Whether no text after this many bytes can change the blocks before this one,
    /// so that the parser can start here without knowing them.
    fn settled(&self, index: usize, shared: usize) -> bool {
        let (above, block) = (&self.blocks[index - 1], &self.blocks[index]);
        let after = &self.text.as_bytes()[block.from.min(shared)..shared];
        let started = after.iter().any(|byte| !b" \t\r\n".contains(byte));
        if !started || block.skip > 0 || above.reach > shared {
            return false;
        }
        let blank = blank_above(&self.text[..block.from]);
        if !blank && self.below_definition(index, block.kind, block.from) {
            return false;
        }
        let complete = |lines| memchr::memchr_iter(b'\n', after).take(lines).count() == lines;
        let marker = |byte: &u8| byte.is_ascii_digit() || b" \t.)-+*_".contains(byte);
        match above.kind {
            BlockKind::Heading | BlockKind::Rule | BlockKind::Code | BlockKind::Html => true,
            BlockKind::List if blank => complete(1) || !after.iter().all(marker),
            _ => blank || complete(2),
        }
    }

    /// Whether the line that starts a block can be right below the definition of a
    /// link. A definition can continue on that line, and the range of a list can
    /// include the ones below it.
    fn below_definition(&self, index: usize, kind: BlockKind, line: usize) -> bool {
        let above = index.checked_sub(1).map(|index| &self.blocks[index]);
        let end = above.map_or(0, |above| above.range.end.min(line));
        !self.text[end..line].trim().is_empty()
            || (lazy(kind) && above.is_some_and(|above| above.kind == BlockKind::List))
    }

    /// Where to start the parser for a new block, and how many blocks to skip.
    fn start(
        &self,
        index: usize,
        kind: BlockKind,
        range: &Range<usize>,
        to: usize,
    ) -> (usize, usize) {
        let line = line_start(&self.text[..range.start]);
        if lazy(kind)
            && !blank_above(&self.text[..line])
            && self.below_definition(index, kind, line)
        {
            let (found, _) = parse(&self.text[..to], line);
            if found.first().map(|found| (found.kind, &found.range)) != Some((kind, range)) {
                let above = index.checked_sub(1).map(|index| &self.blocks[index]);
                return above.map_or((0, 0), |above| (above.from, above.skip + 1));
            }
        }
        (line, 0)
    }

    fn refresh(&mut self, shared: usize, same: bool) -> BlockDelta {
        if same {
            return BlockDelta {
                unchanged: self.blocks.len(),
                ..Default::default()
            };
        }
        let kept = (1..self.blocks.len())
            .rev()
            .find(|index| self.settled(*index, shared))
            .unwrap_or(0);
        let from = if kept == 0 { 0 } else { self.blocks[kept].from };
        let (found, tail) = parse(&self.text, from);

        let mut delta = BlockDelta {
            parsed: found.len(),
            ..Default::default()
        };
        let mut old = self.blocks.split_off(kept).into_iter().peekable();
        for Found { kind, range, drawn } in found {
            while let Some(gone) = old.next_if(|block| block.range.start < range.start) {
                delta.removed.push(gone.id);
            }
            let index = self.blocks.len();
            let previous = old.next_if(|block| block.range.start == range.start);
            let end = line_end(&self.text, range.end);
            let to = end.unwrap_or(self.text.len());
            let above = self.blocks.last().map_or(0, |above| above.reach);
            let reach = end.unwrap_or(usize::MAX).max(above);
            let (from, skip) = self.start(index, kind, &range, to);
            if let Some(block) = previous.as_ref()
                && (block.kind, &block.range) == (kind, &range)
                && (block.from, block.to, block.skip) == (from, to, skip)
                && to <= shared
            {
                self.blocks.extend(previous);
                self.blocks[index].reach = reach;
                continue;
            }
            let brackets = memchr::memchr(b'[', &self.text.as_bytes()[from..range.end]).is_some();
            let (id, revision, above, heading) = match previous {
                Some(block) => {
                    delta.updated.push(index);
                    (block.id, block.revision + 1, block.above, block.heading)
                }
                None => {
                    delta.inserted.push(index);
                    self.next += 1;
                    (self.next, 1, Drawn::default(), false)
                }
            };
            self.blocks.push(MarkdownBlock {
                id,
                revision,
                kind,
                range,
                from,
                to,
                reach,
                skip,
                drawn,
                above,
                heading,
                brackets,
                links: None,
            });
        }
        delta.removed.extend(old.map(|block| block.id));

        let first = self.resolve(kept, from, tail, &mut delta);
        self.space(first, &mut delta);
        let changed = delta.updated.iter().chain(&delta.inserted);
        delta.unchanged = changed.clone().min().copied().unwrap_or(self.blocks.len());
        delta.pending = changed.map(|index| self.blocks[*index].range.len()).sum();
        delta
    }

    fn touch(&mut self, index: usize, delta: &mut BlockDelta) {
        if delta.inserted.binary_search(&index).is_err()
            && let Err(at) = delta.updated.binary_search(&index)
        {
            delta.updated.insert(at, index);
            self.blocks[index].revision += 1;
        }
    }

    /// Follow the definitions that start at a byte, and the references that they
    /// change in any block. Return the first block that can have other rows.
    fn resolve(
        &mut self,
        kept: usize,
        from: usize,
        tail: Vec<Arc<Definition>>,
        delta: &mut BlockDelta,
    ) -> usize {
        let at = self.definitions.partition_point(|old| old.start < from);
        let changed = self.definitions[at..] != tail;
        if changed {
            self.definitions.truncate(at);
            self.definitions.extend(tail);
        } else if self.definitions.is_empty() {
            return kept;
        }
        let mut list = String::new();
        for (index, definition) in self.definitions.iter().enumerate() {
            let _ = writeln!(list, "[{}]: {index}", definition.label);
        }
        let list = parser(&list, None::<DefaultBrokenLinkCallback>);
        let find = |label: &str| {
            let definition = list.reference_definitions().get(label)?;
            self.definitions.get(definition.dest.parse::<usize>().ok()?)
        };
        let mut resolved = Vec::new();
        for index in if changed { 0 } else { kept }..self.blocks.len() {
            let block = &self.blocks[index];
            let current = match &block.links {
                Some(links) => {
                    !links.partial
                        && (links.found.iter()).all(|(label, old)| find(label) == old.as_ref())
                }
                None => !block.brackets || self.definitions.is_empty(),
            };
            if !current {
                resolved.push((index, links(self.source(block), block.skip, find)));
            }
        }
        let mut first = kept;
        for (index, mut links) in resolved {
            first = first.min(index);
            let block = &mut self.blocks[index];
            block.drawn = links.drawn.clone();
            let linked = links.linked;
            let before = block.links.take();
            links.events = before.as_ref().and_then(|before| before.events.clone());
            block.links = Some(links);
            if linked || before.is_some_and(|before| before.linked) {
                self.touch(index, delta);
            }
        }

        let links = || self.blocks.iter().filter_map(|block| block.links.as_ref());
        let expanded: usize = links().map(|links| links.expanded).sum();
        let whole =
            expanded >= self.text.len().max(EXPANSION) || links().any(|links| links.partial);
        if std::mem::replace(&mut self.whole, whole) || whole {
            first = first.min(self.place(delta));
        }
        first
    }

    /// Give the blocks with links their events in the whole message, or remove them
    /// if every block alone is enough. This parses the message once for all.
    fn place(&mut self, delta: &mut BlockDelta) -> usize {
        let mut found: Vec<Option<(Arc<[Placed]>, Drawn)>> = vec![None; self.blocks.len()];
        if self.whole {
            let mut events = numbered(parse_events(&self.text)).peekable();
            for (index, block) in self.blocks.iter().enumerate() {
                let own = std::iter::from_fn(|| events.next_if(|event| event.0 == index));
                if block.links.as_ref().is_some_and(|links| links.linked) {
                    let own: Arc<[Placed]> = own
                        .map(|(_, event, range)| (event.into_static(), range))
                        .collect();
                    let drawn = drawn(own.iter().cloned(), &self.text);
                    found[index] = Some((own, drawn));
                } else {
                    own.for_each(drop);
                }
            }
        }
        let mut first = self.blocks.len();
        for (index, found) in found.into_iter().enumerate() {
            let block = &mut self.blocks[index];
            let Some(links) = &mut block.links else {
                continue;
            };
            let (events, drawn) = found.unzip();
            let drawn = drawn.unwrap_or_else(|| links.drawn.clone());
            let changed = links.events != events;
            links.events = events;
            if block.drawn != drawn {
                block.drawn = drawn;
                first = first.min(index);
            }
            if changed {
                self.touch(index, delta);
            }
        }
        first
    }

    /// Find what is above each block, from the first one that changed. Some blocks
    /// have no rows, such as an image without a description, and the first rows of
    /// a message never have a gap.
    fn space(&mut self, first: usize, delta: &mut BlockDelta) {
        for index in first..self.blocks.len() {
            let (above, heading) = match index.checked_sub(1).map(|index| &self.blocks[index]) {
                Some(block) => (
                    block.above.or(&block.drawn),
                    block.kind == BlockKind::Heading,
                ),
                None => Default::default(),
            };
            let block = &mut self.blocks[index];
            if (&block.above, block.heading) != (&above, heading) {
                (block.above, block.heading) = (above, heading);
                self.touch(index, delta);
            }
        }
    }
}

/// Find the blocks and the definitions of links from a byte where a block starts.
fn parse(text: &str, from: usize) -> (Vec<Found>, Vec<Arc<Definition>>) {
    let parser = parser(&text[from..], None::<DefaultBrokenLinkCallback>);
    let mut definitions: Vec<_> = (parser.reference_definitions().iter())
        .map(|(label, definition)| {
            Arc::new(Definition {
                label: label.into(),
                url: definition.dest.to_string(),
                title: definition.title.as_deref().unwrap_or_default().into(),
                start: from + definition.span.start,
            })
        })
        .collect();
    definitions.sort_unstable_by_key(|definition| definition.start);
    let mut blocks = Vec::new();
    let mut events = numbered(parser.into_offset_iter()).peekable();
    while let Some((_, event, range)) = events.peek() {
        let number = blocks.len();
        let (kind, range) = (kind(event), from + range.start..from + range.end);
        let mut own = std::iter::from_fn(|| events.next_if(|event| event.0 == number));
        let drawn = drawn(
            own.by_ref().map(|(_, event, range)| (event, range)),
            &text[from..],
        );
        own.for_each(drop);
        blocks.push(Found { kind, range, drawn });
    }
    (blocks, definitions)
}

/// Number every event with its top-level block.
fn numbered<'a>(
    events: impl Iterator<Item = (Event<'a>, Range<usize>)>,
) -> impl Iterator<Item = (usize, Event<'a>, Range<usize>)> {
    let (mut depth, mut blocks) = (0, 0);
    events.map(move |(event, range)| {
        blocks += usize::from(depth == 0);
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        (blocks - 1, event, range)
    })
}

fn kind(event: &Event) -> BlockKind {
    match event {
        Event::Start(Tag::Heading { .. }) => BlockKind::Heading,
        Event::Start(Tag::CodeBlock(_)) => BlockKind::Code,
        Event::Start(Tag::BlockQuote(_)) => BlockKind::Quote,
        Event::Start(Tag::List(_)) => BlockKind::List,
        Event::Start(Tag::Table(_)) => BlockKind::Table,
        Event::Start(Tag::HtmlBlock) => BlockKind::Html,
        Event::Rule => BlockKind::Rule,
        _ => BlockKind::Paragraph,
    }
}

fn target(definition: &Definition) -> Option<(CowStr<'_>, CowStr<'_>)> {
    let (url, title) = (definition.url.as_str(), definition.title.as_str());
    Some((url.into(), title.into()))
}

/// Resolve the references of a block and find if it has rows. It keeps the ones without a definition too,
/// because a later one can add it.
fn links<'a>(
    text: &'a str,
    skip: usize,
    find: impl Fn(&str) -> Option<&'a Arc<Definition>>,
) -> Links {
    let mut found = HashMap::new();
    let parser = parser(
        text,
        Some(|link: BrokenLink| {
            let definition = find(&link.reference);
            found.insert(link.reference.to_string(), definition.cloned());
            target(definition?)
        }),
    );
    let shadowed = (parser.reference_definitions().iter()).any(|(label, own)| {
        let title = own.title.as_deref().unwrap_or_default();
        find(label).is_none_or(|first| (&*own.dest, title) != (&*first.url, &*first.title))
    });
    let (mut linked, mut expanded) = (false, 0);
    let mut own = numbered(parser.into_offset_iter())
        .skip_while(|(number, ..)| *number < skip)
        .take_while(|(number, ..)| *number == skip)
        .map(|(_, event, range)| {
            if let Event::Start(
                Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    ..
                }
                | Tag::Image {
                    link_type,
                    dest_url,
                    title,
                    ..
                },
            ) = &event
                && !matches!(
                    link_type,
                    LinkType::Inline | LinkType::Autolink | LinkType::Email
                )
            {
                linked = true;
                expanded += dest_url.len() + title.len();
            }
            (event, range)
        });
    let drawn = drawn(own.by_ref(), text);
    own.for_each(drop);
    Links {
        found,
        linked,
        expanded,
        partial: shadowed || expanded >= text.len().max(EXPANSION),
        drawn,
        events: None,
    }
}

/// Whether the block can start on a line that would continue a paragraph.
fn lazy(kind: BlockKind) -> bool {
    use BlockKind::*;
    matches!(kind, Paragraph | Heading | Table)
}

/// Whether the line above this text is blank.
fn blank_above(text: &str) -> bool {
    let line = text.strip_suffix('\n').unwrap_or(text);
    let line = line.strip_suffix('\r').unwrap_or(line);
    line[line_start(line)..]
        .trim_matches([' ', '\t'])
        .is_empty()
}

/// Where the text of a block ends for the parser. After a carriage return it reads
/// up to a line feed to find a fence, and one more line to find a table. None if
/// the message does not have them yet.
fn line_end(text: &str, end: usize) -> Option<usize> {
    if !text[..end].ends_with('\r') {
        return Some(end);
    }
    let mut lines = memchr::memchr_iter(b'\n', &text.as_bytes()[end..]);
    lines.nth(1).map(|at| end + at + 1)
}

fn line_start(text: &str) -> usize {
    memchr::memrchr2(b'\n', b'\r', text.as_bytes()).map_or(0, |at| at + 1)
}

#[cfg(test)]
mod tests {
    use super::super::markdown::{LAYOUTS, layout, logical_lines};
    use super::*;

    const WIDTHS: [usize; 3] = [60, 13, 5];

    /// A reader that only lays out what the deltas ask for, checked against a
    /// layout of the whole message after every change.
    #[derive(Default)]
    struct Reader {
        blocks: MarkdownBlocks,
        shown: Vec<(u64, u64, Vec<Vec<TextRow>>)>,
        gone: Vec<u64>,
    }

    impl Reader {
        fn layout(&self, index: usize, at: usize, above: Option<&TextRow>) -> Vec<TextRow> {
            let actions = actions(self.blocks.text());
            match WIDTHS.get(at) {
                Some(width) => self.blocks.rows(index, *width, &actions, above),
                None => self.blocks.lines(index, above),
            }
        }

        fn show(&self, index: usize) -> (u64, u64, Vec<Vec<TextRow>>) {
            let block = &self.blocks.blocks()[index];
            let rows = (0..=WIDTHS.len()).map(|at| self.layout(index, at, None));
            (block.id, block.revision, rows.collect())
        }

        fn update(&mut self, text: &str) -> BlockDelta {
            let before = states(self.shown.iter().map(|shown| (shown.0, shown.1)));
            let layouts = LAYOUTS.get();
            let delta = self.blocks.update(text);
            assert_eq!(LAYOUTS.get(), layouts, "{text:?}");
            self.shown.retain(|shown| !delta.removed.contains(&shown.0));
            self.gone.extend(&delta.removed);
            for index in &delta.inserted {
                let shown = self.show(*index);
                assert!(!self.gone.contains(&shown.0), "{text:?}");
                self.shown.insert(*index, shown);
            }
            for index in &delta.updated {
                let shown = self.show(*index);
                let old = std::mem::replace(&mut self.shown[*index], shown);
                assert_eq!(self.shown[*index].0, old.0, "{text:?}");
                assert!(self.shown[*index].1 > old.1, "{text:?}");
            }
            let now = states(self.blocks.blocks().iter().map(|b| (b.id, b.revision)));
            let shown = states(self.shown.iter().map(|shown| (shown.0, shown.1)));
            assert_eq!(shown, now, "{text:?}");
            let same = before.iter().zip(&now).take_while(|(a, b)| a == b).count();
            assert_eq!(delta.unchanged, same, "{text:?}");
            self.check();
            delta
        }

        fn check(&self) {
            let text = self.blocks.text();
            let actions = actions(text);
            for at in 0..=WIDTHS.len() {
                let fresh = match WIDTHS.get(at) {
                    Some(width) => layout(parse_events(text), *width, &actions, Some(text)),
                    None => logical_lines(text),
                };
                let mut rows: Vec<TextRow> = Vec::new();
                for (index, block) in self.blocks.blocks().iter().enumerate() {
                    let above = rows.last().filter(|row| row.offset > block.range.start);
                    let below = match above {
                        Some(_) => self.layout(index, at, above),
                        None => self.shown[index].2[at].clone(),
                    };
                    rows.extend(below);
                }
                let (rows, fresh) = (print(&rows), print(&fresh));
                let differ = rows.lines().zip(fresh.lines()).find(|(a, b)| a != b);
                assert_eq!(differ, None, "{at} {text:?}");
                assert_eq!(rows.len(), fresh.len(), "{at} {text:?}");
            }
        }
    }

    #[test]
    fn media_matches_resolved_urls_and_exact_occurrences_in_source_order() {
        let md = "π\n\n> [!NOTE]\n> - before\n>   ![one][chart]\n>   ![two](chart.png)\n>   [Watch](movie.mp4)\n>   after\n\n[chart]: chart.png";
        let block = MarkdownBlocks::new(md).resolved(1);
        let chart = crate::MarkdownMedia {
            id: Some(crate::MediaId::Integer(1)),
            url: Some("chart.png".into()),
            offset: None,
            size: (160, 90),
            bounds: (48, 10),
            action: None,
        };
        let video = crate::MarkdownMedia {
            url: Some("movie.mp4".into()),
            id: None,
            ..chart.clone()
        };
        let specific = crate::MarkdownMedia {
            id: Some(crate::MediaId::Integer(2)),
            offset: Some(md.find(')').unwrap() + 1),
            ..chart.clone()
        };
        let rows = block.media_lines(&[chart, video, specific]);
        let visible: Vec<_> = rows
            .iter()
            .filter(|r| !r.text.is_empty())
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(
            visible,
            [
                "▎ Note",
                "▎ • before",
                "▎   one",
                "▎   two",
                "▎   Watch",
                "▎   ",
                "▎   after"
            ]
        );
        let slots: Vec<_> = rows.iter().filter(|r| r.media.is_some()).collect();
        assert_eq!(slots.len(), 3);
        for (i, row) in slots.iter().enumerate() {
            assert_eq!(row.inset, 4);
            assert_eq!(row.spans().next().unwrap().1.tone, "markdown.note");
            let id = (i < 2).then_some(crate::MediaId::Integer((i + 1) as i64));
            assert_eq!(row.media.as_ref().unwrap().id, id);
        }
    }

    #[test]
    fn standalone_media_respects_explicit_actions_and_disabled_links() {
        let md = "![shot](restored.png)";
        let mut block = MarkdownBlocks::new(md).resolved(0);
        let mut specs = [crate::MarkdownMedia {
            id: None,
            url: None,
            offset: Some(md.len()),
            size: (160, 90),
            bounds: (48, 10),
            action: None,
        }];
        let action = |block: &ResolvedBlock, specs: &[crate::MarkdownMedia]| {
            block.markdown_media(specs).pop().unwrap().spec.action
        };
        assert_eq!(action(&block, &specs).as_deref(), Some("restored.png"));
        block.clear_actions();
        assert!(action(&block, &specs).is_none());
        specs[0].action = Some("open".into());
        assert_eq!(action(&block, &specs).as_deref(), Some("open"));
    }

    #[test]
    fn stacked_image_header_keeps_the_list_marker_on_the_first_strip() {
        let md = "- | ![First](a) | Second |\n  |---|---|\n  | x | y |";
        let block = MarkdownBlocks::new(md).resolved(0);
        assert!(block.is_nested_table());
        let media = block.markdown_media(&[crate::MarkdownMedia {
            id: Some(crate::MediaId::Integer(1)),
            url: None,
            offset: Some(md.find(')').unwrap() + 1),
            size: (160, 90),
            bounds: (48, 10),
            action: None,
        }]);
        let rows = block.table_rows(18, &media, None);
        assert!(rows[0].text.starts_with("• "), "{rows:?}");
        assert!(rows[1].text.starts_with("  "));
        for (i, row) in rows[..2].iter().enumerate() {
            let slot = &row.cells.as_ref().unwrap().media[0];
            assert_eq!((slot.column, slot.row), (2, i + 1));
        }
    }

    #[test]
    fn table_media_fits_aligned_columns_and_stacks_below_labels() {
        let md = "π ![outside](o)\n\n| A | Centered title | Right label |\n|---|:---:|---:|\n| ![left](a) | ![middle](b) v1 | [Ver](c.mp4) |";
        let blocks = MarkdownBlocks::new(md);
        let block = blocks.resolved(1);
        let specs: Vec<_> = md
            .match_indices(')')
            .enumerate()
            .map(|(i, (end, _))| crate::MarkdownMedia {
                id: Some(crate::MediaId::Integer(i as i64)),
                url: None,
                offset: Some(end + 1),
                size: (160, 90),
                bounds: (if i <= 1 { 48 } else { 6 }, 10),
                action: Some(format!("open{i}").into()),
            })
            .collect();
        let media = block.markdown_media(&specs);
        assert_eq!(media.len(), 3);
        let wide = block.table_rows(80, &media, None);
        let slots = |row: &TextRow| {
            row.cells
                .as_ref()
                .map(|c| c.media.len())
                .unwrap_or_default()
        };
        let text = wide.iter().find(|r| r.text.contains("middle v1")).unwrap();
        assert!(text.text.contains("Ver") && !text.text.contains("left"));
        let row = wide.iter().find(|r| slots(r) == 3).unwrap();
        let data = row.cells.as_ref().unwrap();
        assert_eq!(row.text.matches('│').count(), 4);
        assert_eq!(data.media[0].column, 2);
        assert_eq!(data.media[0].width, 36);
        assert_eq!(
            data.media[1].column,
            data.columns[1].start + (data.columns[1].len() - 6) / 2
        );
        assert_eq!(data.media[2].column + 6, data.columns[2].end);
        for (i, slot) in data.media.iter().enumerate() {
            assert!(
                row.actions
                    .iter()
                    .any(|a| a.range == (slot.column..slot.column + slot.width)
                        && *a.value == format!("open{}", i + 1)
                        && !a.underline)
            );
        }
        let narrow = block.table_rows(18, &media, None);
        let label = narrow.iter().position(|r| r.text == "A:").unwrap();
        assert_eq!(slots(&narrow[label + 1]), 1);
        assert!(narrow.iter().all(|r| !r.text.contains("left")));
        assert_eq!(
            narrow
                .iter()
                .filter_map(|r| r.cells.as_ref())
                .flat_map(|c| &c.media)
                .filter(|s| s.row == 1)
                .count(),
            3
        );
    }

    fn states(states: impl Iterator<Item = (u64, u64)>) -> Vec<(u64, u64)> {
        states.collect()
    }

    fn print(rows: &[TextRow]) -> String {
        rows.iter().map(|row| format!("{row:?}\n")).collect()
    }

    fn actions(text: &str) -> Vec<TextAction> {
        text.match_indices("one")
            .map(|(at, word)| TextAction {
                range: at..at + word.len(),
                value: format!("{at}").into(),
                underline: true,
            })
            .collect()
    }

    fn cuts(text: &str) -> impl Iterator<Item = usize> {
        (0..=text.len()).filter(|at| text.is_char_boundary(*at))
    }

    /// Send a message one character at a time, and also in two parts.
    fn stream(text: &str) -> MarkdownBlocks {
        let mut reader = Reader::default();
        for end in cuts(text) {
            reader.update(&text[..end]);
        }
        for end in cuts(text) {
            let mut reader = Reader::default();
            reader.update(&text[..end]);
            reader.update(text);
        }
        reader.blocks
    }

    fn kinds(blocks: &MarkdownBlocks) -> Vec<BlockKind> {
        blocks.blocks().iter().map(|block| block.kind).collect()
    }

    #[test]
    fn every_kind_of_block_streams_like_the_whole_message() {
        use BlockKind::*;
        let text = "# One\n\nSome **one** and [link](https://example.com/a_b).\n\n\
            ```rust\nfn one() {}\n\n\n// 界\n```\nAfter\n\n> quote\n> - item\n>\n> | a | b |\n> |---|---|\n> | one | 2 |\n\n\
            1. a\n   - b\n\n     c\n\n2. d\n\n10 people\n\n| A | B |\n|--:|---|\n| one &amp; | `x\\|y` |\n| e\u{301}🍊 | [l](http://x) |\n\n\
            ---\n<div>\none\n</div>\n\n    code\n\n    more\n\nEnd\n===\nlast";
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert_eq!(
                kinds(&stream(&text)),
                [
                    Heading, Paragraph, Code, Paragraph, Quote, List, Paragraph, Table, Rule, Html,
                    Code, Heading, Paragraph
                ]
            );
        }
    }

    #[test]
    fn a_late_line_can_change_the_block_above() {
        for text in [
            "one\n#\n",
            "one\n#one",
            "one\n```one``` two",
            "one\n-\n- two",
            "one\n--x",
            "one\n***two***",
            "1. one\n\n2. two\n\n3 three",
            "1. one\n\n22. two",
            "- one\n\n- - -\n\n- - -x",
            "- one\n\n-x\n\n--\n",
            "- one\n#\n#x\n",
            "> one\n#two\n> three",
            "one\n| a | b |\n|---|---|x",
            "one\n| a | b |\n|---|---|\n| 1 |\n#x|\n# y",
            "a | b\n--|--\n1 | 2\n- x\n",
            "**one\n\ntwo** three\n\n*four\nfive*",
            "```\none\n\n# two\n``\n\n- three\n```\nfour",
            "~~~~\none\n~~~\n\ntwo\n~~~~~\n\nthree",
            "<!-- one\n\ntwo -->\nthree\n\n<pre>\n\n</pre>\nfour",
            "  - one\n    - two\n  - three\n\n four",
            "    one\n\n\n    two\n  three",
            "one\r\rtwo\r# three\rfour",
        ] {
            stream(text);
        }
    }

    #[test]
    fn a_late_definition_changes_only_the_blocks_that_use_it() {
        let text = "See [one] and [two][ONE].\n\nplain\n\n| [Straße] | [x] |\n|---|---|\n| [none] | ![][one] |\n\n";
        let mut reader = Reader::default();
        reader.update(text);
        let more = format!("{text}[one]: https://example.com/a \"title\"\n");
        let delta = reader.update(&more);
        assert_eq!((delta.updated, delta.inserted), (vec![0, 2], vec![]));
        let more = format!("{more}[STRASSE]: https://example.com/b\n\nend [one]");
        let delta = reader.update(&more);
        assert_eq!((delta.updated, delta.inserted), (vec![2], vec![3]));
        stream(&more);
    }

    #[test]
    fn definitions_can_repeat_grow_and_hide_rows() {
        for text in [
            "![][a]\n\n[a]\n\n[a]: x\n",
            "![](x)\n\n![](y)\n\nwords\n\nmore",
            "[a]: x\n\n> [a]: y\n>\n> [a]\n\n[a] [b]\n\n- [b]: z\n",
            "> [a]: y\n>\n> [a]\n\n[a]\n\n[a]: x",
            "[a]: http://x\n\n> [a]: http://y\n>\n> [a] ![b]\n\n[a]\n\n[b]: http://z",
            "[a]\n\n[a]: /u\n\"one\ntwo\"\nthree",
            "[a]\n\nword\n\n[a]: /u\n'one\ntwo\nthree\nfour'\n\n[b]: x\n[b] y",
            "[a]\n\n[a]:\n/u\n# h\n[a]: /v",
            "[a\\]b] | [^1]\n--|--\n[a\\|b] | [a\n\n[a\\]b]: http://x?a=1&b\n[^1]: note\n[a|b]: http://y",
        ] {
            stream(text);
        }
    }

    #[test]
    fn a_line_below_a_definition_continues_a_paragraph() {
        for text in [
            "one\n\n[b]: <u> 'one'\n- \n\ntwo",
            "[b]: u\n    - [x] one\n[a]: _> x\n- ",
            "[b]: u\n2. 2) ===> one | b\n-|-\n1 | 2",
            "[b]: u\n    | a | b |\n|---|---|\n| 1 | 2 |",
            "a|b\n-|-\n1. ```rust\n[b]: u\n*\n\n[b]",
            "- one\n\n[b]: u\n\"two\nthree\nfour\" five\n\n[b]",
            "- one\n\n[b]: u\n\"two\nthree\nfour\"\n\n[b]",
        ] {
            stream(text);
        }
    }

    #[test]
    fn a_carriage_return_reads_the_lines_below() {
        for text in [
            "one\n|---|\n```\r> > ``",
            "one\r| a | b |\n|---|---|\n| 1 | 2 |\n",
            "* *\r| one | two |\n| a | b |\n|---|---|\n",
            "[a]\r1. [a]: http://x\n\nend",
            "[a]\r\r# one\r[a]: x\ry\n\nend",
            "[a]\r\r# one\n[a]: http://x/yz\n\nend",
        ] {
            stream(text);
        }
    }

    #[test]
    fn only_rows_above_make_a_gap() {
        for text in [
            "# one\n> > \n> two",
            "> > \n> two",
            "![][a]\n\n\u{a0}\n- one\n\n[a]: xy",
            "#\n\n![](x)\n\n<br>\n\ntwo",
            "<br>\r\n<BR />\r\n\u{a0}\r\n\r\n- one",
        ] {
            stream(text);
        }
    }

    #[test]
    fn references_that_add_too_much_text_stop_like_in_the_whole_message() {
        let url = "http://x/".to_owned() + &"y".repeat(30_000);
        let mut text = format!("[a] one\n\n[a]: {url}\n\n");
        let mut reader = Reader::default();
        reader.update(&text);
        for _ in 0..5 {
            text.push_str("- [a] two\n\nthree\n\n");
            reader.update(&text);
        }
        assert!(reader.blocks.whole);
        reader.update(&text[..text.len() - 90]);
        assert!(!reader.blocks.whole);
    }

    #[test]
    fn long_words_and_wide_tables_stream_like_the_whole_message() {
        let word = "x界e\u{301}".repeat(500);
        let cells = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(24));
        let table = format!(
            "{}{}{}",
            cells("one"),
            cells("---"),
            cells("`a` b").repeat(6)
        );
        let text = format!("start\n\n{word}\n\n{table}\n[link](https://{word}\n\n> {word}");
        let mut reader = Reader::default();
        for end in cuts(&text).step_by(97).chain([text.len()]) {
            reader.update(&text[..end]);
        }
    }

    #[test]
    fn the_end_of_a_long_message_leaves_the_rest_alone() {
        let block =
            "# One\n\nSome [text].\n\n- a\n- b\n\n```\ncode\n```\n\n| a |\n|---|\n| b |\n\n";
        let mut blocks = MarkdownBlocks::new(&(block.repeat(200) + "last"));
        let before = blocks.blocks().to_vec();
        for _ in 0..50 {
            let delta = blocks.append(" word");
            assert_eq!((delta.parsed, delta.unchanged), (1, 1000));
            assert_eq!(delta.updated, [1000]);
            assert!(delta.inserted.is_empty() && delta.removed.is_empty());
            assert_eq!(delta.pending, blocks.blocks()[1000].range.len());
        }
        let ids = |blocks: &[MarkdownBlock]| blocks.iter().map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(ids(blocks.blocks()), ids(&before));
        assert_eq!(
            blocks.append(""),
            BlockDelta {
                unchanged: 1001,
                ..Default::default()
            }
        );
    }

    #[test]
    fn another_thread_can_lay_out_a_block() {
        let text = "See [one].\n\n| a |\n|---|\n| b |\n\n[one]: http://x";
        let blocks = Arc::new(MarkdownBlocks::new(text));
        let worker = Arc::clone(&blocks);
        let rows = std::thread::spawn(move || worker.rows(0, 60, &[], None));
        let rows = rows.join().unwrap();
        assert_eq!(rows[0].text, "See one (http://x).");
        assert_eq!(print(&rows), print(&blocks.rows(0, 60, &[], None)));
    }

    #[test]
    fn any_edit_gives_the_blocks_of_the_new_message() {
        let mut reader = Reader::default();
        for text in [
            "one\n\ntwo\n\nthree",
            "one\n\n2\n\nthree",
            "",
            "one 界",
            "one 畍",
            "- a\n\nb\n\nc",
            "- a\n\nb",
            "- a\n\n  b\n\nc",
            "\n\n",
            "[a]\n\n[a]: x",
            "[a]\n\n[b]: x",
        ] {
            reader.update(text);
        }
        for (before, after) in [
            ("    x\n - a", "    x\n    y"),
            ("\tx\n  # a", "\tx\n  \ty"),
            ("- x\n\n - a", "- x\n\n   y"),
            ("> x\n\n   ---", "> x\n\n    y"),
        ] {
            let mut reader = Reader::default();
            reader.update(before);
            reader.update(after);
            reader.update(before);
        }
    }

    #[test]
    fn an_empty_table_has_rows_only_where_its_box_fits() {
        for text in [
            "||\n|-|\n\nx",
            "||\n|-|\n||\n\nx",
            "||\n|-|\n||\n||\n\nx",
            "|![](x)|\n|-|\n||\n\nx",
            "||||\n|-|-|-|\n\n![](x)\n\n||\n|-|\n\n# x\ny",
            "> > ||\n> > |-|\n>\n> ||\n> |-|\n\nx",
            "> > > |||\n> > > |-|-|\n\nx",
        ] {
            stream(text);
        }
    }

    #[test]
    fn an_update_leaves_the_layout_of_long_blocks_to_the_reader() {
        let word = "x".repeat(1 << 20);
        for start in [format!("{word}\n\n"), format!("> {word}\n\n")] {
            let mut blocks = MarkdownBlocks::new(&start);
            let layouts = LAYOUTS.get();
            let delta = blocks.append("y");
            assert_eq!(LAYOUTS.get(), layouts);
            assert_eq!((delta.unchanged, delta.inserted), (1, vec![1]));
            let rows = blocks.rows(1, 60, &[], None);
            assert_eq!(
                rows.iter().map(|row| &*row.text).collect::<Vec<_>>(),
                ["", "y"]
            );
        }
    }

    #[test]
    fn one_block_can_use_up_the_references_before_the_message_does() {
        let title = "x".repeat(99_998);
        for text in [
            format!("[a] [b]\n\n[a]: /x \"{title}\"\n"),
            format!("[a]\n\n![][b]\n\n[b] [c]\n\n[a]: /x \"{title}\"\n[c]: <>\n"),
        ] {
            let mut reader = Reader::default();
            reader.update(&text);
            for more in ["[b]: http://z", "[b]: http://z\n\nend [a] [b]", "", "end"] {
                reader.update(&format!("{text}{more}"));
            }
        }
    }

    #[test]
    fn a_longer_message_resolves_references_that_had_run_out() {
        let title = "x".repeat(60_000);
        let text = format!("[a]: /x \"{title}\"\n[b]: /y\n\n![][a]\n\n![][a]\n\n![][b]\n\none\n\n");
        let mut reader = Reader::default();
        reader.update(&text);
        assert!(reader.blocks.whole);
        let delta = reader.update(&format!("{text}{}", "y".repeat(80_000)));
        assert!(!reader.blocks.whole);
        assert!(delta.updated.ends_with(&[2, 3]));
    }

    #[test]
    fn references_that_run_out_keep_the_blocks_above() {
        let url = "x".repeat(500);
        let text = format!("{}\n[a]: http://{url}\n", "[a]\n\n".repeat(1600));
        let mut blocks = MarkdownBlocks::new(&text);
        assert!(blocks.whole);
        let delta = blocks.append("\nend");
        assert_eq!((delta.updated, delta.inserted), (vec![], vec![1600]));
        let rows = |index| blocks.rows(index, 600, &[], None).pop().unwrap().text;
        assert_eq!(rows(0), format!("a (http://{url})"));
        assert_eq!(rows(1599), "[a]");
    }

    /// Join random pieces of syntax, and send them in random parts. Some parts
    /// replace the end of the message.
    #[test]
    fn random_messages_stream_like_the_whole_message() {
        const PIECES: &[&str] = &[
            "\n",
            "\n",
            "\n",
            "\n\n",
            "\n\n",
            "\r\n",
            "\r",
            " ",
            "  ",
            "    ",
            "\t",
            "one",
            "two words",
            "界",
            "e\u{301}",
            "🍊",
            "#",
            "# ",
            "## one",
            "-",
            "- ",
            "---",
            "* ",
            "*",
            "**",
            "_",
            "+ ",
            "1",
            "1. ",
            "2. ",
            "2) ",
            "10",
            ">",
            "> ",
            "> > ",
            "> [!NOTE]\n",
            "```",
            "```rust\n",
            "~~~",
            "````",
            "`",
            "|",
            "| a | b |\n|---|:-:|\n",
            "| one | `x\\|y` |\n",
            "a|b\n-|-\n",
            "\\",
            "&amp;",
            "&#9;",
            "<br>",
            "<div>",
            "</div>",
            "<!--",
            "-->",
            "<pre>",
            "</pre>",
            "<?",
            "?>",
            "<x>",
            "[",
            "]",
            "[a]",
            "[b][A]",
            "![][a]",
            "![i](x)",
            "[a]: ",
            "[b]: <u> 'one'\n",
            "[a]: http://x/a\n",
            "> [a]: http://x/b\n",
            "\r# one\n",
            "||\n|-|\n",
            "> |||\n> |-|-|\n",
            "![ ](http://x)",
            "[l](http://x/y)",
            "[l](http",
            "http://one",
            "(",
            ")",
            "\"",
            "'",
            "=",
            "===",
            "~~",
            "- [ ] ",
            "- [x] one\n",
            "\u{a0}",
            "\u{200d}",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % limit as u64) as usize
        };
        for _ in 0..400 {
            let lines = random(2);
            let mut text = String::new();
            for _ in 0..4 + random(30) {
                text.push_str(PIECES[random(PIECES.len())]);
                text.push_str(["", "\n"][lines * random(2)]);
            }
            let ends: Vec<_> = cuts(&text).collect();
            let mut reader = Reader::default();
            let mut end = 0;
            while end + 1 < ends.len() {
                end = (end + 1 + random(6)).min(ends.len() - 1);
                reader.update(&text[..ends[end]]);
                if random(8) == 0 {
                    let start = ends[end - random(end + 1)];
                    let other: String = (0..random(6))
                        .map(|_| PIECES[random(PIECES.len())])
                        .collect();
                    reader.update(&format!("{}{other}", &text[..start]));
                }
                if random(12) == 0 {
                    end -= random(end + 1);
                    reader.update(&text[..ends[end]]);
                }
            }
        }
    }

    #[test]
    fn random_references_run_out_like_in_the_whole_message() {
        let long = |label: &str, size| format!("\n\n[{label}]: /x \"{}\"\n\n", "x".repeat(size));
        let pieces = [
            long("a", 99_998),
            long("b", 50_000),
            long("c", 33_000),
            "\n\n[b]: http://z\n\n".into(),
            "\n\n[d]: <>\n\n".into(),
            "> [a]: http://y\n>\n> [a] ".into(),
            "[a] ".into(),
            "[b] ".into(),
            "[c] ".into(),
            "[d] ".into(),
            "![][b]\n\n".into(),
            "![][d]\n\n".into(),
            "\n\n".into(),
            "one".into(),
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % limit as u64) as usize
        };
        for _ in 0..12 {
            let mut reader = Reader::default();
            let mut parts: Vec<&str> = Vec::new();
            for _ in 0..12 {
                parts.truncate(parts.len() - random(12) / 9 * random(parts.len() + 1));
                parts.extend((0..1 + random(2)).map(|_| pieces[random(pieces.len())].as_str()));
                reader.update(&parts.concat());
            }
        }
    }
}
