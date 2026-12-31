use super::*;
use std::sync::{
    Weak,
    atomic::{AtomicUsize, Ordering},
};
use store::{Item, Store};

#[cfg(test)]
thread_local! {pub(crate) static WRAPS: std::cell::RefCell<Vec<(Arc<str>,usize,usize)>>=const{std::cell::RefCell::new(Vec::new())};}

#[derive(Clone, Default)]
pub(super) struct Row {
    pub media: Vec<naive_ui::MediaSlot>,
    pub actions: Vec<TextAction>,
    pub fallback_column: usize,
    pub row_index: Option<usize>,
    pub line: usize,
    pub byte: usize,
    pub text: String,
    pub indent: usize,
    pub background_start: usize,
    pub spans: Vec<Span>,
    pub preview: bool,
}
pub(super) struct Part {
    pub item: Rc<Item>,
    pub rows: Arc<[Row]>,
    pub source: Arc<Document>,
    pub folded: bool,
    pub foldable: bool,
    children: bool,
}
fn blank(n: usize) -> Span {
    Span {
        text: " ".repeat(n),
        ..Default::default()
    }
}
fn decorate(spans: &mut Vec<Span>, decoration: &[Span], mut room: usize) {
    for span in decoration {
        let width = span.text.width();
        if width > room {
            let mut clipped = span.clone();
            for (i, glyph) in span.text.grapheme_indices(true) {
                if glyph.width() > room {
                    clipped.text.truncate(i);
                    break;
                }
                room -= glyph.width();
            }
            spans.push(clipped);
            break;
        }
        spans.push(span.clone());
        room -= width;
        if room == 0 {
            break;
        }
    }
    if room > 0 {
        spans.push(blank(room))
    }
}

type PreparedWidth = (usize, Arc<Document>, Arc<[Row]>);
pub(super) struct Ready {
    width: usize,
    other: Vec<PreparedWidth>,
    defer_layout: bool,
    revision: u64,
    target: Weak<AtomicUsize>,
    source: Arc<Document>,
    rows: Arc<[Row]>,
}
impl Ready {
    fn same_block(&self, other: &Self) -> bool {
        self.revision == other.revision && self.target.ptr_eq(&other.target)
    }
}
impl PartialEq for Ready {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self
                .other
                .iter()
                .map(|v| v.0)
                .eq(other.other.iter().map(|v| v.0))
            && self.same_block(other)
    }
}

fn gap(item: &Item, source: &mut Document, rows: &mut Vec<Row>) {
    for _ in 0..item.trailing_rows() {
        let line = source.lines() - 1;
        source.append_filler();
        rows.push(Row {
            line,
            byte: source.text(line).len(),
            ..Row::default()
        });
    }
    let leading = item.leading_rows();
    if leading > 0 {
        source.prepend_fillers(leading);
        rows.splice(..0, (0..leading).map(|_| Row::default()));
    }
}

impl Part {
    pub(super) fn content(&self) -> std::ops::Range<usize> {
        self.item.leading_rows()..self.rows.len() - self.item.trailing_rows()
    }

    pub(super) fn virtual_line(&self, offset: usize) -> Option<(&[Span], usize)> {
        let content = self.content();
        let (lines, index, owner) = if offset < content.start {
            let start = content.start - self.item.above.len();
            (&self.item.above, offset.checked_sub(start)?, content.start)
        } else {
            (
                &self.item.below,
                offset.checked_sub(content.end)?,
                content.end - 1,
            )
        };
        Some((lines.get(index)?, owner))
    }

    pub fn prepare(
        item: Item,
        width: usize,
        extra: &[usize],
        defer_layout: bool,
        revision: u64,
        target: Weak<AtomicUsize>,
    ) -> Result<Item> {
        let item = Rc::new(item);
        let Self { rows, source, .. } = Self::build(&item, width, false, false, None, None)?;
        let mut other = vec![];
        for &w in extra {
            let part = Self::build(&item, w, false, false, None, None)?;
            other.push((w, part.source, part.rows));
        }
        let mut item = Rc::into_inner(item).ok_or_else(|| Error::runtime("shared pending item"))?;
        item.ready = Some(Ready {
            other,
            defer_layout,
            revision,
            target,
            width,
            source,
            rows,
        });
        Ok(item)
    }

    pub(super) fn build(
        item: &Rc<Item>,
        width: usize,
        folded: bool,
        children: bool,
        cell: Option<(u16, u16)>,
        reuse: Option<&Self>,
    ) -> Result<Self> {
        if let Some(ready) = &item.ready
            && (!item.has_media
                || (cell.is_none()
                    && (ready.width == width || ready.other.iter().any(|v| v.0 == width))))
            && (ready.defer_layout
                || ready.other.iter().any(|v| v.0 == width)
                || ready.width == width
                || ready
                    .target
                    .upgrade()
                    .is_some_and(|w| w.load(Ordering::Relaxed) == width))
        {
            let (source, rows) = ready
                .other
                .iter()
                .find(|v| v.0 == width)
                .map_or((&ready.source, &ready.rows), |v| (&v.1, &v.2));
            return Ok(Self {
                item: Rc::clone(item),
                rows: Arc::clone(rows),
                source: Arc::clone(source),
                folded,
                foldable: false,
                children,
            });
        }
        if let Some(block) = &item.table {
            let (mut source, mut rows) = block.layout(&item.lines, width, cell)?;
            gap(item, &mut source, &mut rows);
            #[cfg(test)]
            WRAPS.with_borrow_mut(|w| w.push((Arc::clone(&item.id), item.lines.len(), 0)));
            return Ok(Self {
                item: Rc::clone(item),
                rows: rows.into(),
                source: Arc::new(source),
                folded,
                foldable: false,
                children,
            });
        }
        let mut source = Document::default();
        let mut rows = vec![];
        let mut can_fold = children || item.lines.len() > 1;
        let gutter = item
            .open
            .as_ref()
            .map_or(0, |s| s.text.width().min(width - 1));
        let show_all = if item.expanded.is_some() {
            folded
        } else {
            !folded
        };
        let count = if show_all { item.lines.len() } else { 1 };
        #[cfg(test)]
        let mut text_wraps = 0;
        for (line, l) in item.lines.iter().take(count).enumerate() {
            let l = if folded {
                l
            } else {
                item.expanded.as_deref().unwrap_or(l)
            };
            if let Some(media) = &l.media {
                let column = media.column.min(width - 1);
                let room = width
                    .saturating_sub(column)
                    .clamp(1, media.max_columns.into());
                let (columns, height) = naive_ui::Thumbnail::fit_cells(
                    media.size,
                    (room as u16, media.max_rows),
                    cell.unwrap_or((1, 2)),
                );
                source.append_media(std::sync::Arc::clone(&media.alt), height.into());
                for index in 1..=height {
                    rows.push(Row {
                        media: vec![naive_ui::MediaSlot {
                            index: line,
                            column,
                            width: columns.into(),
                            height: height.into(),
                            row: index.into(),
                        }],
                        fallback_column: column,
                        actions: media
                            .action
                            .iter()
                            .map(|value| TextAction {
                                range: column..column + usize::from(columns),
                                value: Arc::clone(value),
                                underline: false,
                            })
                            .collect(),
                        line,
                        byte: 0,
                        text: String::new(),
                        indent: 0,
                        background_start: 0,
                        spans: if index > 1 && !l.continuation.is_empty() {
                            l.continuation.clone()
                        } else {
                            l.prefix.clone()
                        },
                        preview: false,
                        row_index: Some(index.into()),
                    });
                }
                continue;
            }
            if let Some(old) = reuse {
                let first = old.source.first_row(line);
                source
                    .append_indexed(&old.source, line)
                    .ok_or_else(|| Error::runtime("missing cached line"))?;
                let height = source.rows() - rows.len();
                rows.extend_from_slice(&old.rows[first..first + height]);
                can_fold = old.foldable;
                continue;
            }
            let gutter = if line > 0 && item.expanded.is_some() {
                0
            } else {
                gutter
            };
            let available = width - gutter;
            let first_inset = store::width(&l.prefix).min(available - 1);
            let words = l.words.unwrap_or(item.words);
            let padding = usize::from(l.padding && available - first_inset > 2);
            let available = available - 2 * padding;
            let rest_inset = if l.continuation.is_empty() {
                first_inset
            } else {
                store::width(&l.continuation).min(available - 1)
            };
            let room = available - first_inset;
            let rest_room = available - rest_inset;
            let wrap = |doc: &mut Document, text: &str, width, words| {
                let count = l
                    .replacements
                    .partition_point(|(bytes, _)| bytes.end <= text.len());
                doc.append_display(
                    text.into(),
                    width,
                    rest_room,
                    words,
                    &l.replacements[..count],
                )
            };
            let mut text = l.text.as_str();
            if line > 0
                && item.expanded.is_some()
                && let Some((cut, _)) = wrap(&mut Document::default(), text, room, false).get(1)
            {
                text = &text[..*cut];
            }
            let mut suffix = None;
            if folded && let Some(end) = &item.preview {
                can_fold |= if l.replacements.is_empty() && !text.chars().any(char::is_control) {
                    text.width() > room
                } else {
                    wrap(&mut Document::default(), text, room, words).len() > 1
                };
                if can_fold {
                    suffix = Some(end);
                    let limit = room.saturating_sub(end.text.width()).max(1);
                    if let Some((cut, _)) =
                        wrap(&mut Document::default(), text, limit, words).get(1)
                    {
                        text = &text[..*cut]
                    }
                }
            }
            #[cfg(test)]
            if !text.is_empty() {
                text_wraps += 1;
            }
            let wraps = wrap(&mut source, text, room, words);
            can_fold |= item.preview.is_some() && wraps.len() > 1;
            let (mut part, mut base) = (0, 0);
            let mut iter = wraps.into_iter().peekable();
            while let Some((byte, display)) = iter.next() {
                let stop = iter.peek().map_or(text.len(), |p| p.0);
                let mut spans = vec![];
                if gutter > 0 {
                    let marker = if !can_fold {
                        item.leaf.as_ref()
                    } else if folded {
                        item.closed.as_ref()
                    } else {
                        None
                    };
                    spans.push(
                        marker
                            .or(item.open.as_ref())
                            .filter(|m| rows.is_empty() && m.text.width() <= gutter)
                            .cloned()
                            .unwrap_or_else(|| blank(gutter)),
                    );
                }
                let (inset, decoration) = if byte == 0 {
                    (first_inset, &l.prefix)
                } else {
                    (rest_inset, &l.continuation)
                };
                let indent = gutter + inset + padding;
                if inset > 0 {
                    decorate(&mut spans, decoration, inset);
                }
                if padding > 0 {
                    spans.push(blank(padding));
                }
                if let Some(fill) = &l.fill {
                    spans.push(Span {
                        text: fill.text.repeat(room),
                        ..fill.clone()
                    })
                } else {
                    let mut drawn = 0;
                    let mut column = 0;
                    while part < l.spans.len() && base < stop {
                        let run = &l.spans[part];
                        let last = base + run.text.len();
                        let finish = last.min(stop);
                        let edge = if finish == stop {
                            Some(display.len())
                        } else if l.replacements.is_empty() && display == text[byte..stop] {
                            Some(finish - byte)
                        } else {
                            source.row_column(rows.len(), finish).map(|x| {
                                for (i, g) in display[drawn..].grapheme_indices(true) {
                                    if column >= x {
                                        return drawn + i;
                                    }
                                    column += g.width()
                                }
                                display.len()
                            })
                        };
                        if let Some(edge) = edge
                            && edge > drawn
                        {
                            spans.push(Span {
                                text: display[drawn..edge].into(),
                                style: run.style.clone(),
                                background: run.background.clone(),
                                bold: run.bold,
                                italic: run.italic,
                            });
                            drawn = edge;
                        }
                        if last > stop {
                            break;
                        }
                        base = last;
                        part += 1;
                    }
                }
                if let Some(s) = suffix {
                    spans.push(s.clone())
                }
                rows.push(Row {
                    media: vec![],
                    fallback_column: 0,
                    actions: vec![],
                    line,
                    byte,
                    text: display,
                    indent,
                    background_start: if l.padding { gutter + inset } else { 0 },
                    spans,
                    preview: suffix.is_some(),
                    row_index: None,
                });
            }
        }
        #[cfg(test)]
        WRAPS.with_borrow_mut(|w| w.push((Arc::clone(&item.id), count, text_wraps)));
        gap(item, &mut source, &mut rows);
        Ok(Self {
            item: Rc::clone(item),
            rows: rows.into(),
            source: Arc::new(source),
            folded,
            foldable: item.foldable && can_fold,
            children,
        })
    }
}

pub(super) struct Layout {
    pub parts: Vec<Rc<Part>>,
    pub source: Document,
    pub ids: Rc<HashMap<Arc<str>, usize>>,
    pub hidden: HashMap<Arc<str>, Arc<str>>,
    pub revision: u64,
    pub width: usize,
    pub cell: Option<(u16, u16)>,
    pub filter: Option<Function>,
    pub token: i64,
}
impl Layout {
    pub fn build(
        store: &Store,
        prior: Option<&Self>,
        folds: &HashMap<String, bool>,
        opts: &Table,
        filter: Option<Function>,
        token: i64,
    ) -> Result<Self> {
        let width = opts.get("width")?;
        let pixels = opts.get::<Option<Table>>("cell")?;
        let cell = pixels
            .as_ref()
            .map(|c| Ok::<_, Error>((c.get("width")?, c.get("height")?)))
            .transpose()?;
        let mut parts: Vec<Rc<Part>> = Vec::with_capacity(store.items.len());
        let mut hidden = HashMap::new();
        let plain = filter.is_none() && store.parents.is_empty();
        let mut ids: HashMap<Arc<str>, usize> =
            HashMap::with_capacity(if plain { 0 } else { store.items.len() });
        let same_order = prior.is_some_and(|p| Rc::ptr_eq(&p.ids, &store.ids));
        for (i, item) in store.items.iter().enumerate() {
            if let Some(parent) = &item.parent {
                if let Some(root) = hidden.get(parent.as_str()) {
                    hidden.insert(Arc::clone(&item.id), Arc::clone(root));
                    continue;
                }
                if parts[ids[parent.as_str()]].folded {
                    hidden.insert(Arc::clone(&item.id), Arc::from(parent.as_str()));
                    continue;
                }
            }
            if let Some(f) = &filter
                && !f.call::<bool>(&*item.id)?
            {
                hidden.insert(
                    Arc::clone(&item.id),
                    item.parent
                        .as_deref()
                        .map_or_else(|| Arc::clone(&item.id), Arc::from),
                );
                continue;
            }
            let item = item.resolve(width)?;
            let folded = item.foldable && folds.get(&*item.id).copied().unwrap_or(item.folded);
            let children = store.parents.contains(&item.id);
            let cached = prior.and_then(|p| {
                if p.width != width {
                    return None;
                }
                let old = &p.parts[if same_order { i } else { *p.ids.get(&item.id)? }];
                (Rc::ptr_eq(item, &old.item) && old.folded == folded && old.children == children)
                    .then_some(old)
            });
            if !plain {
                ids.insert(Arc::clone(&item.id), parts.len());
            }
            parts.push(match cached {
                Some(old) if !item.has_media || prior.is_some_and(|p| p.cell == cell) => {
                    Rc::clone(old)
                }
                _ => Rc::new(Part::build(
                    item,
                    width,
                    folded,
                    children,
                    cell,
                    cached.map(Rc::as_ref),
                )?),
            });
        }
        let source = Document::joined(parts.iter().map(|part| Arc::clone(&part.source)));
        Ok(Self {
            ids: if plain {
                Rc::clone(&store.ids)
            } else {
                Rc::new(ids)
            },
            hidden,
            parts,
            source,
            revision: store.revision,
            width,
            cell,
            filter,
            token,
        })
    }
    pub fn row(&self, i: usize) -> (&Part, &Row) {
        let (n, start, _) = self.source.segment(i);
        let p = &self.parts[n];
        (p, &p.rows[i - start])
    }
    pub fn logical(&self, n: usize) -> (&Item, usize, &str) {
        let i = self.source.first_row(n);
        let (part, row) = self.row(i);
        (&part.item, row.line, self.source.text(n))
    }
    pub fn unchanged(&self, a: usize, old: &Self, b: usize) -> bool {
        let (p, r) = self.row(self.source.first_row(a));
        let (q, s) = old.row(old.source.first_row(b));
        self.source.text(a) == old.source.text(b)
            && r.preview == s.preview
            && p.folded == q.folded
            && p.children == q.children
            && (Rc::ptr_eq(&p.item, &q.item) && r.line == s.line
                || p.item.same_settings(&q.item) && p.item.lines[r.line] == q.item.lines[s.line])
    }
    pub fn same(&self, a: usize, old: &Self, b: usize) -> bool {
        let (x, i, s) = self.logical(a);
        let (y, j, t) = old.logical(b);
        x.id == y.id
            && x.lines[i].id == y.lines[j].id
            && s == t
            && x.lines[i].media.as_ref().map(|m| &m.alt)
                == y.lines[j].media.as_ref().map(|m| &m.alt)
            && (std::ptr::eq(x, y)
                || x.table.is_none() && y.table.is_none()
                || x.ready
                    .as_ref()
                    .zip(y.ready.as_ref())
                    .is_some_and(|(a, b)| a.same_block(b)))
            && x.lines[i].version == y.lines[j].version
    }
}
