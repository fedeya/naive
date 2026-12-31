//! Vim primitives over UTF-8 byte positions. A source can be contiguous
//! or indexed by logical line with virtual newlines between adjacent lines.
pub mod buffer;
pub mod document;
pub mod search;

use naive_client::modal::{ModalAction, Op, Shape};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default, Clone, Copy, Debug)]
pub struct Cursor<'a> {
    pub at: usize,
    pub display_row: Option<usize>,
    pub layout: Option<&'a crate::DraftLayout>,
    pub goal: Option<(bool, usize)>,
    /// Rows on screen. A display-row motion stops once per page in a media
    /// block taller than this. Without it, every block is a single stop.
    pub page: Option<usize>,
    pub find: Option<(char, char)>,
}

#[derive(Clone, Debug)]
pub struct Selection {
    pub span: Range<usize>,
    pub shape: Shape,
    /// A selected stop can occupy zero bytes at the end of the byte span.
    includes_end: bool,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.span.is_empty() && !self.includes_end
    }

    fn contains_stop(&self, at: usize) -> bool {
        self.span.contains(&at) || (at == self.span.end && self.includes_end)
    }
}

pub trait Source {
    fn destination(&self, c: &mut Cursor, cmd: &ModalAction) -> Option<usize>;
    fn column(&self, p: usize) -> usize;
    fn cursor_step(&self, p: usize, forward: bool) -> usize {
        if forward {
            self.after(p)
        } else {
            self.before(p)
        }
    }
    fn normal(&self, p: usize) -> usize {
        if p == self.line_end(p) && p > self.line_start(p) {
            self.before(p)
        } else {
            p
        }
    }
    fn visual_end(&self, at: usize) -> usize {
        self.after(at)
    }
    fn visual(&self, anchor: usize, at: usize, shape: Shape) -> Selection {
        let (a, b) = (at.min(anchor), at.max(anchor));
        let span = if shape == Shape::Line {
            self.line_start(a)..self.line_end(b)
        } else if shape == Shape::Character {
            a..self.visual_end(b)
        } else {
            a..self.after(b).min(self.line_end(b))
        };
        Selection {
            includes_end: shape != Shape::Character || span.end == b,
            span,
            shape,
        }
    }

    /// Resolve a motion once, returning its operator range before clamping
    /// an exclusive end back to a normal-mode cursor.
    fn resolve(&self, c: &mut Cursor, cmd: &ModalAction) -> Option<Selection> {
        if let naive_client::modal::Target::Span {
            first,
            last,
            shape,
            inclusive,
            motion,
        } = cmd.target
        {
            let (mut a, mut b) = (first.min(last), first.max(last));
            if b > self.size() {
                return None;
            }
            c.goal = None;
            c.at = self.normal(last);
            if !inclusive {
                if a == b {
                    return None;
                }
                b = match shape {
                    Shape::Line => self.line_start(b).checked_sub(1)?,
                    Shape::Block if self.column(a) == self.column(b) => return None,
                    Shape::Block if self.column(a) > self.column(b) => {
                        a = self.before(a);
                        b
                    }
                    _ => self.before(b),
                };
                if b < a {
                    return None;
                }
            }
            if !motion {
                c.at = self.normal(b);
            }
            return Some(self.visual(a, b, shape));
        }
        let i = c.at;
        let target = cmd.target.primitive();
        let n = cmd.count.max(1);
        let goal = c.goal.take();
        let mut inclusive = false;
        let mut linewise = false;
        let dest = match target {
            "page_up" | "page_down" | "half_page_up" | "half_page_down" => {
                self.destination(c, cmd)?
            }
            "first" | "last" | "unit" | "down" | "up" | "row_down" | "row_up" => {
                linewise = !target.starts_with("row_");
                c.goal = goal;
                self.destination(c, cmd)?
            }
            "f" | "t" | "F" | "T" | "again" | "reverse" => {
                let again = cmd.argument.is_none();
                let (mut dir, arg) = if let Some(arg) = cmd.argument {
                    let pair = (target.chars().next()?, arg);
                    c.find = Some(pair);
                    pair
                } else {
                    c.find?
                };
                if target == "reverse" {
                    dir = if dir.is_uppercase() {
                        dir.to_ascii_lowercase()
                    } else {
                        dir.to_ascii_uppercase()
                    }
                }
                inclusive = dir.is_lowercase();
                find(self, i, dir, arg, n, again)?
            }
            _ if target.contains(':') => {
                let (a, b) = resolve_object(self, i, target, n)?;
                if a >= b {
                    return None;
                }
                c.at = self.before(b);
                return Some(Selection {
                    span: a..b,
                    includes_end: false,
                    shape: Shape::Character,
                });
            }
            _ => {
                inclusive = matches!(target, "end_word" | "END_WORD");
                motion(self, i, target, n)?
            }
        };
        let at = self.normal(dest);
        if cmd.action == Op::Move {
            match target {
                "left" | "back" | "BACK" if at >= i => return None,
                "right" | "word" | "WORD" | "end_word" | "END_WORD" if at <= i => return None,
                _ => {}
            }
        }
        c.at = at;
        let (a, b) = (i.min(dest), i.max(dest));
        Some(if linewise {
            self.visual(a, b, Shape::Line)
        } else {
            Selection {
                includes_end: false,
                span: a..if inclusive { self.after(b) } else { b },
                shape: Shape::Character,
            }
        })
    }

    /// Borrow contiguous pieces in source byte order, omitting virtual
    /// newlines but preserving their offsets. Both ends are grapheme stops.
    fn chunks(&self, range: Range<usize>) -> impl DoubleEndedIterator<Item = (usize, &str)>;
    fn size(&self) -> usize;
    /// Snap a byte offset to the start of its grapheme, preserving EOF.
    fn floor_boundary(&self, i: usize) -> usize;
    fn before(&self, i: usize) -> usize;
    fn after(&self, i: usize) -> usize;
    fn glyph(&self, i: usize) -> &str;
    fn line_start(&self, i: usize) -> usize;
    fn line_end(&self, i: usize) -> usize;
}

impl Source for str {
    fn column(&self, p: usize) -> usize {
        self[self.line_start(p)..p].width()
    }
    fn destination(&self, c: &mut Cursor, cmd: &ModalAction) -> Option<usize> {
        let target = cmd.target.primitive();
        let count = cmd.count.max(1);
        let goal = c.goal.take();
        let i = c.at;
        let line = start(self, i);
        let advance = |p| {
            let e = end(self, p);
            if e == self.len() { p } else { e + 1 }
        };
        let back = |p: usize| start(self, p.saturating_sub(1));
        match target {
            "unit" => return Some(repeat(line, count - 1, advance)),
            "last" if cmd.count == 0 => return Some(start(self, self.len())),
            "first" | "last" => return Some(repeat(0, count - 1, advance)),
            _ => {}
        }
        let display = target.starts_with("row_");
        let down = target.ends_with("down");
        let (text, caret, origin, dest) = if display {
            let layout = c.layout?;
            let rows = &layout.rows;
            let caret = layout.shown_byte(self, i);
            let index = rows.partition_point(|row| row.start <= caret) - 1;
            let next = if down {
                (index + count).min(rows.len() - 1)
            } else {
                index.saturating_sub(count)
            };
            (
                layout.text(self),
                caret,
                rows[index].start,
                rows[next].clone(),
            )
        } else {
            let b = if down {
                repeat(line, count, advance)
            } else {
                repeat(line, count, back)
            };
            (self, i, line, b..end(self, b))
        };
        if origin == dest.start {
            return None;
        }
        let x = goal
            .filter(|g| g.0 == display)
            .map_or_else(|| text[origin..caret].width(), |g| g.1);
        c.goal = Some((display, x));
        let mut col = 0;
        let mut at = dest.start;
        for (offset, g) in text[dest.clone()].grapheme_indices(true) {
            at = dest.start + offset;
            col += g.width();
            if col > x {
                break;
            }
        }
        Some(if display {
            c.layout?.source_byte(self, at)
        } else {
            at
        })
    }
    fn chunks(&self, range: Range<usize>) -> impl DoubleEndedIterator<Item = (usize, &str)> {
        std::iter::once((range.start, &self[range]))
    }
    fn size(&self) -> usize {
        self.len()
    }
    fn floor_boundary(&self, i: usize) -> usize {
        if i >= self.len() {
            return self.len();
        }
        prev(self, self.ceil_char_boundary(i + 1))
    }
    fn before(&self, i: usize) -> usize {
        prev(self, i)
    }
    fn after(&self, i: usize) -> usize {
        next(self, i)
    }
    fn glyph(&self, i: usize) -> &str {
        &self[i..next(self, i)]
    }
    fn line_start(&self, i: usize) -> usize {
        start(self, i)
    }
    fn line_end(&self, i: usize) -> usize {
        end(self, i)
    }
}

pub fn motion(s: &(impl Source + ?Sized), i: usize, target: &str, count: usize) -> Option<usize> {
    Some(match target {
        "left" => {
            let a = s.line_start(i);
            repeat(i, count, |p| s.cursor_step(p, false).max(a))
        }
        "right" => {
            let b = s.line_end(i);
            repeat(i, count, |p| s.cursor_step(p, true).min(b))
        }
        "start" => s.line_start(i),
        "nonblank" => {
            let mut p = s.line_start(i);
            let end = s.line_end(i);
            while p < end && class(s, p) == 0 {
                p = s.after(p);
            }
            p
        }
        "end" => s.line_end(i),
        _ => word_motion(s, i, target, count)?,
    })
}

pub fn find(
    s: &(impl Source + ?Sized),
    at: usize,
    motion: char,
    target: char,
    count: usize,
    again: bool,
) -> Option<usize> {
    let forward = motion.is_lowercase();
    let till = matches!(motion, 't' | 'T');
    let mut pos = at;
    let boundary = if forward {
        s.line_end(at)
    } else {
        s.line_start(at)
    };
    for n in 0..count {
        loop {
            if pos == boundary {
                return None;
            }
            pos = s.cursor_step(pos, forward);
            if forward && pos == boundary {
                return None;
            }
            if again && till && n == 0 && s.cursor_step(pos, !forward) == at {
                continue;
            }
            if s.glyph(pos).starts_with(target) {
                break;
            }
        }
    }
    if till {
        pos = s.cursor_step(pos, !forward);
    }
    Some(pos)
}

pub fn prev(s: &str, i: usize) -> usize {
    s[..i]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(p, _)| p)
}

pub fn next(s: &str, i: usize) -> usize {
    i + s[i..].graphemes(true).next().map_or(0, str::len)
}

pub fn start(s: &str, i: usize) -> usize {
    s[..i].rfind('\n').map_or(0, |p| p + 1)
}

pub fn end(s: &str, i: usize) -> usize {
    s[i..].find('\n').map_or(s.len(), |p| i + p)
}

pub fn repeat(mut i: usize, count: usize, motion: impl Fn(usize) -> usize) -> usize {
    for _ in 0..count {
        let next = motion(i);
        if i == next {
            break;
        }
        i = next;
    }
    i
}

pub fn word_motion(
    s: &(impl Source + ?Sized),
    i: usize,
    target: &str,
    count: usize,
) -> Option<usize> {
    let kind = match target {
        "word" => 'w',
        "WORD" => 'W',
        "back" => 'b',
        "BACK" => 'B',
        "end_word" => 'e',
        "END_WORD" => 'E',
        _ => return None,
    };
    Some(repeat(i, count, |p| word(s, p, kind)))
}

pub fn class(s: &(impl Source + ?Sized), i: usize) -> u8 {
    match s.glyph(i).chars().next() {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

fn word_start(s: &(impl Source + ?Sized), mut i: usize, big: bool) -> usize {
    let kind = |at| class(s, at).min(if big { 1 } else { 2 });
    while i > 0 && kind(s.before(i)) == kind(i) {
        i = s.before(i);
    }
    i
}

pub fn word_end(s: &(impl Source + ?Sized), mut i: usize, big: bool) -> usize {
    let kind = |at| class(s, at).min(if big { 1 } else { 2 });
    let current = kind(i);
    while i < s.size() && kind(i) == current {
        i = s.after(i);
    }
    i
}

pub fn word(s: &(impl Source + ?Sized), i: usize, motion: char) -> usize {
    let big = motion.is_ascii_uppercase();
    match motion.to_ascii_lowercase() {
        'b' => {
            let mut p = s.before(i);
            while p > 0 && class(s, p) == 0 {
                p = s.before(p);
            }
            word_start(s, p, big)
        }
        'e' => {
            let mut p = s.after(i);
            while p < s.size() && class(s, p) == 0 {
                p = s.after(p);
            }
            s.before(word_end(s, p, big))
        }
        _ => {
            let mut p = word_end(s, i, big);
            while p < s.size() && class(s, p) == 0 {
                p = s.after(p);
            }
            p
        }
    }
}

fn block_columns(a: Range<usize>, b: Range<usize>) -> Range<usize> {
    a.start.min(b.start)..a.end.max(b.end)
}

pub fn resolve_object(
    s: &(impl Source + ?Sized),
    i: usize,
    target: &str,
    count: usize,
) -> Option<(usize, usize)> {
    let (kind, key) = target.split_once(':')?;
    object(s, i, kind == "around", key.chars().next()?, count)
}

pub fn object(
    s: &(impl Source + ?Sized),
    i: usize,
    around: bool,
    key: char,
    count: usize,
) -> Option<(usize, usize)> {
    if s.floor_boundary(i) != i {
        return None;
    }
    if matches!(key, 'w' | 'W') {
        let big = key == 'W';
        let mut from = word_start(s, i, big);
        let last = repeat(i, count - 1, |p| word(s, p, key));
        let mut to = word_end(s, last, big);
        if around {
            let end = to;
            while to < s.size() && class(s, to) == 0 && s.glyph(to) != "\n" {
                to = s.after(to);
            }
            if end == to {
                while from > 0 && class(s, s.before(from)) == 0 && s.glyph(s.before(from)) != "\n" {
                    from = s.before(from);
                }
            }
        }
        return Some((from, to));
    }
    if i >= s.size() {
        return None;
    }
    let (left, right) = match key {
        '(' | ')' | 'b' => pair(s, i, b'(', b')'),
        '[' | ']' => pair(s, i, b'[', b']'),
        '{' | '}' | 'B' => pair(s, i, b'{', b'}'),
        '<' | '>' => pair(s, i, b'<', b'>'),
        '"' | '\'' => quoted(s, i, key),
        _ => None,
    }?;
    if [left, left + 1, right, right + 1]
        .into_iter()
        .any(|p| s.floor_boundary(p) != p)
    {
        return None;
    }
    Some(if around {
        (left, right + 1)
    } else {
        (left + 1, right)
    })
}

/// Search each side once. An opener under the cursor belongs to the
/// left side, a closer to the right. Only nesting depth crosses chunks.
fn pair(s: &(impl Source + ?Sized), at: usize, open: u8, close: u8) -> Option<(usize, usize)> {
    let delimiters = |range| {
        s.chunks(range).flat_map(move |(base, text)| {
            memchr::memchr2_iter(open, close, text.as_bytes())
                .filter(move |&p| prev(text, p + 1) == p && next(text, p) == p + 1)
                .map(move |p| (base + p, text.as_bytes()[p]))
        })
    };
    let (left, start) = if s.glyph(at).as_bytes() == [open] {
        (at, at + 1)
    } else {
        (matching(delimiters(0..at).rev(), open)?, at)
    };
    let right = matching(delimiters(start..s.size()), close)?;
    Some((left, right))
}

fn matching(delimiters: impl Iterator<Item = (usize, u8)>, target: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (pos, byte) in delimiters {
        if byte != target {
            depth += 1;
        } else if depth == 0 {
            return Some(pos);
        } else {
            depth -= 1;
        }
    }
    None
}

fn quoted(s: &(impl Source + ?Sized), at: usize, quote: char) -> Option<(usize, usize)> {
    let (base, text) = s.chunks(s.line_start(at)..s.size()).next()?;
    let mut left = None;
    let mut escaped = false;
    for (offset, glyph) in text.grapheme_indices(true) {
        let p = base + offset;
        if glyph == "\n" || (p > at && left.is_none()) {
            break;
        }
        if escaped {
            escaped = false;
        } else if glyph == "\\" {
            escaped = true;
        } else if glyph.len() == 1 && glyph.starts_with(quote) {
            if let Some(start) = left.take() {
                if p >= at {
                    return Some((start, p));
                }
            } else {
                left = Some(p);
            }
        }
    }
    None
}

#[cfg(test)]
mod mapped_ranges {
    use super::*;
    use naive_client::modal::{Op, Target};

    fn span(
        source: &(impl Source + ?Sized),
        first: usize,
        last: usize,
        shape: Shape,
        inclusive: bool,
    ) -> Selection {
        let mut cmd = ModalAction::new(Op::Yank);
        cmd.target = Target::Span {
            first,
            last,
            shape,
            inclusive,
            motion: true,
        };
        source.resolve(&mut Cursor::default(), &cmd).unwrap()
    }

    #[test]
    fn reverse_ranges_use_the_high_grapheme_or_line_for_the_end_rule() {
        let draft = "a界\nsecond";
        let mut doc = document::Document::default();
        doc.append("a界".into(), 2);
        doc.append("second".into(), 2);
        for (shape, inclusive, expected) in [
            (Shape::Character, false, "a界\n"),
            (Shape::Character, true, "a界\ns"),
            (Shape::Line, false, "a界"),
            (Shape::Line, true, draft),
        ] {
            assert_eq!(&draft[span(draft, 5, 0, shape, inclusive).span], expected);
            assert_eq!(doc.copy(&span(&doc, 5, 0, shape, inclusive)), expected);
        }
        assert_eq!(doc.checked_offset(0, 2), None);
    }

    #[test]
    fn exclusive_block_omits_the_rightmost_column_on_either_line() {
        let mut doc = document::Document::default();
        doc.append("abcd".into(), 4);
        doc.append("wxyz".into(), 4);
        for (first, last) in [(0, 8), (3, 5), (8, 0)] {
            assert_eq!(
                doc.copy(&span(&doc, first, last, Shape::Block, false)),
                "abc\nwxy"
            );
        }
    }
}
