//! Rectangular edits use display columns on logical lines. Always include
//! an entire grapheme if either edge of the rectangle intersects it.
use super::{Kind, Source, Vim, boundary_at_or_after, end, next, start};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn column(s: &str, at: usize) -> usize {
    s[start(s, at)..at].width()
}

fn span(s: &str, row: usize, left: usize, right: usize) -> Range<usize> {
    let mut col = 0;
    let mut from = row;
    let mut to = row;
    for g in s[row..end(s, row)].graphemes(true) {
        if col >= right {
            break;
        }
        col += g.width();
        to += g.len();
        if col <= left {
            from = to;
        }
    }
    from..to
}

pub(super) fn ranges(s: &str, origin: usize, at: usize) -> Vec<Range<usize>> {
    let bounds = |i| {
        let left = column(s, i);
        (left, left + s[i..next(s, i)].width().max(1))
    };
    let (a, b) = bounds(origin);
    let (c, d) = bounds(at);
    let mut row = start(s, origin.min(at));
    let mut result = Vec::new();
    while row <= origin.max(at) {
        result.push(span(s, row, a.min(c), b.max(d)));
        row = end(s, row) + 1;
    }
    result
}

pub(super) fn copy(s: &str, ranges: &[Range<usize>]) -> String {
    ranges
        .iter()
        .map(|r| &s[r.clone()])
        .collect::<Vec<_>>()
        .join("\n")
}

// Keep an insertion on several lines in the same undo group. A motion
// returns to a single cursor. Never replicate an Enter or a control chord.
pub(super) struct Insert {
    // Preserve exact splice offsets for the next keystroke or backspace.
    // Only the visible caret follows graphemes joined across a splice.
    offsets: Vec<usize>,
    typed: String,
}

impl Vim {
    pub(super) fn block_input(&mut self, event: &super::Event) -> bool {
        use super::{Event, KeyCode, KeyEventKind, KeyModifiers};
        let mut insert = self.block_insert.take().unwrap();
        let before = insert.typed.len();
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => {}
            Event::Key(key) if key.code == KeyCode::Backspace => {
                let last = super::prev(&insert.typed, before);
                insert.typed.truncate(last);
            }
            Event::Key(key)
                if let KeyCode::Char(c) = key.code
                    && !c.is_control()
                    && (key.modifiers - KeyModifiers::SHIFT).is_empty() =>
            {
                insert.typed.push(c);
            }
            Event::Paste(text) if !text.chars().any(char::is_control) => {
                insert.typed.push_str(text)
            }
            _ => return false,
        }
        let mut text = String::new();
        let mut last = 0;
        for pos in &mut insert.offsets {
            text.push_str(&self.state.text[last..*pos]);
            last = *pos + before;
            *pos = text.len();
            text.push_str(&insert.typed);
        }
        text.push_str(&self.state.text[last..]);
        self.changes.edited |= self.state.text != text;
        self.state.text = text;
        self.state.at =
            boundary_at_or_after(&self.state.text, insert.offsets[0] + insert.typed.len());
        self.block_insert = Some(insert);
        true
    }

    pub(super) fn block_action(&mut self, op: char, origin: usize) -> bool {
        let s = &self.state.text;
        let ranges = ranges(s, origin, self.state.at);
        let first = ranges[0].start;
        let inserting = matches!(op, 'c' | 's' | 'I' | 'A');
        let put = matches!(op, 'p' | 'P');
        if !put && !matches!(op, 'I' | 'A') {
            self.copied = Some((first, ranges.last().unwrap().end));
            self.register = copy(s, &ranges);
            self.register_kind = Kind::Block;
        }
        if op == 'y' {
            self.state.at = first;
            return false;
        }
        if put && self.register.is_empty() {
            return false;
        }
        let pieces: Vec<_> = self.register.split('\n').collect();
        let mut text = String::new();
        let mut offsets = Vec::new();
        let mut last = first;
        for (index, range) in ranges.iter().enumerate() {
            text.push_str(&s[last..range.start]);
            if op == 'A' {
                text.push_str(&s[range.clone()]);
            }
            offsets.push(first + text.len());
            if op == 'I' {
                text.push_str(&s[range.clone()]);
            }
            if put {
                text.push_str(pieces[index % pieces.len()]);
            }
            last = range.end;
        }
        self.replace(first, last, &text, inserting);
        self.state.at = if inserting {
            boundary_at_or_after(&self.state.text, offsets[0])
        } else {
            self.state.text.floor_boundary(offsets[0])
        };
        if inserting {
            self.block_insert = Some(Insert {
                typed: String::new(),
                offsets,
            });
        }
        inserting
    }

    pub(super) fn put_block(&mut self, after: bool) {
        let s = &self.state.text;
        let at = self.state.at;
        let pos = if after {
            next(s, at).min(end(s, at))
        } else {
            at
        };
        let col = column(s, pos);
        let mut text = String::new();
        let mut row = start(s, at);
        let mut last = row;
        for (i, part) in self.register.split('\n').enumerate() {
            if i > 0 {
                let eol = end(s, row);
                text.push_str(&s[last..eol]);
                text.push('\n');
                row = (eol + 1).min(s.len());
                last = row;
                if eol == s.len() {
                    text.push_str(&" ".repeat(col));
                    text.push_str(part);
                    continue;
                }
            }
            let offset = span(s, row, col, col).start;
            text.push_str(&s[last..offset]);
            text.push_str(&" ".repeat(col.saturating_sub(column(s, offset))));
            text.push_str(part);
            last = offset;
        }
        self.replace(start(s, at), last, &text, false);
        self.state.at = self.state.text.floor_boundary(pos);
    }
}
