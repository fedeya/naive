//! Vim primitives over UTF-8 byte positions. A source can be contiguous
//! or indexed by logical line with virtual newlines between adjacent lines.
pub mod document;

use naive_client::modal::{ModalAction, Op, Shape};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default, Clone, Copy, Debug)]
pub struct Cursor<'a> {
    pub at: usize,
    pub layout: Option<&'a crate::DraftLayout>,
    pub goal: Option<(bool, usize)>,
    pub find: Option<(char, char)>,
}

#[derive(Clone, Debug)]
pub struct Selection {
    pub span: Range<usize>,
    pub shape: Shape,
}

pub trait Source {
    fn destination(&self, c: &mut Cursor, cmd: &ModalAction) -> Option<usize>;
    fn column(&self, p: usize) -> usize;
    fn normal(&self, p: usize) -> usize {
        if p == self.line_end(p) && p > self.line_start(p) {
            self.before(p)
        } else {
            p
        }
    }
    fn visual(&self, anchor: usize, at: usize, shape: Shape) -> Selection {
        let (a, b) = (at.min(anchor), at.max(anchor));
        let span = if shape == Shape::Line {
            self.line_start(a)..self.line_end(b)
        } else if shape == Shape::Character {
            // On a blank line the character under the cursor is the newline.
            a..self.after(b)
        } else {
            a..self.after(b).min(self.line_end(b))
        };
        Selection { span, shape }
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
                let (kind, key) = target.split_once(':')?;
                let (a, b) = object(self, i, kind == "around", key.chars().next()?, n)?;
                if a >= b {
                    return None;
                }
                c.at = self.before(b);
                return Some(Selection {
                    span: a..b,
                    shape: Shape::Character,
                });
            }
            _ => {
                inclusive = matches!(target, "end_word" | "END_WORD");
                motion(self, i, target, n)?
            }
        };
        let at = self.normal(dest);
        // Only relative cursor steps need to advance. Operators still use
        // the raw endpoint, and an adjacent till can succeed in place.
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
                span: a..if inclusive { self.after(b) } else { b },
                shape: Shape::Character,
            }
        })
    }

    fn size(&self) -> usize;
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
            let index = rows.partition_point(|row| row.start <= layout.at) - 1;
            let next = if down {
                (index + count).min(rows.len() - 1)
            } else {
                index.saturating_sub(count)
            };
            (
                layout.text(self),
                layout.at,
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
    fn size(&self) -> usize {
        self.len()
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
            repeat(i, count, |p| s.before(p).max(a))
        }
        "right" => {
            let b = s.line_end(i);
            repeat(i, count, |p| s.after(p).min(b))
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
            pos = if forward { s.after(pos) } else { s.before(pos) };
            if forward && pos == boundary {
                return None;
            }
            if again && till && n == 0 && (if forward { s.before(pos) } else { s.after(pos) }) == at
            {
                continue;
            }
            if s.glyph(pos).starts_with(target) {
                break;
            }
        }
    }
    if till {
        pos = if forward { s.before(pos) } else { s.after(pos) };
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

// Both operator-pending and visual mode use half-open grapheme ranges.
pub fn object(
    s: &(impl Source + ?Sized),
    i: usize,
    around: bool,
    key: char,
    count: usize,
) -> Option<(usize, usize)> {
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
    let (open, close) = match key {
        '(' | ')' | 'b' => ("(", ")"),
        '[' | ']' => ("[", "]"),
        '{' | '}' | 'B' => ("{", "}"),
        '<' | '>' => ("<", ">"),
        '"' => ("\"", "\""),
        '\'' => ("'", "'"),
        _ => return None,
    };
    let mut stack = Vec::new();
    let mut escaped = false;
    // Scan out from the cursor for pairs. A quote needs escape parity
    // from the beginning of this line only.
    let mut from = i;
    if open == close {
        from = s.line_start(i);
    } else {
        let mut depth = 0;
        loop {
            let g = s.glyph(from);
            if g == open {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if from != i && g == close {
                depth += 1;
            }
            if from == 0 {
                return None;
            }
            from = s.before(from);
        }
    }
    while from < s.size() {
        let pos = from;
        let g = s.glyph(pos);
        from = s.after(pos);
        if open == close {
            if g == "\n" {
                return None;
            }
            if escaped {
                escaped = false;
                continue;
            }
            if g == "\\" {
                escaped = true;
                continue;
            }
        }
        if g == close && !stack.is_empty() {
            let left = stack.pop()?;
            if left <= i && i <= pos {
                return Some(if around {
                    (left, s.after(pos))
                } else {
                    (s.after(left), pos)
                });
            }
        } else if g == open {
            stack.push(pos);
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
