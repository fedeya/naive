use super::{
    layout::Part,
    store::{Item, SourceLine},
    table::TableBlock,
    *,
};
use naive_ui::{BlockKind, MarkdownBlocks, TextRow};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

pub(super) struct Block(pub Rc<Item>);
impl UserData for Block {}

struct Patch {
    inserted: Vec<(usize, Item)>,
    updated: Vec<Item>,
    removed: Vec<String>,
}

fn line(index: usize, row: TextRow) -> SourceLine {
    let spans = row
        .spans()
        .map(|(text, s)| Span {
            text: text.into(),
            style: s.tone.into(),
            bold: s.bold,
            italic: s.italic,
        })
        .collect();
    let mut byte = 0;
    let mut column = 0;
    let mut glyphs = row.text.graphemes(true);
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
        text: row.text,
        actions,
        spans,
        ..Default::default()
    }
}

fn project(blocks: &mut MarkdownBlocks, prefix: &str, width: usize, text: &str) -> Result<Patch> {
    let delta = blocks.append(text);
    let id = |n| format!("{prefix}{n}");
    let prepare = |i: usize| {
        let block = &blocks.blocks()[i];
        let resolved = blocks.resolved(i);
        let (table, lines) = if block.kind == BlockKind::Table {
            let (table, lines) = TableBlock::from_source("", Some(resolved))?;
            (Some(Box::new(table)), lines)
        } else {
            let mut lines: Vec<_> = resolved
                .lines()
                .into_iter()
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
                words: true,
                table,
                lines,
                ..Default::default()
            },
            width,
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
    send: Sender<(u64, String)>,
    replies: Receiver<Reply>,
    sent: u64,
    applied: u64,
}

impl Stream {
    fn new(prefix: String, width: usize) -> Result<Self> {
        let (send, rx) = mpsc::channel::<(u64, String)>();
        let (tx, replies) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("markdown".into())
            .spawn(move || {
                let mut blocks = MarkdownBlocks::default();
                while let Ok((mut serial, mut text)) = rx.recv() {
                    for (n, s) in rx.try_iter() {
                        text.push_str(&s);
                        serial = n;
                    }
                    let reply = project(&mut blocks, &prefix, width, &text)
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
        m.add_method_mut("append", |_, s, text: String| {
            let s = s.get()?;
            s.sent += 1;
            s.send.send((s.sent, text)).map_err(Error::external)
        });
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
            let patch = project(&mut blocks, "msg:", 80, &md)?;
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
            stream.sent += 1;
            stream.send.send((stream.sent, text)).unwrap();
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
