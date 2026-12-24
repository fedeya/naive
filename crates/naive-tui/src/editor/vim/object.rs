use super::{next, prev, repeat};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn class(s: &str, i: usize) -> u8 {
    match s[i..].chars().next() {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

fn word_start(s: &str, mut i: usize, big: bool) -> usize {
    let kind = |at| class(s, at).min(if big { 1 } else { 2 });
    while i > 0 && kind(prev(s, i)) == kind(i) {
        i = prev(s, i);
    }
    i
}

pub(super) fn word_end(s: &str, mut i: usize, big: bool) -> usize {
    let kind = |at| class(s, at).min(if big { 1 } else { 2 });
    let current = kind(i);
    while i < s.len() && kind(i) == current {
        i = next(s, i);
    }
    i
}

pub(super) fn word(s: &str, i: usize, motion: char) -> usize {
    let big = motion.is_ascii_uppercase();
    match motion.to_ascii_lowercase() {
        'b' => {
            let mut p = prev(s, i);
            while p > 0 && class(s, p) == 0 {
                p = prev(s, p);
            }
            word_start(s, p, big)
        }
        'e' => {
            let mut p = next(s, i);
            while p < s.len() && class(s, p) == 0 {
                p = next(s, p);
            }
            prev(s, word_end(s, p, big))
        }
        _ => {
            let mut p = word_end(s, i, big);
            while p < s.len() && class(s, p) == 0 {
                p = next(s, p);
            }
            p
        }
    }
}

// Both operator-pending and visual mode use half-open grapheme ranges.
pub(super) fn object(
    s: &str,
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
            while to < s.len() && class(s, to) == 0 && !s[to..].starts_with('\n') {
                to = next(s, to);
            }
            if end == to {
                while from > 0 && class(s, prev(s, from)) == 0 && !s[..from].ends_with('\n') {
                    from = prev(s, from);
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
    for (pos, g) in s.grapheme_indices(true) {
        if open == close {
            if g == "\n" {
                stack.clear();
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
                    (left, next(s, pos))
                } else {
                    (next(s, left), pos)
                });
            }
        } else if g == open {
            stack.push(pos);
        }
    }
    None
}
