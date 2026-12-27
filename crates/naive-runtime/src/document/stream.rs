use super::{
    layout::Part,
    store::{Item, SourceLine},
    table::TableBlock,
    *,
};
use naive_ui::{BlockKind, MarkdownBlocks, TextRow};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

pub(super) struct Block(pub Rc<Item>);
impl UserData for Block {}

struct Patch {
    inserted: Vec<(usize, Item)>,
    updated: Vec<Item>,
    removed: Vec<String>,
}

fn line(index: usize, row: TextRow) -> SourceLine {
    let (prefix, continuation) = row
        .logical_prefix()
        .map(|(prefix, rest)| {
            let style = row.spans().next().map_or("muted", |(_, s)| s.tone);
            let span = |text| Span {
                text,
                style: style.into(),
                ..Default::default()
            };
            (Some(span(prefix.into())), Some(span(rest)))
        })
        .unwrap_or_default();
    let inset = prefix.as_ref().map_or(0, |s| s.text.len());
    let mut skip = inset;
    let spans = row
        .spans()
        .filter_map(|(text, s)| {
            let cut = skip.min(text.len());
            skip -= cut;
            (cut < text.len()).then_some((&text[cut..], s))
        })
        .map(|(text, s)| Span {
            text: text.into(),
            style: s.tone.into(),
            bold: s.bold,
            italic: s.italic,
        })
        .collect();
    let mut byte = 0;
    let mut column = row.inset;
    let mut text = row.text;
    text.drain(..inset);
    let mut glyphs = text.graphemes(true);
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
        id: (index + 1).to_string(),
        text,
        prefix,
        continuation,
        actions,
        spans,
        ..Default::default()
    }
}

fn project(
    blocks: &mut MarkdownBlocks,
    prefix: &str,
    width: usize,
    text: &str,
    resize: bool,
    target: &std::sync::Weak<AtomicUsize>,
) -> Result<Patch> {
    let mut delta = blocks.append(text);
    if resize {
        delta.updated = (0..blocks.blocks().len())
            .filter(|i| delta.inserted.binary_search(i).is_err())
            .collect();
    }
    let id = |n| format!("{prefix}{n}");
    let prepare = |i: usize| {
        let block = &blocks.blocks()[i];
        let resolved = blocks.resolved(i);
        let gap = resolved.leading_gap(Some(width));
        let (table, lines) = if block.kind == BlockKind::Table {
            let (table, lines) = TableBlock::from_source("", Some(resolved))?;
            (Some(Box::new(table)), lines)
        } else {
            let mut lines: Vec<_> = resolved
                .lines()
                .into_iter()
                .skip(usize::from(resolved.leading_gap(None)))
                .enumerate()
                .map(|(i, r)| line(i, r))
                .collect();
            if lines.is_empty() {
                lines.push(line(0, TextRow::default()));
            }
            (None, lines)
        };
        Part::prepare(
            Item {
                id: id(block.id).into(),
                gap,
                words: true,
                table,
                lines,
                ..Default::default()
            },
            width,
            block.revision,
            target.clone(),
        )
    };
    Ok(Patch {
        inserted: delta
            .inserted
            .into_iter()
            .map(|i| Ok((i, prepare(i)?)))
            .collect::<Result<_>>()?,
        updated: delta
            .updated
            .into_iter()
            .map(prepare)
            .collect::<Result<_>>()?,
        removed: delta.removed.into_iter().map(id).collect(),
    })
}

impl Patch {
    fn lua(self, lua: &Lua, index: usize) -> Result<Table> {
        let ops = lua.create_table()?;
        let wrap = |item: Item| -> Result<Table> {
            let t = lua.create_table()?;
            t.set("id", &*item.id)?;
            t.set("block", Block(Rc::new(item)))?;
            Ok(t)
        };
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

type Reply = std::result::Result<(u64, Patch), String>;
struct Stream {
    target: Arc<AtomicUsize>,
    send: Sender<(u64, usize, String)>,
    replies: Receiver<Reply>,
    sent: u64,
    applied: u64,
}

impl Stream {
    fn submit(&mut self, width: usize, text: String) -> Result<()> {
        self.send
            .send((self.sent + 1, width, text))
            .map_err(Error::external)?;
        self.sent += 1;
        self.target.store(width, Ordering::Relaxed);
        Ok(())
    }
    fn append(&mut self, text: String) -> Result<()> {
        self.submit(self.target.load(Ordering::Relaxed), text)
    }
    fn resize(&mut self, width: u16) -> Result<()> {
        let width = usize::from(width);
        if width == 0 {
            return Err(Error::runtime("expected a positive Markdown width"));
        }
        if width != self.target.load(Ordering::Relaxed) {
            self.submit(width, String::new())?;
        }
        Ok(())
    }

    fn new(prefix: String, width: usize) -> Result<Self> {
        let target = Arc::new(AtomicUsize::new(width));
        let pending = Arc::downgrade(&target);
        let (send, rx) = mpsc::channel::<(u64, usize, String)>();
        let (tx, replies) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("markdown".into())
            .spawn(move || {
                let mut blocks = MarkdownBlocks::default();
                let mut previous = width;
                while let Ok((mut serial, mut width, mut text)) = rx.recv() {
                    for (n, w, s) in rx.try_iter() {
                        width = w;
                        text.push_str(&s);
                        serial = n;
                    }
                    let resized = previous != width;
                    previous = width;
                    let reply = project(&mut blocks, &prefix, width, &text, resized, &pending)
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
        m.add_method_mut("append", |_, s, text: String| s.get()?.append(text));
        m.add_method_mut("resize", |_, s, width: u16| s.get()?.resize(width));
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
        "markdown_stream",
        lua.create_function(|_, opts: Table| {
            let prefix: String = opts.get("prefix")?;
            let width: u16 = opts.get("width")?;
            if prefix.is_empty() || width == 0 {
                return Err(Error::runtime(
                    "expected Markdown block prefix and positive width",
                ));
            }
            Ok(Handle(Some(Stream::new(prefix, width.into())?)))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::ObjectLike;
    use std::time::Instant;

    #[test]
    fn resolved_tables_keep_message_offsets_labels_and_links() -> Result<()> {
        let table = "|[one][r]|\n|---|\n|[two][r]|";
        let definition = "[r]: https://x";
        for md in [
            format!("{table}\n\n{definition}"),
            format!("{definition}\n\n{table}"),
        ] {
            let (full, expected) = TableBlock::from_source(&md, None)?;
            let mut blocks = MarkdownBlocks::default();
            let patch = project(&mut blocks, "msg:", 80, &md, false, &Default::default())?;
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
                let (doc, rows) = resolved.layout(&item.lines, width)?;
                let (_, whole) = full.layout(&expected, width)?;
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
        assert_eq!(wide.layout.source.text(3), "one two three four five");
        assert_eq!(wide.layout.source.text(4), "six seven eight nine");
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
