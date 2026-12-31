//! Index one immutable projection. Offsets include virtual newlines, never
//! wrap breaks. Only export materializes text across source lines.
use super::{Cursor, Selection, Source};
use naive_client::modal::{ModalAction, Shape};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) struct Line {
    base: usize,
    text: Arc<String>,
    media: Option<Arc<str>>,
    insets: [usize; 2],
    stops: Vec<(usize, usize)>,
}

impl Line {
    fn end(&self) -> usize {
        self.base + self.text.len()
    }
    fn index(&self, p: usize) -> usize {
        self.stops
            .partition_point(|&(b, _)| b <= p)
            .saturating_sub(1)
    }
    fn col(&self, p: usize) -> usize {
        self.stops[self.index(p)].1
    }
    fn at(&self, col: usize) -> usize {
        self.stops[self
            .stops
            .partition_point(|&(_, x)| x <= col)
            .saturating_sub(1)]
        .0
    }
    fn block(&self, left: usize, right: usize) -> Range<usize> {
        let end = self.stops.partition_point(|&(_, x)| x < right);
        self.at(left)..self.stops.get(end).map_or(self.end(), |stop| stop.0)
    }
}

struct Segment {
    byte: usize,
    line: usize,
    row: usize,
    index: Arc<Document>,
}

pub(super) struct Located<'a> {
    line: &'a Line,
    base: usize,
    shift: usize,
}

impl std::ops::Deref for Located<'_> {
    type Target = Line;
    fn deref(&self) -> &Line {
        self.line
    }
}

impl<'a> Located<'a> {
    pub(super) fn start(&self) -> usize {
        self.base
    }
    pub(super) fn source(&self) -> &'a str {
        &self.line.text
    }
    pub(super) fn label(&self) -> Option<&'a str> {
        self.line.media.as_deref()
    }
    pub(super) fn boundary(&self, p: usize) -> bool {
        let index = self.index(p);
        let start = self.line.stops[index].0 + self.shift;
        if start == p {
            return true;
        }
        let stop = &self.source()[start - self.base..self.line.stops[index + 1].0 - self.line.base];
        unicode_segmentation::GraphemeCursor::new(p - start, stop.len(), true).is_boundary(stop, 0)
            == Ok(true)
    }
    fn end(&self) -> usize {
        self.base + self.text.len()
    }
    fn index(&self, p: usize) -> usize {
        self.line.index(p - self.shift)
    }
    pub(super) fn col(&self, p: usize) -> usize {
        self.line.col(p - self.shift)
    }
    fn at(&self, x: usize) -> usize {
        self.shift + self.line.at(x)
    }
    fn block(&self, a: usize, b: usize) -> Range<usize> {
        let r = self.line.block(a, b);
        r.start + self.shift..r.end + self.shift
    }
}

pub type CellInterval = (Range<usize>, Range<usize>);

#[derive(Default)]
struct Mapping {
    rows: Vec<Arc<[CellInterval]>>,
    positions: Vec<Option<usize>>,
    first: Vec<usize>,
    fallback: Vec<usize>,
}

#[derive(Default)]
pub struct Document {
    mapping: Option<Box<Mapping>>,
    leading: Option<Arc<[CellInterval]>>,
    padding: usize,
    trailing: usize,
    has_mapping: bool,
    segments: Vec<Segment>,
    line_count: usize,
    row_count: usize,
    bytes: usize,
    lines: Vec<Line>,
    rows: Vec<Range<usize>>,
    #[cfg(test)]
    reads: std::sync::atomic::AtomicUsize,
}

impl Source for Document {
    fn cursor_step(&self, p: usize, forward: bool) -> usize {
        let step = |at| {
            if forward {
                self.after(at)
            } else {
                self.before(at)
            }
        };
        let mut next = step(p);
        if self.has_mapping {
            let line = self.line(p);
            while next > line.base && next < line.end() && self.separator(&line, next) {
                next = step(next);
            }
        }
        next
    }

    fn normal(&self, p: usize) -> usize {
        let line = self.line(p);
        let mut at = p;
        if self.has_mapping {
            while at < line.end() && self.separator(&line, at) {
                at += 1
            }
        }
        if at == line.end() && at > line.base && !self.mapped_position(&line, at).unwrap_or(false) {
            self.cursor_step(at, false)
        } else {
            at
        }
    }

    fn visual_end(&self, at: usize) -> usize {
        if self.line(at).media.is_some() {
            at
        } else {
            self.after(at)
        }
    }
    fn column(&self, p: usize) -> usize {
        self.line(p).col(p)
    }
    fn destination(&self, c: &mut Cursor, cmd: &ModalAction) -> Option<usize> {
        let i = c.at;
        let target = cmd.target.primitive();
        let n = cmd.count.max(1);
        let line = self.number(i);
        let last = self.line_count.checked_sub(1)?;
        let goal = c.goal.take();
        Some(match target {
            "first" | "last" | "unit" => {
                let index = match target {
                    "unit" => (line + n - 1).min(last),
                    "last" if cmd.count == 0 => last,
                    _ => (n - 1).min(last),
                };
                self.logical(index).base
            }
            "page_up" | "page_down" | "half_page_up" | "half_page_down" => {
                let height = c.page?;
                let step = if target.starts_with("half_") {
                    (height / 2).max(1)
                } else {
                    height
                };
                let row = c.display_row.unwrap_or_else(|| self.row(i));
                let down = target.ends_with("down");
                let raw = if down {
                    row.saturating_add(step).min(self.row_count - 1)
                } else {
                    row.saturating_sub(step)
                };
                let next = if self.is_stop(raw) {
                    Some(raw)
                } else {
                    let landed = self.row(self.normal(self.range(raw).start));
                    if self.is_stop(landed) && if down { landed > row } else { landed < row } {
                        Some(landed)
                    } else if down {
                        (raw..self.row_count)
                            .find(|&r| self.is_stop(r))
                            .or_else(|| ((row + 1)..raw).rev().find(|&r| self.is_stop(r)))
                    } else {
                        (0..=raw)
                            .rev()
                            .find(|&r| self.is_stop(r))
                            .or_else(|| ((raw + 1)..row).find(|&r| self.is_stop(r)))
                    }
                };
                let next = next.filter(|&next| next != row)?;
                c.display_row = Some(next);
                if let Some(cells) = self.mapped_cells(next)
                    && let Some(cell) = cells.iter().find(|cell| self.mapped_stop(next, cell))
                {
                    return self.checked_offset(next, cell.1.start);
                }
                self.range(next).start
            }
            "down" | "up" | "row_down" | "row_up" => {
                let display = target.starts_with("row_");

                let (index, max, origin) = if display {
                    let row = c
                        .display_row
                        .filter(|&r| r < self.rows() && self.range(r).start == i)
                        .unwrap_or_else(|| self.row(i));
                    (row, self.row_count - 1, self.range(row).start)
                } else {
                    (line, last, self.line_start(i))
                };
                let down = target.ends_with("down");
                let next = if display {
                    self.row_stop(index, n, down, c.page.unwrap_or(usize::MAX))
                } else if down {
                    (index + n).min(max)
                } else {
                    index.saturating_sub(n)
                };
                if next == index {
                    return None;
                }
                let col = goal.filter(|g| g.0 == display).map_or_else(
                    || {
                        if display && let Some(cells) = self.mapped_cells(index) {
                            cells
                                .iter()
                                .find(|(_, b)| b.start == i - origin || b.contains(&(i - origin)))
                                .map_or(0, |(cols, _)| cols.start)
                        } else {
                            let l = self.line(i);
                            l.col(i) - l.col(origin) + l.insets[usize::from(origin > l.base)]
                        }
                    },
                    |g| g.1,
                );
                c.goal = Some((display, col));
                if display {
                    c.display_row = Some(next);
                    if let Some(cells) = self.mapped_cells(next) {
                        let nearest = cells
                            .iter()
                            .filter(|cell| self.mapped_stop(next, cell))
                            .min_by_key(|(cols, _)| {
                                cols.start
                                    .saturating_sub(col)
                                    .max((col + 1).saturating_sub(cols.end))
                            });
                        let byte = nearest.map_or(0, |(_, bytes)| bytes.start);
                        return self.checked_offset(next, byte);
                    }
                    let r = self.range(next);
                    let l = self.line(r.start);
                    let inset = l.insets[usize::from(r.start > l.base)];
                    l.at(l.col(r.start) + col.saturating_sub(inset))
                        .min(self.before(r.end).max(r.start))
                } else {
                    self.normal(self.logical(next).at(col))
                }
            }
            _ => return None,
        })
    }
    fn chunks(&self, range: Range<usize>) -> impl DoubleEndedIterator<Item = (usize, &str)> {
        let lines = if range.is_empty() {
            0..0
        } else {
            self.number(range.start)..self.number(range.end - 1) + 1
        };
        lines.map(move |n| {
            let line = self.logical(n);
            #[cfg(test)]
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let start = range.start.max(line.base);
            let end = range.end.min(line.end());
            (start, &line.line.text[start - line.base..end - line.base])
        })
    }
    fn size(&self) -> usize {
        self.bytes
    }
    fn floor_boundary(&self, i: usize) -> usize {
        if i >= self.size() {
            return self.size();
        }
        let line = self.line(i);
        line.shift + line.stops[line.index(i)].0
    }
    fn before(&self, i: usize) -> usize {
        self.floor_boundary(i.saturating_sub(1))
    }
    fn after(&self, i: usize) -> usize {
        let l = self.line(i);
        l.stops
            .get(l.index(i) + 1)
            .map_or_else(|| (i + 1).min(self.size()), |s| l.shift + s.0)
    }
    fn glyph(&self, i: usize) -> &str {
        #[cfg(test)]
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let l = self.line(i);
        if i == l.end() {
            return if i == self.size() { "" } else { "\n" };
        }
        &l.line.text[i - l.base..l.stops[l.index(i) + 1].0 - l.line.base]
    }
    fn line_start(&self, i: usize) -> usize {
        self.line(i).base
    }
    fn line_end(&self, i: usize) -> usize {
        self.line(i).end()
    }
}

impl Document {
    /// The rows that a display-row motion crosses together. That is one text
    /// row, or up to `size` rows of a media block.
    fn page(&self, row: usize, size: usize) -> Range<usize> {
        let start = self.range(row).start;
        if self.mapped_cells(row).is_some() || self.line(start).media.is_none() {
            return row..row + 1;
        }
        let n = self.number(start);
        let first = self.first_row(n);
        let end = if n + 1 < self.line_count {
            self.first_row(n + 1)
        } else {
            self.row_count
        };
        let size = size.max(1);
        let start = first + (row - first) / size * size;
        start..start.saturating_add(size).min(end)
    }

    fn mapped_stop(&self, row: usize, (cols, bytes): &CellInterval) -> bool {
        !cols.is_empty() && self.row(self.range(row).start + bytes.start) == row
    }

    fn is_stop(&self, row: usize) -> bool {
        self.mapped_cells(row).is_none_or(|cells| {
            cells.iter().any(|cell| self.mapped_stop(row, cell))
                || self.row(self.normal(self.range(row).start)) == row
        })
    }

    /// Walk `count` stops, skipping borders and fillers. A row without
    /// cells is a stop only if the cursor of its line rests there, as on a
    /// blank or hidden line. Going up from the middle of the first stop
    /// returns to its start.
    fn row_stop(&self, from: usize, count: usize, down: bool, size: usize) -> usize {
        let mut row = from;
        for _ in 0..count {
            let page = self.page(row, size);
            let next = if down {
                (page.end..self.row_count).find(|&r| self.is_stop(r))
            } else {
                (0..page.start).rev().find(|&r| self.is_stop(r))
            };
            let Some(next) = next else {
                return if down { row } else { page.start };
            };
            row = self.page(next, size).start;
        }
        row
    }

    /// Whether no display row below this one can hold the cursor. `size` is the
    /// viewport height, which a motion uses to page through media.
    pub fn last_stop(&self, row: usize, size: usize) -> bool {
        self.row_stop(row, 1, true, size) == row
    }

    pub(super) fn separator(&self, line: &Located<'_>, at: usize) -> bool {
        if line.text.as_bytes().get(at - line.base) != Some(&b'\t') {
            return false;
        }
        self.mapped_position(line, at) == Some(false)
    }

    fn mapped_position(&self, line: &Located<'_>, at: usize) -> Option<bool> {
        let mapping = if self.segments.is_empty() {
            &self.mapping
        } else {
            &self.segments[self
                .segments
                .partition_point(|s| s.byte <= at)
                .saturating_sub(1)]
            .index
            .mapping
        };
        mapping
            .as_ref()
            .map(|m| m.positions[at - line.shift].is_some())
    }

    pub fn append(&mut self, text: String, width: usize) -> Vec<(usize, String)> {
        self.append_wrapped(text, width, false)
    }

    /// Keep separators in the source and in the row that owns their cells.
    pub fn append_wrapped(
        &mut self,
        text: String,
        width: usize,
        words: bool,
    ) -> Vec<(usize, String)> {
        self.append_display(text, width, width, words, &[])
    }

    /// Sorted, disjoint replacements each own one stop, regardless of the
    /// number of source graphemes or displayed cells.
    pub fn append_display(
        &mut self,
        text: String,
        first: usize,
        rest: usize,
        words: bool,
        replacements: &[(Range<usize>, String)],
    ) -> Vec<(usize, String)> {
        assert!(self.segments.is_empty());
        let base = self.lines.last().map_or(0, |l| l.end() + 1);
        let mut stops = Vec::new();
        let output = (&mut self.rows, &mut stops);
        let widths = (first, rest);
        let rows = if replacements.is_empty() {
            Self::wrap(
                text.grapheme_indices(true),
                widths,
                words,
                base,
                text.len(),
                output,
            )
        } else {
            let mut from = 0;
            let glyphs = replacements
                .iter()
                .map(Some)
                .chain([None])
                .flat_map(|replacement| {
                    let start = from;
                    let end = replacement.map_or(text.len(), |(bytes, _)| bytes.start);
                    let atom = replacement.map(|(bytes, display)| {
                        from = bytes.end;
                        (end, display.as_str())
                    });
                    text[start..end]
                        .grapheme_indices(true)
                        .map(move |(i, g)| (start + i, g))
                        .chain(atom)
                });
            Self::wrap(glyphs, widths, words, base, text.len(), output)
        };
        self.lines.push(Line {
            base,
            text: Arc::new(text),
            media: None,
            insets: [rest.saturating_sub(first), first.saturating_sub(rest)],
            stops,
        });
        self.line_count = self.lines.len();
        self.row_count = self.rows.len();
        self.bytes = self.lines.last().map_or(0, Line::end);
        rows
    }

    fn wrap<'a>(
        glyphs: impl Iterator<Item = (usize, &'a str)>,
        (first, rest): (usize, usize),
        words: bool,
        base: usize,
        len: usize,
        (ranges, stops): (&mut Vec<Range<usize>>, &mut Vec<(usize, usize)>),
    ) -> Vec<(usize, String)> {
        let mut width = first;
        let mut boundary = None;
        let mut space = false;
        let mut rows = Vec::new();
        let (mut start, mut col, mut x) = (0, 0, 0);
        let mut display = String::new();
        for (b, g) in glyphs {
            if space {
                boundary = Some((b, display.len(), x));
            }
            let mut w = if g == "\t" {
                crate::text::tab_width(col, width)
            } else {
                g.width().max(1)
            };
            if x > 0 && x + w > width {
                width = rest;
                let (end, cut, cells) = boundary
                    .take()
                    .filter(|&(_, _, cells)| g != " " && x - cells + w <= width)
                    .unwrap_or((b, display.len(), x));
                ranges.push(base + start..base + end);
                let rest = display.split_off(cut);
                rows.push((start, std::mem::replace(&mut display, rest)));
                start = end;
                x -= cells;
            }
            stops.push((base + b, col));
            if g == "\t" {
                w = w.min(width);
                display.push_str(&crate::TAB[..w])
            } else if g.width() == 0 || w > width || g.chars().any(char::is_control) {
                w = 1;
                display.push('�')
            } else {
                display.push_str(g)
            }
            x += w;
            col += w;
            space = words && g == " " && x > 1;
        }
        stops.push((base + len, col));
        ranges.push(base + start..base + len);
        rows.push((start, display));
        rows
    }

    /// Append a logical line of a mapped block. Each visual row can visit
    /// several disjoint line-relative byte ranges, in any display order.
    /// The first row showing a byte is its motion target. A position with no
    /// visible cells uses the fallback row within this line.
    pub fn append_mapped(&mut self, text: String, rows: Vec<Vec<CellInterval>>, fallback: usize) {
        assert!(fallback < rows.len() && self.segments.is_empty());
        let base = self.lines.last().map_or(0, |l| l.end() + 1);
        self.has_mapping = true;
        let mapping = self.mapping.get_or_insert_with(Default::default);
        assert_eq!(mapping.rows.len(), self.rows.len());
        mapping.first.push(self.rows.len());
        mapping.fallback.push(self.rows.len() + fallback);
        mapping.positions.resize(base + text.len() + 1, None);
        for cells in rows {
            for (_, bytes) in &cells {
                mapping.positions[base + bytes.start].get_or_insert(self.rows.len());
            }
            self.rows.push(base..base + text.len());
            mapping.rows.push(cells.into());
        }
        let mut col = 0;
        let mut stops = Vec::new();
        for (byte, g) in text.grapheme_indices(true) {
            stops.push((base + byte, col));
            col += g.width().max(1);
        }
        self.bytes = base + text.len();
        stops.push((self.bytes, col));
        self.lines.push(Line {
            base,
            text: Arc::new(text),
            stops,
            media: None,
            insets: [0; 2],
        });
        self.line_count = self.lines.len();
        self.row_count = self.rows.len();
    }

    /// Add unmapped rows above a leaf without changing logical lines or byte offsets.
    pub fn prepend_fillers(&mut self, count: usize) {
        assert!(self.segments.is_empty() && !self.rows.is_empty());
        self.rows.splice(..0, std::iter::repeat_n(0..0, count));
        self.row_count += count;
        self.has_mapping = true;
        self.leading = Some(Arc::default());
        self.padding += count;
        if let Some(m) = &mut self.mapping {
            for row in m
                .first
                .iter_mut()
                .chain(&mut m.fallback)
                .chain(m.positions.iter_mut().flatten())
            {
                *row += count;
            }
        }
    }

    /// Add an unmapped row below a finished leaf without changing its logical end.
    pub fn append_filler(&mut self) {
        assert!(self.segments.is_empty() && !self.rows.is_empty());
        self.rows.push(self.bytes..self.bytes);
        self.row_count += 1;
        self.has_mapping = true;
        self.leading.get_or_insert_with(Default::default);
        self.trailing += 1;
    }

    pub fn mapped_cells(&self, row: usize) -> Option<&Arc<[CellInterval]>> {
        if !self.has_mapping {
            return None;
        }
        if self.segments.is_empty() {
            let row = if self.leading.is_some() {
                if row < self.padding || row >= self.row_count - self.trailing {
                    return self.leading.as_ref();
                }
                row - self.padding
            } else {
                row
            };
            return Some(&self.mapping.as_ref()?.rows[row]);
        }
        let (i, start, _) = self.segment(row);
        self.segments[i].index.mapped_cells(row - start)
    }

    pub fn selected_bytes(&self, row: usize, sel: &Selection) -> Option<Range<usize>> {
        let line = self.line(self.range(row).start);
        if line.end() < sel.span.start || line.base > sel.span.end {
            return None;
        }
        let part = self.slice(&line, sel);
        Some(part.start - line.base..part.end - line.base)
    }

    pub fn append_media(&mut self, alt: Arc<str>, height: usize) {
        assert!(height > 0 && self.segments.is_empty());
        let base = self.lines.last().map_or(0, |l| l.end() + 1);
        self.rows.extend(std::iter::repeat_n(base..base, height));
        self.lines.push(Line {
            base,
            text: Arc::default(),
            media: Some(alt),
            insets: [0; 2],
            stops: vec![(base, 0)],
        });
        self.line_count = self.lines.len();
        self.row_count = self.rows.len();
        self.bytes = base;
    }

    /// Reuse a wrapped line when earlier placeholders change height.
    pub fn append_indexed(&mut self, other: &Self, number: usize) -> Option<()> {
        let line = other.lines.get(number)?;
        let base = self.lines.last().map_or(0, |l| l.end() + 1);
        let shift = |offset: usize| base + (offset - line.base);
        if other.mapping.is_some() || self.mapping.is_some() {
            return None;
        }
        let first = other.row(line.base);
        let last = other.rows[..other.row_count - other.trailing]
            .partition_point(|r| r.start <= line.end())
            .saturating_sub(1);
        self.rows.extend(
            other.rows[first..=last]
                .iter()
                .map(|r| shift(r.start)..shift(r.end)),
        );
        self.lines.push(Line {
            base,
            text: Arc::clone(&line.text),
            media: line.media.clone(),
            insets: line.insets,
            stops: line
                .stops
                .iter()
                .map(|&(byte, col)| (shift(byte), col))
                .collect(),
        });
        self.line_count = self.lines.len();
        self.row_count = self.rows.len();
        self.bytes = base + line.text.len();
        Some(())
    }

    pub fn joined(items: impl Iterator<Item = Arc<Self>>) -> Self {
        let mut doc = Self::default();
        doc.segments.reserve(items.size_hint().0);
        for index in items {
            assert!(index.segments.is_empty() && !index.lines.is_empty());
            let byte = doc.bytes + usize::from(doc.line_count > 0);
            let line = doc.line_count;
            let row = doc.row_count;
            doc.bytes = byte + index.bytes;
            doc.line_count += index.line_count;
            doc.row_count += index.row_count;
            doc.has_mapping |= index.has_mapping;
            doc.segments.push(Segment {
                byte,
                line,
                row,
                index,
            });
        }
        doc
    }
    pub fn rows(&self) -> usize {
        self.row_count
    }
    pub fn lines(&self) -> usize {
        self.line_count
    }
    pub fn text(&self, n: usize) -> &str {
        self.logical(n).line.text.as_str()
    }
    pub fn first_row(&self, n: usize) -> usize {
        if !self.segments.is_empty() {
            let s = &self.segments[self
                .segments
                .partition_point(|s| s.line <= n)
                .saturating_sub(1)];
            return s.row + s.index.first_row(n - s.line);
        }
        if let Some(m) = &self.mapping {
            return m.first[n];
        }
        self.row(self.logical(n).base)
    }
    pub fn line_number(&self, row: usize) -> usize {
        self.number(self.range(row).start)
    }
    pub fn segment(&self, row: usize) -> (usize, usize, usize) {
        if self.segments.is_empty() {
            return (0, 0, 0);
        }
        let i = self
            .segments
            .partition_point(|s| s.row <= row)
            .saturating_sub(1);
        let s = &self.segments[i];
        (i, s.row, s.line)
    }
    pub fn segment_start(&self, i: usize) -> (usize, usize) {
        self.segments.get(i).map_or((0, 0), |s| (s.row, s.line))
    }
    pub(super) fn logical(&self, n: usize) -> Located<'_> {
        let (line, shift) = if self.segments.is_empty() {
            static EMPTY: std::sync::LazyLock<Line> = std::sync::LazyLock::new(|| Line {
                base: 0,
                text: Arc::default(),
                media: None,
                insets: [0; 2],
                stops: vec![(0, 0)],
            });
            (
                if self.lines.is_empty() {
                    &*EMPTY
                } else {
                    &self.lines[n]
                },
                0,
            )
        } else {
            let s = &self.segments[self
                .segments
                .partition_point(|s| s.line <= n)
                .saturating_sub(1)];
            (&s.index.lines[n - s.line], s.byte)
        };
        Located {
            line,
            base: line.base + shift,
            shift,
        }
    }
    pub(super) fn range(&self, n: usize) -> Range<usize> {
        if self.segments.is_empty() {
            return if self.rows.is_empty() {
                0..0
            } else {
                self.rows[n].clone()
            };
        }
        let (i, row, _) = self.segment(n);
        let s = &self.segments[i];
        let r = &s.index.rows[n - row];
        s.byte + r.start..s.byte + r.end
    }
    pub fn cells(&self, row: usize) -> Vec<CellInterval> {
        if let Some(cells) = self.mapped_cells(row) {
            return cells.to_vec();
        }
        let r = self.range(row);
        let l = self.line(r.start);
        let x = l.col(r.start);
        let mut cells = Vec::new();
        for pair in l.stops[l.index(r.start)..=l.index(r.end)].windows(2) {
            let [(a, left), (b, right)] = [pair[0], pair[1]];
            cells.push((left - x..right - x, a - l.line.base..b - l.line.base));
        }
        cells
    }
    pub(super) fn number(&self, p: usize) -> usize {
        if !self.segments.is_empty() {
            let s = &self.segments[self
                .segments
                .partition_point(|s| s.byte <= p)
                .saturating_sub(1)];
            return s.line + s.index.number(p - s.byte);
        }
        self.lines
            .partition_point(|l| l.base <= p)
            .saturating_sub(1)
    }
    pub(super) fn line(&self, p: usize) -> Located<'_> {
        self.logical(self.number(p))
    }
    pub(super) fn row(&self, p: usize) -> usize {
        if self.row_count == 0 {
            return 0;
        }
        if !self.segments.is_empty() {
            let s = &self.segments[self
                .segments
                .partition_point(|s| s.byte <= p)
                .saturating_sub(1)];
            return s.row + s.index.row(p - s.byte);
        }
        if let Some(m) = &self.mapping {
            return m.positions[p].unwrap_or_else(|| m.fallback[self.number(p)]);
        }
        let last = self.rows[..self.row_count - self.trailing]
            .partition_point(|r| r.start <= p)
            .saturating_sub(1);
        if self.rows[last].is_empty() && last > self.padding && self.rows[last - 1].start == p {
            self.rows.partition_point(|r| r.start < p).max(self.padding)
        } else {
            last
        }
    }
    pub fn position(&self, p: usize) -> (usize, usize) {
        (self.row(p), p - self.line_start(p))
    }
    /// Map a styled source boundary into a rendered row after tab expansion.
    pub fn row_column(&self, row: usize, byte: usize) -> Option<usize> {
        if row >= self.row_count {
            return None;
        }
        if let Some(cells) = self.mapped_cells(row) {
            return cells
                .iter()
                .find(|(_, b)| b.start == byte)
                .map(|(cols, _)| cols.start);
        }
        let r = self.range(row);
        let line = self.line(r.start);
        let pos = self.checked_offset(row, byte)?;
        (r.start..=r.end)
            .contains(&pos)
            .then(|| line.col(pos) - line.col(r.start))
    }
    pub fn checked_offset(&self, row: usize, byte: usize) -> Option<usize> {
        if row >= self.row_count {
            return None;
        }
        let l = self.line(self.range(row).start);
        let p = l.base.checked_add(byte)?;
        (p <= l.end() && l.shift + l.stops[l.index(p)].0 == p).then_some(p)
    }
    pub fn offset(&self, row: usize, byte: usize) -> Option<usize> {
        if row >= self.row_count {
            return None;
        }
        let r = self.range(row);
        let l = self.line(r.start);
        Some(self.normal(l.shift + l.stops[l.index(l.base + byte.min(l.text.len()))].0))
    }
    fn cell(&self, p: usize) -> Range<usize> {
        let l = self.line(p);
        let i = l.index(p);
        let x = l.stops[i].1;
        x..l.stops.get(i + 1).map_or(x + 1, |s| s.1)
    }

    fn slice(&self, l: &Located<'_>, sel: &Selection) -> Range<usize> {
        let r = &sel.span;
        if sel.shape == Shape::Block {
            let a = self.cell(r.start);
            let b = self.cell(if r.end == self.line_start(r.end) {
                r.end
            } else {
                self.before(r.end)
            });
            let cols = super::block_columns(a, b);
            l.block(cols.start, cols.end)
        } else {
            r.start.max(l.base)..r.end.min(l.end())
        }
    }

    fn selects_empty_line(&self, sel: &Selection, base: usize) -> bool {
        sel.contains_stop(base)
            && (sel.shape != Shape::Block
                || self.cell(sel.span.start).start == 0
                || self.cell(sel.span.end).start == 0)
    }

    pub fn copy(&self, sel: &Selection) -> String {
        let mut out = String::new();
        let a = self.number(sel.span.start);
        let b = self.number(sel.span.end);
        for (n, i) in (a..=b).enumerate() {
            let l = self.logical(i);
            if n > 0 {
                out.push('\n')
            }
            if let Some(alt) = &l.media {
                if self.selects_empty_line(sel, l.base) {
                    out.push_str(alt);
                }
                continue;
            }
            let r = self.slice(&l, sel);
            out.push_str(&l.line.text[r.start - l.base..r.end - l.base]);
        }
        out
    }

    pub fn paint(
        &self,
        row: usize,
        at: Option<usize>,
        sel: Option<&Selection>,
    ) -> (Option<Range<usize>>, Option<Range<usize>>) {
        let r = self.range(row);
        let l = self.line(r.start);
        let x = l.col(r.start);
        let cursor = at.filter(|&p| self.row(p) == row).map(|p| {
            let c = self.cell(p);
            c.start - x..c.end - x
        });
        let marked = sel.and_then(|s| {
            if l.end() < s.span.start || l.base > s.span.end {
                return None;
            }
            let part = self.slice(&l, s);
            let a = part.start.max(r.start);
            let b = part.end.min(r.end);
            if a < b {
                Some(l.col(a) - x..l.col(b) - x)
            } else if r.is_empty() && self.selects_empty_line(s, l.base) {
                Some(0..1)
            } else {
                None
            }
        });
        (cursor, marked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vim::{motion, object};
    use naive_client::modal::{Op, Target};

    #[test]
    fn empty_document_has_no_cells_or_offsets() {
        for doc in [Document::default(), Document::joined(std::iter::empty())] {
            assert_eq!(doc.position(0), (0, 0));
            assert_eq!(doc.first_row(0), 0);
            assert_eq!(doc.segment(0), (0, 0, 0));
            assert_eq!(doc.offset(0, 0), None);
            assert_eq!(doc.text(0), "");
            assert!(doc.cells(0).is_empty());
            assert!(doc.last_stop(0, 1));
        }
    }

    #[test]
    fn segmented_sources_match_flat_offsets_cells_and_visual_exports() {
        let mut flat = Document::default();
        let mut segments = vec![];
        for lines in [["αa", ""], ["x\t界e\u{301}", "abc"], ["", "end"]] {
            let mut part = Document::default();
            for line in lines {
                flat.append(line.into(), 5);
                part.append(line.into(), 5);
            }
            segments.push(Arc::new(part));
        }
        let joined = Document::joined(segments.into_iter());
        assert_eq!(joined.size(), flat.size());
        for i in 0..=flat.size() {
            let p = flat.floor_boundary(i);
            assert_eq!(joined.floor_boundary(i), p);
            assert_eq!(joined.position(p), flat.position(p));
            assert_eq!(joined.glyph(p), flat.glyph(p));
            assert_eq!(joined.after(p), flat.after(p));
            for shape in [Shape::Character, Shape::Line, Shape::Block] {
                let sel = flat.visual(2, p, shape);
                assert_eq!(joined.copy(&sel), flat.copy(&sel));
                for row in 0..flat.rows() {
                    assert_eq!(joined.cells(row), flat.cells(row));
                    assert_eq!(
                        joined.paint(row, Some(p), Some(&sel)),
                        flat.paint(row, Some(p), Some(&sel))
                    );
                }
            }
        }
    }

    fn command(name: &str) -> ModalAction {
        ModalAction {
            target: Target::Primitive(name.into()),
            ..ModalAction::new(Op::Move)
        }
    }

    #[test]
    fn pages_use_screen_height_and_land_on_the_target_rows_first_cell() {
        let mut prose = Document::default();
        prose.append("abcdef".into(), 2);
        let mut table = Document::default();
        table.append_mapped(
            "xyz".into(),
            vec![vec![(0..1, 0..1)], vec![(0..1, 1..2)], vec![(0..1, 2..3)]],
            0,
        );
        let doc = Document::joined([prose, table].into_iter().map(Arc::new));
        let mut c = Cursor {
            page: Some(5),
            ..Default::default()
        };
        for (key, row, byte) in [
            ("half_page_down", 2, 4),
            ("half_page_down", 4, 1),
            ("page_down", 5, 2),
            ("half_page_up", 3, 0),
            ("page_up", 0, 0),
        ] {
            doc.resolve(&mut c, &command(key)).unwrap();
            assert_eq!(doc.position(c.at), (row, byte));
        }
    }

    #[test]
    fn pages_skip_unmapped_table_rows_and_borders_in_both_directions() {
        let mut table = Document::default();
        table.append_mapped("a".into(), vec![vec![], vec![(0..1, 0..1)]], 1);
        let mut body = vec![vec![(0..1, 0..1)]];
        body.extend(std::iter::repeat_n(vec![], 18));
        table.append_mapped("b".into(), body, 0);
        let mut tail = Document::default();
        tail.append("end".into(), 10);
        let doc = Document::joined([table, tail].into_iter().map(Arc::new));
        let mut c = Cursor {
            at: 0,
            display_row: Some(1),
            page: Some(10),
            ..Default::default()
        };
        let mut seen = vec![1];
        for _ in 0..8 {
            if doc.resolve(&mut c, &command("half_page_down")).is_none() {
                break;
            }
            seen.push(c.display_row.unwrap());
        }
        assert_eq!(seen, vec![1, 2, 21]);
        assert_eq!(doc.position(c.at), (21, 0));
        seen.clear();
        for _ in 0..8 {
            if doc.resolve(&mut c, &command("half_page_up")).is_none() {
                break;
            }
            seen.push(c.display_row.unwrap());
        }
        assert_eq!(seen, vec![2, 1]);
        assert_eq!(doc.position(c.at), (1, 0));
    }

    #[test]
    fn first_media_stop_excludes_the_gap_before_a_markdown_block() {
        let mut photo = Document::default();
        photo.append_media("shot".into(), 5);
        photo.prepend_fillers(2);
        photo.append_filler();
        assert_eq!(photo.position(0), (2, 0));
        assert_eq!(photo.row_stop(2, 1, true, 3), 5);
        assert_eq!(photo.row_stop(5, 1, false, 3), 2);
        let mut title = Document::default();
        title.append("Title".into(), 20);
        let doc = Document::joined([Arc::new(title), Arc::new(photo)].into_iter());
        assert_eq!(doc.row_stop(0, 1, true, 10), 3);
        assert_eq!(doc.row_stop(3, 1, false, 10), 0);
    }

    #[test]
    fn padding_stays_outside_wrapped_text_and_reused_lines() {
        let mut doc = Document::default();
        doc.append("abcd".into(), 2);
        doc.prepend_fillers(1);
        doc.append_filler();
        assert_eq!(doc.rows(), 4);
        assert_eq!(doc.position(0), (1, 0));
        assert_eq!(doc.position(4), (2, 4));
        assert_eq!(doc.row_stop(2, 1, true, usize::MAX), 2);
        assert_eq!(doc.row_stop(1, 1, false, usize::MAX), 1);
        let mut next = Document::default();
        next.append_indexed(&doc, 0).unwrap();
        assert_eq!(next.rows(), 2);
        assert_eq!(next.text(0), "abcd");
    }

    #[test]
    fn mapped_rows_keep_logical_order_across_interleaved_wraps() {
        let mut block = Document::default();
        block.append_mapped(
            "ab\t界c".into(),
            vec![
                vec![],
                vec![(2..3, 0..1), (6..8, 3..6)],
                vec![(2..3, 1..2), (6..7, 6..7)],
            ],
            1,
        );
        let mut intro = Document::default();
        intro.append("x".into(), 10);
        let doc = Document::joined([intro, block].into_iter().map(Arc::new));
        assert_eq!(doc.first_row(1), 1);
        assert_eq!(doc.position(5), (2, 3));
        assert_eq!(doc.position(3), (3, 1));
        assert_eq!(doc.row_column(2, 3), Some(6));
        assert_eq!(doc.row_column(2, 1), None);
        let selection = doc.visual(5, 3, Shape::Character);
        assert_eq!(doc.copy(&selection), "b\t界");
        assert_eq!(doc.selected_bytes(2, &selection), Some(1..6));
        let mut c = Cursor {
            at: 5,
            ..Default::default()
        };
        for (key, want) in [("left", 3), ("right", 5), ("row_down", 8), ("row_up", 5)] {
            doc.resolve(&mut c, &command(key)).unwrap();
            assert_eq!(c.at, want);
        }
    }

    #[test]
    fn cursor_steps_stop_at_grapheme_edges_but_operators_keep_the_exclusive_end() {
        fn check(source: &(impl Source + ?Sized)) {
            let mut c = Cursor::default();
            for key in ["left", "back", "BACK"] {
                assert!(source.resolve(&mut c, &command(key)).is_none(), "{key}");
            }
            let mut till = command("t");
            till.argument = Some('界');
            source.resolve(&mut c, &till).unwrap();
            assert_eq!(c.at, 0);
            source.resolve(&mut c, &command("right")).unwrap();
            assert_eq!(c.at, 3);
            for key in ["right", "word", "WORD", "end_word", "END_WORD"] {
                assert!(source.resolve(&mut c, &command(key)).is_none(), "{key}");
                let mut op = command(key);
                op.action = Op::Yank;
                assert_eq!(source.resolve(&mut c, &op).unwrap().span, 3..6, "{key}");
            }
        }
        let text = "e\u{301}界";
        let mut doc = Document::default();
        doc.append(text.into(), 10);
        check(text);
        check(&doc);
    }

    #[test]
    fn local_objects_and_jumps_read_bounded_text_in_a_warm_index() {
        let mut doc = Document::default();
        for _ in 0..20_000 {
            doc.append("Test result".into(), 40);
        }
        let mut c = Cursor::default();
        doc.resolve(&mut c, &command("last")).unwrap();
        assert_eq!(doc.reads.load(std::sync::atomic::Ordering::Relaxed), 0);
        doc.resolve(&mut c, &command("word")).unwrap();
        let range = doc.resolve(&mut c, &command("inner:w")).unwrap();
        assert_eq!(doc.copy(&range), "result");
        assert!(doc.reads.load(std::sync::atomic::Ordering::Relaxed) < 32);
    }

    #[test]
    fn indexed_lines_keep_wraps_and_grapheme_boundaries_after_a_height_change() {
        let mut original = Document::default();
        let mut expected = Document::default();
        let mut resized = Document::default();
        original.append("longer header".into(), 5);
        for doc in [&mut expected, &mut resized] {
            doc.append(String::new(), 5);
        }
        for (i, text) in ["a\t界e\u{301} two words", "", "last line"]
            .iter()
            .enumerate()
        {
            original.append_wrapped(String::from(*text), 5, true);
            expected.append_wrapped(String::from(*text), 5, true);
            resized.append_indexed(&original, i + 1).unwrap();
            assert!(Arc::ptr_eq(
                &original.lines[i + 1].text,
                &resized.lines[i + 1].text
            ));
        }
        assert_eq!(resized.rows, expected.rows);
        for at in 0..=expected.size() {
            assert_eq!(resized.before(at), expected.before(at));
            assert_eq!(resized.after(at), expected.after(at));
            assert_eq!(resized.column(at), expected.column(at));
        }
    }

    #[test]
    fn media_paint_distinguishes_inclusive_and_exclusive_endpoints() {
        let mut doc = Document::default();
        doc.append(String::new(), 40);
        doc.append_media("ALT".into(), 6);
        let blank = doc.visual(0, 0, Shape::Character);
        let both = doc.visual(0, 1, Shape::Character);
        for row in 1..=6 {
            assert_eq!(doc.paint(row, None, Some(&blank)).1, None);
            assert_eq!(doc.paint(row, None, Some(&both)).1, Some(0..1));
        }
        assert_eq!(doc.copy(&blank), "\n");
        assert_eq!(doc.copy(&both), "\nALT");
    }

    #[test]
    fn blank_character_includes_only_its_own_line_break() {
        let mut doc = Document::default();
        for text in ["a", "", "", "b", ""] {
            doc.append(text.into(), 10);
        }
        let blank = doc.visual(2, 2, Shape::Character);
        assert_eq!(doc.copy(&blank), "\n");
        assert_eq!(doc.paint(1, None, Some(&blank)).1, Some(0..1));
        assert_eq!(doc.paint(2, None, Some(&blank)).1, None);
        assert_eq!(
            doc.copy(&doc.visual(doc.size(), doc.size(), Shape::Character)),
            ""
        );
        for kind in [Shape::Line, Shape::Block] {
            assert_eq!(doc.copy(&doc.visual(2, 2, kind)), "");
        }
    }

    #[test]
    fn inline_display_shares_one_stop_across_cells_search_and_wraps() {
        use crate::vim::search::Pattern;
        let mut doc = Document::default();
        let text = "- [x] abc def ghi";
        let rows = doc.append_display(text.into(), 8, 5, true, &[(0..5, "界!".into())]);
        assert_eq!(
            rows,
            [
                (0, "界! abc ".into()),
                (10, "def ".into()),
                (14, "ghi".into())
            ]
        );
        assert_eq!(doc.cells(0)[0], (0..3, 0..5));
        assert_eq!(doc.row_column(0, 5), Some(3));
        assert_eq!(doc.after(0), 5);
        assert_eq!(doc.before(5), 0);
        assert_eq!(doc.offset(0, 3), Some(0));
        let sel = doc.visual(0, 0, Shape::Character);
        assert_eq!(doc.copy(&sel), "- [x]");
        assert_eq!(doc.paint(0, Some(0), Some(&sel)), (Some(0..3), Some(0..3)));
        for query in ["- [x]", "[x]", "- "] {
            let pattern = Pattern::new(query, false);
            assert_eq!(doc.find_from(0, &pattern, false, 1), Some((0..5, false)));
            assert_eq!(doc.matched_columns(0, &pattern, 0), [(0..3, true)]);
        }
        assert_eq!(
            doc.matched_columns(1, &Pattern::new("def", false), 0),
            [(0..3, false)]
        );
        assert_eq!(
            doc.destination(
                &mut Cursor {
                    at: 6,
                    ..Default::default()
                },
                &command("row_down")
            ),
            Some(11)
        );
        assert_eq!(doc.copy(&doc.visual(0, 14, Shape::Line)), text);
        let mut narrow = Document::default();
        let rows = narrow.append_display("ab👋cd".into(), 3, 2, true, &[(2..6, " ".into())]);
        assert_eq!(rows, [(0, "ab ".into()), (6, "cd".into())]);
    }

    #[test]
    fn word_wrap_keeps_byte_offsets_and_display_columns() {
        let mut doc = Document::default();
        let text = "one 界ab xy";
        let rows = doc.append_wrapped(text.into(), 6, true);
        assert_eq!(
            rows,
            [(0, "one ".into()), (4, "界ab ".into()), (10, "xy".into())]
        );
        assert_eq!(
            doc.position(
                doc.destination(
                    &mut Cursor {
                        at: 2,
                        ..Default::default()
                    },
                    &command("row_down")
                )
                .unwrap()
            ),
            (1, 7)
        );
        assert_eq!(doc.copy(&doc.visual(0, doc.size() - 1, Shape::Line)), text);
    }

    #[test]
    fn a_trailing_separator_does_not_push_a_fitting_word_to_the_next_row() {
        let mut doc = Document::default();
        let rows = doc.append_wrapped("one two three".into(), 7, true);
        assert_eq!(rows, [(0, "one two".into()), (7, " three".into())]);
    }

    #[test]
    fn tabs_and_graphemes_share_intervals_across_soft_wraps() {
        let mut doc = Document::default();
        let text = "a\t界e\u{301}👩‍💻";
        let rows = doc.append(text.into(), 6);
        assert_eq!(rows, [(0, "a   界".into()), (5, "e\u{301}👩‍💻".into())]);
        let sel = doc.visual(1, 5, Shape::Character);
        assert_eq!(doc.paint(0, Some(2), Some(&sel)), (Some(4..6), Some(1..6)));
        assert_eq!(doc.paint(1, Some(8), Some(&sel)), (Some(1..3), Some(0..1)));
        assert_eq!(doc.copy(&sel), "\t界e\u{301}");
        assert_eq!(doc.row_column(0, 2), Some(4));
        assert_eq!(doc.row_column(1, 8), Some(1));
        assert_eq!(doc.offset(1, 10), Some(8));
        assert_eq!(doc.before(doc.size()), 8);
    }

    #[test]
    fn vertical_goal_survives_short_lines_and_block_edges_include_whole_cells() {
        let mut doc = Document::default();
        for s in ["界abc", "x", "ab界d"] {
            doc.append(s.into(), 4);
        }
        let mut c = Cursor {
            at: 4,
            ..Default::default()
        };
        doc.resolve(&mut c, &command("down")).unwrap();
        assert_eq!(doc.position(c.at), (2, 0));
        doc.resolve(&mut c, &command("down")).unwrap();
        assert_eq!(doc.position(c.at), (3, 2));
        let block = doc.visual(4, c.at, Shape::Block);
        assert_eq!(doc.copy(&block), "ab\n\n界");
        c.at = 0;
        let range = doc.resolve(&mut c, &command("row_down")).unwrap();
        assert_eq!(doc.copy(&range), "界ab");
        assert_eq!(doc.position(c.at), (1, 5));
    }

    #[test]
    fn pair_search_stops_at_local_delimiters_and_borrows_distant_lines_once() {
        let mut doc = Document::default();
        doc.append("(".into(), 5);
        for _ in 0..20_000 {
            doc.append("x (界)".into(), 3);
        }
        doc.append(")".into(), 5);
        let at = doc.lines[10_000].base;
        assert_eq!(object(&doc, at + 3, false, '(', 1), Some((at + 3, at + 6)));
        assert!(doc.reads.load(std::sync::atomic::Ordering::Relaxed) <= 3);
        doc.reads.store(0, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(object(&doc, at, true, 'b', 1), Some((0, doc.size())));
        assert!(doc.reads.load(std::sync::atomic::Ordering::Relaxed) <= doc.lines.len() + 2);
    }

    #[test]
    fn objects_reject_cursors_inside_a_grapheme_before_slicing() {
        for text in ["(\u{301}keep)", "(👩‍💻)", "(🇦🇷)", "(\u{600}(keep))"] {
            let mut doc = Document::default();
            doc.append(text.into(), 2);
            for (start, glyph) in text.grapheme_indices(true) {
                for at in start..start + glyph.len() {
                    assert_eq!(text.floor_boundary(at), start);
                    assert_eq!(doc.floor_boundary(at), start);
                    if at != start {
                        for around in [true, false] {
                            assert_eq!(object(text, at, around, '(', 1), None);
                            assert_eq!(object(&doc, at, around, '(', 1), None);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn paired_objects_keep_byte_ranges_at_graphemes_and_virtual_newlines() {
        for (marked, key, expected) in [
            ("(a |(界) c)", '(', Some("(界)")),
            ("(a (界|) c)", ')', Some("(界)")),
            ("(a (界) |c)", 'b', Some("(a (界) c)")),
            ("[(a)\n|\n👩‍💻]", ']', Some("[(a)\n\n👩‍💻]")),
            ("{a|\n{}b}", 'B', Some("{a\n{}b}")),
            ("<|>", '<', Some("<>")),
            (
                "(a (\u{301} |e\u{301} )\u{301} z)",
                '(',
                Some("(a (\u{301} e\u{301} )\u{301} z)"),
            ),
            ("(x \u{600}(|a)", '(', Some("(x \u{600}(a)")),
            ("(x|\u{600})z)", '(', Some("(x\u{600})z)")),
            ("(x |(y)", '(', Some("(y)")),
            ("(before |(no end", '(', None),
            ("(a) |(b)", '(', Some("(b)")),
            ("(a)| (b)", '(', None),
            ("|a)", '(', None),
            ("(a)|", '(', None),
            ("|", '(', None),
            (r#""x" "a\"|b""#, '"', Some(r#""a\"b""#)),
            (r#"'a|\\' x"#, '\'', Some(r#"'a\\'"#)),
            ("'|a\\\nend'", '\'', None),
            ("'a\n|end'", '\'', None),
            ("'x' |'y'", '\'', Some("'y'")),
            ("'x|' 'y'", '\'', Some("'x'")),
            ("'x'| 'y'", '\'', None),
            ("'|a'\u{301}b'", '\'', Some("'a'\u{301}b'")),
        ] {
            let at = marked.find('|').unwrap();
            let text = marked.replace('|', "");
            let mut doc = Document::default();
            for line in text.split('\n') {
                doc.append(line.into(), 2);
            }
            for around in [true, false] {
                let want = expected.map(|pair| {
                    let left = text.find(pair).unwrap();
                    let trim = usize::from(!around);
                    (left + trim, left + pair.len() - trim)
                });
                assert_eq!(
                    object(text.as_str(), at, around, key, 1),
                    want,
                    "{marked:?}"
                );
                assert_eq!(object(&doc, at, around, key, 1), want, "{marked:?}");
            }
        }
    }

    #[test]
    fn indexed_and_contiguous_motions_and_nested_objects_agree() {
        let mut doc = Document::default();
        let text = "(alpha (beta)\n  γ界\nlast) 雪";
        for line in text.split('\n') {
            doc.append(line.into(), 5);
        }
        for (i, _) in text.grapheme_indices(true) {
            for target in [
                "word", "back", "end_word", "right", "left", "nonblank", "end",
            ] {
                assert_eq!(motion(&doc, i, target, 2), motion(text, i, target, 2));
            }
            for key in ['w', '(', 'W'] {
                assert_eq!(
                    object(&doc, i, false, key, 1),
                    object(text, i, false, key, 1)
                );
            }
        }
        let mut c = Cursor {
            at: text.find('γ').unwrap(),
            ..Default::default()
        };
        let inner = doc.resolve(&mut c, &command("inner:(")).unwrap();
        assert_eq!(doc.copy(&inner), "alpha (beta)\n  γ界\nlast");
    }
}
