use super::{
    layout::Part,
    store::{Item, SourceLine},
    table::TableBlock,
    *,
};
use naive_ui::{BlockKind, MarkdownBlocks, MediaId, TextRow};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

struct Patch {
    inserted: Vec<(usize, Item)>,
    updated: Vec<Item>,
    removed: Vec<String>,
    unmatched: Vec<MediaId>,
}

fn line(id: String, row: TextRow) -> SourceLine {
    let (inset, rest) = row
        .logical_prefix()
        .map(|(s, rest)| (s.len(), Some(rest)))
        .unwrap_or_default();
    let mut prefix = Vec::new();
    let mut spans = Vec::new();
    let mut replacements = Vec::new();
    let mut marker = String::new();
    let mut tone = String::new();
    let mut skip = inset;
    for (text, style) in row.spans() {
        let cut = skip.min(text.len());
        skip -= cut;
        let span = |s: &str| Span {
            text: s.into(),
            style: style.tone.into(),
            background: None,
            bold: style.bold,
            italic: style.italic,
        };
        if cut > 0 {
            let part = &text[..cut];
            if part.contains('▎') {
                tone = style.tone.into()
            }
            if row.decorative_prefix() || row.media.is_some() {
                prefix.push(span(part));
            } else {
                for (source, display) in row.markers(part) {
                    let start = marker.len();
                    marker.push_str(source);
                    if let Some(shown) = display {
                        replacements.push((start..marker.len(), shown.into()));
                    }
                    spans.push(span(source));
                }
            }
        }
        if cut < text.len() {
            spans.push(span(&text[cut..]));
        }
    }
    let continuation = rest.map(|text| Span {
        text,
        style: tone,
        ..Default::default()
    });
    if let Some(spec) = row.media {
        return SourceLine {
            id,
            prefix,
            continuation: continuation.into_iter().collect(),
            media: Some(Box::new(store::Media {
                id: spec.id,
                action: spec.action,
                size: spec.size,
                column: row.inset,
                max_columns: spec.bounds.0,
                max_rows: spec.bounds.1,
                alt: row.text[inset..].replace(['\r', '\n'], " ").into(),
            })),
            ..Default::default()
        };
    }
    let mut byte = marker.len();
    let mut column = row.inset;
    let mut text = row.text;
    if inset > 0 {
        text.replace_range(..inset, &marker);
    }
    let mut glyphs = text[byte..].graphemes(true);
    let mut offset = |target| {
        while column < target {
            let Some(g) = glyphs.next() else { break };
            column += if g == "\t" { 4 } else { g.width() };
            byte += g.len();
        }
        byte
    };
    let actions = row
        .actions
        .into_iter()
        .map(|mut a| {
            a.range = offset(a.range.start)..offset(a.range.end);
            a
        })
        .collect();
    SourceLine {
        id,
        text,
        prefix,
        replacements,
        background: row.background.map(String::from),
        words: row.background.map(|_| false),
        padding: row.background.is_some(),
        continuation: continuation.into_iter().collect(),
        actions,
        spans,
        fill: row.rule.then(|| Span {
            text: "─".into(),
            style: "muted".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[derive(Default)]
struct Options {
    media: Vec<naive_ui::MarkdownMedia>,
    placements: HashMap<Arc<str>, Vec<MediaId>>,
    disable_links: bool,
    defer_layout: bool,
    gap: u8,
    parent: Option<String>,
    extra: Vec<usize>,
    actions: Option<Vec<TextAction>>,
}
fn sub_id(prefix: &str, block_id: u64, segment: usize) -> String {
    if segment == 0 {
        format!("{prefix}{block_id}")
    } else {
        format!("{prefix}{block_id}/s{segment}")
    }
}

#[derive(Default)]
struct Projection {
    blocks: MarkdownBlocks,
    segments: HashMap<u64, usize>,
}

fn project(
    state: &mut Projection,
    prefix: &str,
    width: usize,
    text: &str,
    resize: bool,
    opts: &mut Options,
    target: &std::sync::Weak<AtomicUsize>,
) -> Result<Patch> {
    let blocks = &mut state.blocks;
    let segments = &mut state.segments;
    let mut delta = blocks.append(text);
    if resize {
        delta.updated = (0..blocks.blocks().len())
            .filter(|i| delta.inserted.binary_search(i).is_err())
            .collect();
    }
    let prepare = |i: usize| -> Result<Vec<Item>> {
        let block = &blocks.blocks()[i];
        let mut resolved = blocks.resolved(i);
        if opts.disable_links {
            resolved.clear_actions()
        }
        if let Some(actions) = &opts.actions {
            let first = actions.partition_point(|a| a.range.end <= resolved.base);
            let last = actions.partition_point(|a| a.range.start < block.range.end);
            resolved.set_actions(&actions[first..last])
        }
        let gap = if i == 0 {
            opts.gap
        } else {
            u8::from(resolved.leading_gap(Some(width)))
        };
        if block.kind == BlockKind::Table || resolved.is_nested_table() {
            let (table, lines) = TableBlock::from_source("", Some(resolved), &opts.media)?;
            let has_media = !table.media.is_empty();
            return Ok(vec![Part::prepare(
                Item {
                    id: sub_id(prefix, block.id, 0).into(),
                    parent: opts.parent.clone(),
                    gap,
                    start_byte: block.range.start,
                    kind: Some(block.kind),
                    end_byte: block.range.end,
                    code: false,
                    code_block: None,
                    words: true,
                    has_media,
                    table: Some(Box::new(table)),
                    lines,
                    ..Default::default()
                },
                width,
                &opts.extra,
                opts.defer_layout,
                block.revision,
                target.clone(),
            )?]);
        }
        let make_lines = |rows: &[TextRow]| -> Vec<SourceLine> {
            let mut number = 0usize;
            rows.iter()
                .cloned()
                .map(|row| {
                    let id = match row.filler {
                        Some(n) if row.media.is_some() => format!("media:{}/{n}", row.offset),
                        _ => {
                            number += 1;
                            number.to_string()
                        }
                    };
                    line(id, row)
                })
                .collect()
        };
        let raw = resolved.media_lines(&opts.media);
        let skip = usize::from(resolved.leading_gap(None));
        let slice = &raw[skip..];
        let has_nested_fence =
            block.kind != BlockKind::Code && slice.iter().any(|row| row.code_block.is_some());
        if has_nested_fence {
            let groups: Vec<&[TextRow]> = slice
                .chunk_by(|a, b| {
                    a.code_block.as_ref().map(Arc::as_ptr) == b.code_block.as_ref().map(Arc::as_ptr)
                })
                .collect();
            let total = groups.len();
            let root_id: Arc<str> = sub_id(prefix, block.id, 0).into();
            let mut items = Vec::with_capacity(total);
            let mut prev_end = resolved.base.min(block.range.end);
            for seg in 0..total {
                let group = groups[seg];
                let code_block = group[0].code_block.clone();
                let is_code = code_block.is_some();
                let start_byte = if seg == 0 {
                    block.range.start
                } else {
                    prev_end
                };
                let end_byte = if seg + 1 == total {
                    block.range.end
                } else {
                    groups[seg + 1]
                        .iter()
                        .find_map(|row| {
                            (row.offset > 0).then(|| resolved.base.saturating_add(row.offset - 1))
                        })
                        .unwrap_or(prev_end)
                        .clamp(prev_end, block.range.end)
                };
                prev_end = end_byte;
                let lines = make_lines(group);
                let has_media = lines.iter().any(|l| l.media.is_some());
                items.push(Part::prepare(
                    Item {
                        id: if seg == 0 {
                            Arc::clone(&root_id)
                        } else {
                            sub_id(prefix, block.id, seg).into()
                        },
                        parent: opts.parent.clone(),
                        gap: if seg == 0 { gap } else { 0 },
                        start_byte,
                        kind: (seg == 0).then_some(block.kind),
                        group: (seg > 0).then(|| Arc::clone(&root_id)),
                        group_end_byte: (seg == 0 && total > 1).then_some(block.range.end),
                        end_byte,
                        code: is_code,
                        code_block,
                        words: !is_code,
                        has_media,
                        table: None,
                        lines,
                        ..Default::default()
                    },
                    width,
                    &opts.extra,
                    opts.defer_layout,
                    block.revision,
                    target.clone(),
                )?);
            }
            return Ok(items);
        }
        let code_block = (block.kind == BlockKind::Code)
            .then(|| slice.iter().find_map(|row| row.code_block.clone()))
            .flatten();
        let mut lines = make_lines(slice);
        if lines.is_empty() {
            lines.push(line("1".into(), TextRow::default()));
        }
        let has_media = lines.iter().any(|l| l.media.is_some());
        Ok(vec![Part::prepare(
            Item {
                id: sub_id(prefix, block.id, 0).into(),
                parent: opts.parent.clone(),
                gap,
                start_byte: block.range.start,
                kind: Some(block.kind),
                end_byte: block.range.end,
                code: block.kind == BlockKind::Code,
                code_block,
                words: block.kind != BlockKind::Code,
                has_media,
                table: None,
                lines,
                ..Default::default()
            },
            width,
            &opts.extra,
            opts.defer_layout,
            block.revision,
            target.clone(),
        )?])
    };
    let mut removed = Vec::new();
    for block_id in delta.removed {
        let count = segments.remove(&block_id).unwrap_or(1);
        for seg in 0..count {
            removed.push(sub_id(prefix, block_id, seg));
        }
    }
    let mut inserted = Vec::new();
    let mut updated = Vec::new();
    let mut offset = 0usize;
    for i in 0..blocks.blocks().len() {
        let block_id = blocks.blocks()[i].id;
        if delta.inserted.binary_search(&i).is_ok() {
            let items = prepare(i)?;
            let count = items.len();
            segments.insert(block_id, count);
            for (seg, item) in items.into_iter().enumerate() {
                inserted.push((offset + seg, item));
            }
            offset += count;
        } else if delta.updated.binary_search(&i).is_ok() {
            let items = prepare(i)?;
            let new_count = items.len();
            let old_count = segments.insert(block_id, new_count).unwrap_or(1);
            for (seg, item) in items.into_iter().enumerate() {
                if seg < old_count {
                    updated.push(item);
                } else {
                    inserted.push((offset + seg, item));
                }
            }
            for seg in new_count..old_count {
                removed.push(sub_id(prefix, block_id, seg));
            }
            offset += new_count;
        } else {
            offset += segments.get(&block_id).copied().unwrap_or(1);
        }
    }
    let mut patch = Patch {
        inserted,
        updated,
        removed,
        unmatched: vec![],
    };
    opts.track_media(&mut patch);
    Ok(patch)
}

impl Options {
    fn track_media(&mut self, patch: &mut Patch) {
        if self.media.is_empty() {
            return;
        }
        for id in &patch.removed {
            self.placements.remove(id.as_str());
        }
        for item in patch
            .updated
            .iter()
            .chain(patch.inserted.iter().map(|(_, item)| item))
        {
            if !item.has_media {
                self.placements.remove(&item.id);
                continue;
            }
            let ids = match &item.table {
                Some(table) => table
                    .media
                    .iter()
                    .filter_map(|m| m.spec.id.clone())
                    .collect(),
                None => item
                    .lines
                    .iter()
                    .filter_map(|l| l.media.as_ref()?.id.clone())
                    .collect(),
            };
            self.placements.insert(Arc::clone(&item.id), ids);
        }
        let placed: HashSet<_> = self.placements.values().flatten().collect();
        patch.unmatched = self
            .media
            .iter()
            .filter_map(|m| m.id.as_ref())
            .filter(|id| !placed.contains(id))
            .cloned()
            .collect();
    }
}

impl Patch {
    fn lua(self, lua: &Lua, index: usize) -> Result<Table> {
        let ops = lua.create_table()?;
        let wrap = |item: Item| store::prepared(lua, Rc::new(item));
        if !self.unmatched.is_empty() {
            let missing = lua.create_table()?;
            for id in self.unmatched {
                missing.set(store::media_id(lua, &id)?, true)?;
            }
            ops.set("unmatched_media", missing)?;
        }
        if !self.removed.is_empty() {
            ops.set("removed", self.removed)?;
        }
        if !self.updated.is_empty() {
            ops.set(
                "updated",
                self.updated
                    .into_iter()
                    .map(wrap)
                    .collect::<Result<Vec<_>>>()?,
            )?;
        }
        if !self.inserted.is_empty() {
            let entries = lua.create_table()?;
            for (i, item) in self.inserted {
                let entry = lua.create_table()?;
                entry.set("index", index + i)?;
                entry.set("item", wrap(item)?)?;
                entries.push(entry)?;
            }
            ops.set("inserted", entries)?;
        }
        Ok(ops)
    }
}

pub(crate) fn read_actions(
    ranges: Option<Vec<Table>>,
    offset: usize,
) -> Result<Option<Vec<TextAction>>> {
    let Some(ranges) = ranges else {
        return Ok(None);
    };
    let mut actions = vec![];
    let mut end = 0;
    for range in ranges {
        let first: usize = range.get("first")?;
        let last: usize = range.get("last")?;
        if first <= end || last < first {
            continue;
        }
        actions.push(TextAction {
            range: offset.saturating_add(first - 1)..offset.saturating_add(last),
            value: range.get::<String>("value")?.into(),
            underline: range.get("underline")?,
        });
        end = last;
    }
    Ok(Some(actions))
}

struct Edit {
    serial: u64,
    width: usize,
    text: String,
    extra: Vec<usize>,
    offset: usize,
    actions: Option<Vec<TextAction>>,
}

impl Edit {
    fn apply(&mut self, opts: &mut Options) {
        if let Some(mut changes) = self.actions.take() {
            let actions = opts.actions.get_or_insert_default();
            actions.truncate(actions.partition_point(|a| a.range.end <= self.offset));
            actions.append(&mut changes);
        }
    }
}

type Reply = std::result::Result<(u64, Patch), String>;
struct Stream {
    target: Arc<AtomicUsize>,
    send: Sender<Edit>,
    extra: Vec<usize>,
    replies: Receiver<Reply>,
    sent: u64,
    applied: u64,
}

impl Stream {
    fn submit(
        &mut self,
        width: usize,
        text: String,
        offset: usize,
        actions: Option<Vec<TextAction>>,
    ) -> Result<()> {
        self.send
            .send(Edit {
                serial: self.sent + 1,
                width,
                text,
                extra: self.extra.clone(),
                offset,
                actions,
            })
            .map_err(Error::external)?;
        self.sent += 1;
        self.target.store(width, Ordering::Relaxed);
        Ok(())
    }
    #[cfg(test)]
    fn append(&mut self, text: String) -> Result<()> {
        self.submit(self.target.load(Ordering::Relaxed), text, 0, None)
    }
    #[cfg(test)]
    fn resize(&mut self, width: u16) -> Result<()> {
        self.widths(width, vec![])
    }
    fn widths(&mut self, width: u16, extra: Vec<usize>) -> Result<()> {
        let width = usize::from(width);
        if width == 0 || extra.iter().any(|&w| w == 0 || w > 65535) {
            return Err(Error::runtime("expected a positive Markdown width"));
        }
        if width != self.target.load(Ordering::Relaxed) || extra != self.extra {
            self.extra = extra;
            self.submit(width, String::new(), 0, None)?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn new(prefix: String, width: usize) -> Result<Self> {
        Self::open(prefix, width, None, 0, false, false, vec![])
    }
    fn open(
        prefix: String,
        width: usize,
        parent: Option<String>,
        gap: u8,
        defer_layout: bool,
        disable_links: bool,
        media: Vec<naive_ui::MarkdownMedia>,
    ) -> Result<Self> {
        let target = Arc::new(AtomicUsize::new(width));
        let pending = Arc::downgrade(&target);
        let (send, rx) = mpsc::channel::<Edit>();
        let (tx, replies) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("markdown".into())
            .spawn(move || {
                let mut state = Projection::default();
                let mut previous = width;
                let mut opts = Options {
                    media,
                    defer_layout,
                    disable_links,
                    parent,
                    gap,
                    ..Default::default()
                };
                while let Ok(mut edit) = rx.recv() {
                    edit.apply(&mut opts);
                    for mut next in rx.try_iter() {
                        next.apply(&mut opts);
                        edit.extra = next.extra;
                        edit.width = next.width;
                        edit.text.push_str(&next.text);
                        edit.serial = next.serial;
                    }
                    let Edit {
                        width,
                        extra,
                        serial,
                        text,
                        ..
                    } = edit;
                    let resized = previous != width || opts.extra != extra;
                    opts.extra = extra;
                    previous = width;
                    let reply = project(
                        &mut state, &prefix, width, &text, resized, &mut opts, &pending,
                    )
                    .map(|p| (serial, p))
                    .map_err(|e| e.to_string());
                    let failed = reply.is_err();
                    if tx.send(reply).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(Error::external)?;
        Ok(Self {
            target,
            send,
            replies,
            extra: vec![],
            sent: 0,
            applied: 0,
        })
    }
}

struct Handle(Option<Stream>);
impl Handle {
    fn get(&mut self) -> Result<&mut Stream> {
        self.0
            .as_mut()
            .ok_or_else(|| Error::runtime("closed Markdown stream"))
    }
}
impl UserData for Handle {
    fn add_methods<M: mlua::UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut(
            "append",
            |_, s, (text, ranges, offset): (String, Option<Vec<Table>>, Option<usize>)| {
                let s = s.get()?;
                let offset = offset.unwrap_or_default();
                s.submit(
                    s.target.load(Ordering::Relaxed),
                    text,
                    offset,
                    read_actions(ranges, offset)?,
                )
            },
        );
        m.add_method_mut(
            "resize",
            |_, s, (width, extra): (u16, Option<Vec<usize>>)| {
                s.get()?.widths(width, extra.unwrap_or_default())
            },
        );
        m.add_method_mut("poll", |lua, s, index: usize| {
            if index == 0 || index > i32::MAX as usize {
                return Err(Error::runtime("invalid Markdown insertion index"));
            }
            let s = s.get()?;
            let ops = match s.replies.try_recv() {
                Ok(Ok((n, p))) => {
                    let ops = p.lua(lua, index)?;
                    s.applied = n;
                    Some(ops)
                }
                Ok(Err(err)) => return Err(Error::runtime(err)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    return Err(Error::runtime("Markdown worker stopped"));
                }
            };
            Ok((ops, s.sent == s.applied))
        });
        m.add_method_mut("close", |_, s, ()| {
            s.0 = None;
            Ok(())
        });
    }
}

pub(super) fn install(lua: &Lua, lent: &Table) -> Result<()> {
    lent.set(
        "markdown_blocks",
        lua.create_function(|lua, (text, opts): (String, Table)| {
            let mut options = Options {
                media: store::markdown_media(&opts)?,
                disable_links: opts.get("disable_links")?,
                gap: opts.get::<Option<u8>>("gap")?.unwrap_or_default(),
                parent: opts.get("parent")?,
                ..Default::default()
            };
            options.actions = read_actions(opts.get("actions")?, 0)?;
            let width: u16 = opts.get("width")?;
            let target = Arc::new(AtomicUsize::new(width.into()));
            project(
                &mut Projection::default(),
                &opts.get::<String>("prefix")?,
                width.max(1).into(),
                &text,
                false,
                &mut options,
                &Arc::downgrade(&target),
            )?
            .lua(lua, 1)
        })?,
    )?;
    lent.set(
        "markdown_stream",
        lua.create_function(|_, opts: Table| {
            let prefix: String = opts.get("prefix")?;
            let width: u16 = opts.get("width")?;
            if prefix.is_empty() || width == 0 {
                return Err(Error::runtime(
                    "expected Markdown block prefix and positive width",
                ));
            }
            Ok(Handle(Some(Stream::open(
                prefix,
                width.into(),
                opts.get("parent")?,
                opts.get::<Option<u8>>("gap")?.unwrap_or_default(),
                opts.get("defer_layout")?,
                opts.get("disable_links")?,
                store::markdown_media(&opts)?,
            )?)))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::ObjectLike;
    use std::time::Instant;

    #[test]
    fn code_wraps_at_cells_and_nested_markers_keep_their_tones() -> Result<()> {
        let build = |md: &str, width| {
            let patch = project(
                &mut Projection::default(),
                "m",
                width,
                md,
                false,
                &mut Options::default(),
                &Default::default(),
            )?;
            let item = Rc::new(patch.inserted.into_iter().next().unwrap().1);
            Part::build(&item, width, false, false, None, None)
        };
        let code = build("```rs\naa bbbbbb\n```", 8)?;
        assert_eq!(code.rows[0].text, "aa bbb");
        let list = build("- first\n  - second", 40)?;
        assert_eq!(list.rows[0].indent, 0);
        assert_eq!(list.source.cells(0)[0], (0..1, 0..1));
        assert_eq!(list.source.text(0), "- first");
        assert_eq!(list.source.text(1), "  - second");
        assert_eq!(
            list.source.copy(&list.source.visual(0, 10, Shape::Line)),
            "- first\n  - second"
        );
        assert!(
            list.rows
                .iter()
                .flat_map(|r| &r.spans)
                .any(|s| s.text.contains('◦') && !s.style.is_empty())
        );
        let ordered = build("10. [x] first\n11. [ ] second", 40)?;
        assert_eq!(ordered.rows[0].text, "☑ first");
        assert_eq!(ordered.source.text(0), "10. [x] first");
        assert_eq!(ordered.source.text(1), "11. [ ] second");
        assert_eq!(ordered.source.cells(0)[0], (0..1, 0..7));
        let nested = build("> - [x] [first](a) [second](b)", 10)?;
        assert_eq!(nested.source.text(0), "> - [x] first second");
        assert_eq!(nested.rows[0].text, "▎ ☑ first ");
        assert_eq!(nested.rows[1].indent, 4);
        assert_eq!(nested.rows[1].spans[0].text, "▎   ");
        let actions = &nested.item.lines[0].actions;
        assert_eq!(actions[0].range, 8..13);
        assert_eq!(actions[1].range, 14..20);
        let code = build("> ```\n> alpha beta\n> ```", 10)?;
        assert_eq!(code.source.text(0), "alpha beta");
        assert_eq!(code.rows[0].indent, 3);
        assert_eq!(code.rows[1].indent, 3);
        for prefix in ["> ", "- "] {
            let md = format!(
                "{prefix}| a | b |\n{}|---|---|\n{}| c | d |",
                prefix.replace('-', " "),
                prefix.replace('-', " ")
            );
            let table = build(&md, 40)?;
            assert!(
                table
                    .rows
                    .iter()
                    .flat_map(|r| &r.spans)
                    .any(|s| s.text.contains('┬'))
            );
        }
        Ok(())
    }

    #[test]
    fn nested_fenced_blocks_split_and_stream_without_losing_surrounding_text() -> Result<()> {
        let mut state = Projection::default();
        let mut opts = Options::default();
        let target = std::sync::Weak::new();
        let mut items: Vec<Item> = Vec::new();
        let apply = |items: &mut Vec<Item>, patch: Patch| {
            let removed: std::collections::HashSet<_> = patch.removed.into_iter().collect();
            let mut updated: HashMap<_, _> = patch
                .updated
                .into_iter()
                .map(|item| (item.id.to_string(), item))
                .collect();
            items.retain(|item| !removed.contains(item.id.as_ref()));
            for item in items.iter_mut() {
                if let Some(next) = updated.remove(item.id.as_ref()) {
                    *item = next;
                }
            }
            for (index, item) in patch.inserted {
                items.insert(index, item);
            }
        };

        let p1 = project(
            &mut state,
            "m/",
            60,
            "- before\n",
            false,
            &mut opts,
            &target,
        )?;
        apply(&mut items, p1);
        assert_eq!(items.len(), 1);
        assert!(items[0].code_block.is_none());

        let p2 = project(
            &mut state,
            "m/",
            60,
            "\n  ```mermaid\n  flowchart LR\n    A --> B\n  ```\n",
            false,
            &mut opts,
            &target,
        )?;
        apply(&mut items, p2);
        assert_eq!(items.len(), 2);
        assert!(items[0].code_block.is_none());
        let fence = items[1].code_block.as_ref().expect("nested fence segment");
        assert_eq!(&*fence.language, "mermaid");
        assert_eq!(&*fence.text, "flowchart LR\n  A --> B");

        let p3 = project(
            &mut state,
            "m/",
            60,
            "\n- after\n",
            false,
            &mut opts,
            &target,
        )?;
        apply(&mut items, p3);
        assert_eq!(items.len(), 3);
        assert!(items[0].lines.iter().any(|l| l.text.contains("before")));
        assert_eq!(&*items[1].code_block.as_ref().unwrap().language, "mermaid");
        assert!(items[2].lines.iter().any(|l| l.text.contains("after")));

        let mut media_state = Projection::default();
        let mut media_opts = Options {
            media: vec![naive_ui::MarkdownMedia {
                id: Some(naive_ui::MediaId::Integer(1)),
                url: Some("shot.png".into()),
                offset: None,
                size: (40, 20),
                bounds: (16, 4),
                action: Some("image:shot".into()),
            }],
            ..Default::default()
        };
        let mixed = "- caption ![shot](shot.png)\n\n  ```mermaid\n  A --> B\n  ```\n\n- tail\n";
        let patch = project(
            &mut media_state,
            "mix/",
            60,
            mixed,
            false,
            &mut media_opts,
            &target,
        )?;
        assert!(patch.unmatched.is_empty());
        assert_eq!(patch.inserted.len(), 3);
        assert!(patch.inserted[0].1.has_media);
        assert_eq!(
            patch.inserted[1]
                .1
                .code_block
                .as_ref()
                .map(|b| &*b.language),
            Some("mermaid")
        );
        assert!(!patch.inserted[1].1.has_media);
        assert!(
            patch.inserted[2]
                .1
                .lines
                .iter()
                .any(|l| l.text.contains("tail"))
        );
        Ok(())
    }

    #[test]
    fn snapshots_and_worker_updates_publish_kinds_and_byte_ranges() -> Result<()> {
        let lua = Lua::new();
        let api = lua.create_table()?;
        install(&lua, &api)?;
        lua.load(r##"
            local api = ...
            local text = "π\n\n# Heading\n\n```rs\nx\n```\n\n> quote\n\n- item\n\n| name |\n|---|\n| cell |\n\n---\n\n<div>text</div>"
            local kinds={"paragraph","heading","code","quote","list","table","rule","html"}
            local ops=api.markdown_blocks(text,{prefix="b",width=42})
            assert(#ops.inserted==#kinds)
            local last=0
            for i,op in ipairs(ops.inserted) do
              local b=op.item
              assert(b.kind==kinds[i] and b.start_byte >= last and b.end_byte > b.start_byte)
              assert(b.id and b.block and b.line_count and b.code==(i==3))
              last=b.end_byte
            end
            assert(ops.inserted[2].item.start_byte==4)
        "##).call::<()>(api)?;
        let mut stream = Stream::open(
            "s".into(),
            40,
            None,
            0,
            true,
            false,
            vec![naive_ui::MarkdownMedia {
                id: Some(naive_ui::MediaId::Integer(7)),
                url: Some("chart.png".into()),
                offset: None,
                size: (2, 1),
                bounds: (12, 3),
                action: None,
            }],
        )?;
        stream.append("π\n![chart](".into())?;
        let (_, first) = stream.replies.recv().unwrap().unwrap();
        assert_eq!(first.unmatched, [MediaId::Integer(7)]);
        let id = first.inserted[0].1.id.clone();
        stream.append("chart.png)".into())?;
        let (_, next) = stream.replies.recv().unwrap().unwrap();
        assert!(next.unmatched.is_empty());
        let row = &next.updated[0];
        assert_eq!(
            row.lines[1].media.as_ref().unwrap().action.as_deref(),
            Some("chart.png")
        );
        assert_eq!(row.id, id);
        assert!(row.has_media);
        assert_eq!(&*row.lines[1].media.as_ref().unwrap().alt, "chart");
        let ops = next.lua(&lua, 1)?;
        stream.append("\n\nLater".into())?;
        let (_, added) = stream.replies.recv().unwrap().unwrap();
        assert!(added.unmatched.is_empty());
        lua.load(r#"local b=(...).updated[1]
            assert(b.kind=="paragraph" and b.start_byte==0 and b.end_byte==#"π\n![chart](chart.png)")"#).call(ops)
    }

    #[test]
    fn split_stream_keeps_two_prepared_widths_and_incremental_actions() -> Result<()> {
        let mut stream = Stream::open("a:".into(), 80, None, 0, true, false, vec![])?;
        stream.widths(80, vec![44])?;
        let source = "word ".repeat(13);
        stream.submit(
            80,
            source.clone(),
            0,
            Some(vec![TextAction {
                range: 0..4,
                value: "first".into(),
                underline: true,
            }]),
        )?;
        let first = loop {
            let (n, delta) = stream.replies.recv().unwrap().unwrap();
            if n == stream.sent {
                break delta.inserted.into_iter().next().unwrap().1;
            }
        };
        let item = Rc::new(first);
        let mount = |item, width| Part::build(item, width, false, false, None, None);
        layout::WRAPS.with_borrow_mut(Vec::clear);
        assert_eq!(mount(&item, 80)?.rows.len(), 1);
        assert_eq!(mount(&item, 12)?.rows.len(), 1);
        assert_eq!(mount(&item, 44)?.rows.len(), 2);
        stream.submit(
            80,
            "done".into(),
            source.len(),
            Some(vec![TextAction {
                range: source.len()..source.len() + 4,
                value: "last".into(),
                underline: false,
            }]),
        )?;
        let (_, delta) = stream.replies.recv().unwrap().unwrap();
        let item = Rc::new(delta.updated.into_iter().next().unwrap());
        let part = mount(&item, 44)?;
        assert_eq!(part.rows.len(), 2);
        assert_eq!(&*part.item.lines[0].actions[0].value, "first");
        assert_eq!(&*part.item.lines[0].actions[1].value, "last");
        layout::WRAPS.with_borrow(|wraps| assert!(wraps.is_empty()));
        Ok(())
    }

    #[test]
    fn resolved_tables_keep_message_offsets_labels_and_links() -> Result<()> {
        let table = "|[one][r]|\n|---|\n|[two][r]|";
        let definition = "[r]: https://x";
        for md in [
            format!("{table}\n\n{definition}"),
            format!("{definition}\n\n{table}"),
        ] {
            let (full, expected) = TableBlock::from_source(&md, None, &[])?;
            let mut state = Projection::default();
            let patch = project(
                &mut state,
                "msg:",
                80,
                &md,
                false,
                &mut Options::default(),
                &Default::default(),
            )?;
            let item = &patch.inserted[0].1;
            let resolved = item.table.as_ref().unwrap();
            for (i, label) in ["one", "two"].iter().enumerate() {
                assert_eq!(item.lines[i].text, *label);
                assert_eq!(expected[i].text, *label);
                for byte in 0..label.len() {
                    assert_eq!(
                        resolved.source_byte(i, byte),
                        Some(md.find(label).unwrap() + byte)
                    );
                    assert_eq!(resolved.source_byte(i, byte), full.source_byte(i, byte));
                }
            }
            for width in [6, 32, 80] {
                let (doc, rows) = resolved.layout(&item.lines, width, None)?;
                let (_, whole) = full.layout(&expected, width, None)?;
                assert!(
                    rows.iter()
                        .map(|r| &r.text)
                        .eq(whole.iter().map(|r| &r.text))
                );
                assert_eq!(doc.copy(&doc.visual(0, 2, Shape::Character)), "one");
                assert!(
                    rows.iter()
                        .flat_map(|r| &r.actions)
                        .any(|a| &*a.value == "https://x")
                );
            }
        }
        Ok(())
    }

    #[test]
    fn resize_keeps_published_rows_until_the_worker_replaces_them() -> Result<()> {
        let lua = Lua::new();
        let store = lua.create_userdata(Store::default())?;
        let patch = store.get::<Function>("patch")?;
        let mut stream = Stream::new("doc:".into(), 48)?;
        let apply = |revision: u64, delta: Patch| -> Result<()> {
            assert_eq!(
                patch.call::<u64>((store.clone(), revision, delta.lua(&lua, 1)?))?,
                revision + 1
            );
            Ok(())
        };
        let mount = |width: usize, old: Option<&Reader>| {
            let opts = lua.create_table()?;
            opts.set("width", width)?;
            opts.set("height", 20)?;
            Reader::mount(&*store.borrow::<Store>()?, old, opts, 1)
        };
        layout::WRAPS.with_borrow_mut(Vec::clear);
        stream.append("# T\n\nUno.\n\nDos.\n\n- one two three [four](help) five\n\n> six seven eight nine\n\n|[one][r]|\n|---|\n|two|\n\n[r]: https://x".into())?;
        let (_, initial) = stream.replies.recv().unwrap().unwrap();
        apply(0, initial)?;
        let wide = mount(48, None)?;
        assert_eq!(wide.layout.source.lines(), 7);
        assert_eq!(wide.layout.source.first_row(1), 1);
        assert_eq!(wide.layout.source.first_row(2), 3);
        assert_eq!(wide.layout.source.text(3), "- one two three four five");
        assert_eq!(wide.layout.source.text(4), "> six seven eight nine");
        assert_eq!(wide.layout.source.text(5), "one");
        stream.resize(16)?;
        let pending = mount(16, Some(&wide))?;
        for (a, b) in wide.layout.parts.iter().zip(&pending.layout.parts) {
            assert!(Arc::ptr_eq(&a.rows, &b.rows));
        }
        let (_, resized) = stream.replies.recv().unwrap().unwrap();
        assert!(resized.inserted.is_empty() && resized.removed.is_empty());
        assert_eq!(resized.updated.len(), wide.layout.parts.len());
        apply(1, resized)?;
        let narrow = mount(16, Some(&pending))?;
        let doc = &narrow.layout.source;
        assert!(doc.rows() > wide.layout.source.rows());
        let link = doc.first_row(3) + 1;
        assert_eq!(narrow.layout.row(link).1.indent, 2);
        let reader = lua.create_userdata(narrow)?;
        let key = reader.borrow::<Reader>()?.layout.key(link);
        assert_eq!(reader.call_method::<String>("link", (key, 2))?, "help");
        assert_eq!(
            reader.call_method::<Option<String>>("link", (key, 1))?,
            None
        );
        stream.resize(16)?;
        assert_eq!(stream.sent, 2);
        stream.append("\n\nlast".into())?;
        let (_, delta) = stream.replies.recv().unwrap().unwrap();
        apply(2, delta)?;
        let after = mount(16, Some(&*reader.borrow::<Reader>()?))?;
        assert_eq!(after.layout.source.text(7), "last");
        layout::WRAPS.with_borrow(|w| assert!(w.is_empty(), "{w:?}"));
        Ok(())
    }

    #[test]
    #[ignore = "Release measurement with a one MiB document and a live worker"]
    fn markdown_document_latency() -> Result<()> {
        let lua = Lua::new();
        let store = lua.create_userdata(Store::default())?;
        let patch = store.get::<Function>("patch")?;
        let opts = lua.create_table()?;
        opts.set("width", 80)?;
        opts.set("height", 20)?;
        let mut stream = Stream::new("m:".into(), 80)?;
        let mut reader: Option<Reader> = None;
        let mut times = vec![];
        let mut enqueue = vec![];
        let mut publish = vec![];
        let mut initial =
            "|[one][r]|\n|---|\n|two|\n\n[r]: https://x\n\n[open](file)\n\n".to_owned();
        initial.push_str(&("abc ".repeat(255) + "\n\n").repeat(1026));
        initial.push_str("tail");
        assert!(initial.len() >= 1 << 20);
        let mut tail = String::from("tail");
        for n in 0..=100 {
            let text = if n == 0 {
                std::mem::take(&mut initial)
            } else {
                tail.push_str(" more");
                " more".to_owned()
            };
            let start = Instant::now();
            stream.append(text)?;
            let queued = start.elapsed();
            let (serial, delta) = stream.replies.recv().unwrap().unwrap();
            assert_eq!(serial, stream.sent);
            if n != 0 {
                assert!(delta.inserted.is_empty() && delta.removed.is_empty());
                assert_eq!(delta.updated.len(), 1);
                assert_eq!(delta.updated[0].lines[0].text, tail);
            }
            let ready = Instant::now();
            let ops = delta.lua(&lua, 1)?;
            if n == 0 {
                let media:Table=lua.load(r#"return {item={id="image",lines={{id="photo",media={width_px=100,height_px=100,max_rows=6,alt="ALT"}}}}}"#).eval()?;
                ops.get::<Table>("inserted")?.push(media)?;
            }
            assert_eq!(patch.call::<u64>((store.clone(), n, ops))?, n + 1);
            let next = Reader::mount(
                &*store.borrow::<Store>()?,
                reader.as_ref(),
                opts.clone(),
                n as i64 + 1,
            )?;
            let elapsed = start.elapsed();
            if let Some(old) = &reader {
                let last = next.layout.parts.len() - 2;
                for (i, (a, b)) in old.layout.parts.iter().zip(&next.layout.parts).enumerate() {
                    assert_eq!(Rc::ptr_eq(a, b), i != last);
                }
                assert_eq!(next.layout.parts[last].source.text(0), tail);
                enqueue.push(queued);
                publish.push(ready.elapsed());
                times.push(elapsed);
            }
            reader = Some(next);
        }
        layout::WRAPS.with_borrow(|w| assert_eq!(w.len(), 1));
        for width in [34, 52, 80] {
            layout::WRAPS.with_borrow_mut(Vec::clear);
            let start = Instant::now();
            stream.resize(width)?;
            opts.set("width", width)?;
            let pending = Reader::mount(
                &*store.borrow::<Store>()?,
                reader.as_ref(),
                opts.clone(),
                200,
            )?;
            let pending_time = start.elapsed();
            let (_, delta) = stream.replies.recv().unwrap().unwrap();
            let ready = Instant::now();
            let revision = store.borrow::<Store>()?.revision;
            let ops = delta.lua(&lua, 1)?;
            assert_eq!(
                patch.call::<u64>((store.clone(), revision, ops))?,
                revision + 1
            );
            let next = Reader::mount(
                &*store.borrow::<Store>()?,
                Some(&pending),
                opts.clone(),
                300,
            )?;
            let publish_time = ready.elapsed();
            layout::WRAPS.with_borrow(|w| assert!(w.iter().all(|(id, _, _)| &**id == "image")));
            assert_eq!(
                next.layout.parts[next.layout.parts.len() - 2]
                    .source
                    .text(0),
                tail
            );
            eprintln!(
                "width={width} pending UI={pending_time:?} publish UI={publish_time:?} total={:?}",
                start.elapsed()
            );
            reader = Some(next);
        }
        for (label, mut samples) in [
            ("enqueue", enqueue),
            ("publish+verify", publish),
            ("total", times),
        ] {
            samples.sort();
            eprintln!(
                "{label} n={} median={:?} p95={:?} max={:?}",
                samples.len(),
                samples[49],
                samples[94],
                samples[99]
            );
        }
        Ok(())
    }
}
