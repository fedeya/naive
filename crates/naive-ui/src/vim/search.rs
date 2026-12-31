//! Literal search over an indexed projection. Matches start and end at grapheme
//! boundaries and never cross a line or a table cell.
use super::Source;
use super::document::{Document, Located};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    chars: Vec<char>,
    fold: bool,
    /// Bytes that can start a match. Continuation bytes never do.
    heads: [bool; 256],
}

impl Pattern {
    pub fn new(query: &str, fold: bool) -> Self {
        let chars: Vec<char> = if fold {
            query.chars().flat_map(char::to_lowercase).collect()
        } else {
            query.chars().collect()
        };
        let mut heads = [false; 256];
        if let Some(first) = chars.first() {
            heads[usize::from(first.encode_utf8(&mut [0; 4]).as_bytes()[0])] = true;
            if fold {
                heads[0xc2..].fill(true);
                if first.is_ascii() {
                    heads[usize::from(first.to_ascii_uppercase() as u8)] = true;
                }
            }
        }
        Self { chars, fold, heads }
    }

    /// Character boundaries in a byte range where a match could start.
    fn within<'a>(
        &'a self,
        text: &'a str,
        range: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = usize> + 'a {
        let from = range.start;
        let bytes = text.as_bytes()[from..range.end.max(from)]
            .iter()
            .enumerate();
        bytes
            .filter(|&(_, b)| self.heads[usize::from(*b)])
            .map(move |(i, _)| from + i)
    }

    /// The bytes that a match at the start of `text` covers.
    fn length(&self, text: &str) -> Option<usize> {
        let mut wanted = self.chars.iter();
        for (i, ch) in text.char_indices() {
            if wanted.as_slice().is_empty() {
                return (i > 0).then_some(i);
            }
            let same = if self.fold {
                ch.to_lowercase().all(|c| wanted.next() == Some(&c))
            } else {
                wanted.next() == Some(&ch)
            };
            if !same {
                return None;
            }
        }
        (wanted.as_slice().is_empty() && !text.is_empty()).then_some(text.len())
    }

    /// Whether the label of a media line has a match between graphemes.
    fn labels(&self, alt: &str) -> bool {
        let edges: Vec<usize> = alt
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([alt.len()])
            .collect();
        let edge = |i: usize| edges.binary_search(&i).is_ok();
        self.within(alt, 0..alt.len())
            .filter(|&i| edge(i))
            .any(|i| self.length(&alt[i..]).is_some_and(|n| edge(i + n)))
    }

    /// A source character supplies at least one folded character.
    fn reach(&self) -> usize {
        self.chars.len() * 4
    }
}

impl Document {
    /// Matches that start in a range of offsets within one logical line. The
    /// label of a media line counts as a single match at its only position.
    fn line_matches<'a>(
        &'a self,
        line: Located<'a>,
        within: Range<usize>,
        pattern: &'a Pattern,
    ) -> impl DoubleEndedIterator<Item = Range<usize>> + 'a {
        let base = line.start();
        let label = line
            .label()
            .is_some_and(|alt| pattern.labels(alt))
            .then_some(base..base);
        let text = line.source();
        let limit = |p: usize| p.clamp(base, base + text.len()) - base;
        let (from, to) = (limit(within.start), limit(within.end));
        label
            .into_iter()
            .filter(move |m| within.contains(&m.start))
            .chain(pattern.within(text, from..to).filter_map(move |start| {
                let end = start + pattern.length(&text[start..])?;
                let first = self.floor_boundary(base + start);
                (first >= base + from
                    && line.boundary(base + start)
                    && line.boundary(base + end)
                    && !(start..end).any(|at| self.separator(&line, base + at))
                    && (start..end).any(|at| self.visible(base, base + at)))
                .then(|| first..self.after(base + end - 1))
            }))
    }

    /// Whether a byte of the line at `base` has columns. Compact tables omit
    /// the header row and any row can lose cells that do not fit.
    fn visible(&self, base: usize, at: usize) -> bool {
        self.mapped_cells(self.row(at)).is_none_or(|cells| {
            cells
                .iter()
                .any(|(cols, bytes)| !cols.is_empty() && bytes.contains(&(at - base)))
        })
    }

    /// The nearest match that starts at or after `from`, or before it when
    /// searching backward. Continue past an end of the document.
    fn step(&self, from: usize, pattern: &Pattern, backward: bool) -> Option<Range<usize>> {
        let here = self.number(from.min(self.size()));
        let whole = 0..usize::MAX;
        if backward {
            let scan = |n, within| {
                self.line_matches(self.logical(n), within, pattern)
                    .next_back()
            };
            scan(here, 0..from)
                .or_else(|| (0..here).rev().find_map(|n| scan(n, whole.clone())))
                .or_else(|| {
                    (here..self.lines())
                        .rev()
                        .find_map(|n| scan(n, whole.clone()))
                })
        } else {
            let scan = |n, within| self.line_matches(self.logical(n), within, pattern).next();
            scan(here, from..usize::MAX)
                .or_else(|| (here + 1..self.lines()).find_map(|n| scan(n, whole.clone())))
                .or_else(|| (0..=here).find_map(|n| scan(n, whole.clone())))
        }
    }

    /// Find the match `count` steps away from an offset. Also report whether
    /// the search continued past an end of the document.
    pub fn find(
        &self,
        at: usize,
        pattern: &Pattern,
        backward: bool,
        count: usize,
    ) -> Option<(Range<usize>, bool)> {
        self.find_from(at + usize::from(!backward), pattern, backward, count)
    }

    /// Like `find`, from the boundary before the offset `from`. A match that
    /// starts there comes first going forward and last going backward.
    pub fn find_from(
        &self,
        from: usize,
        pattern: &Pattern,
        backward: bool,
        count: usize,
    ) -> Option<(Range<usize>, bool)> {
        let mut seen = vec![self.step(from, pattern, backward)?];
        while seen.len() < count {
            let last = seen.last()?.start;
            let next = self.step(last + usize::from(!backward), pattern, backward)?;
            if next.start == seen[0].start {
                return Some((seen.swap_remove((count - 1) % seen.len()), true));
            }
            seen.push(next);
        }
        let found = seen.pop()?;
        let wrapped = if backward {
            found.start >= from
        } else {
            found.start < from
        };
        Some((found, wrapped))
    }

    /// Row-relative columns of the matches in a display row, and whether each
    /// one contains the cursor.
    pub fn matched_columns(
        &self,
        row: usize,
        pattern: &Pattern,
        at: usize,
    ) -> Vec<(Range<usize>, bool)> {
        let bytes = self.range(row);
        let line = self.line(bytes.start);
        let (base, media) = (line.start(), line.label().is_some());
        let current = |m: &Range<usize>| m.contains(&at) || m.is_empty() && m.start == at;
        if media {
            return self
                .line_matches(line, 0..usize::MAX, pattern)
                .filter(|_| row == self.first_row(self.line_number(row)))
                .map(|m| (0..1, current(&m)))
                .collect();
        }
        if let Some(cells) = self.mapped_cells(row) {
            return self
                .line_matches(line, 0..usize::MAX, pattern)
                .flat_map(|m| {
                    let current = current(&m);
                    cells
                        .iter()
                        .filter(move |(cols, b)| !cols.is_empty() && m.contains(&(base + b.start)))
                        .map(move |(cols, _)| (cols.clone(), current))
                })
                .collect();
        }
        let near = bytes.start.saturating_sub(pattern.reach())..bytes.end;
        let edges = self.line(bytes.start);
        let left = edges.col(bytes.start);
        self.line_matches(line, near, pattern)
            .filter_map(|m| {
                let (a, b) = (m.start.max(bytes.start), m.end.min(bytes.end));
                (a < b).then(|| (edges.col(a) - left..edges.col(b) - left, current(&m)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn document(lines: &[&str], width: usize) -> Document {
        let mut doc = Document::default();
        for line in lines {
            doc.append((*line).into(), width);
        }
        doc
    }

    fn starts(doc: &Document, query: &str, fold: bool) -> Vec<usize> {
        let pattern = Pattern::new(query, fold);
        let mut at = doc.size();
        let mut all = vec![];
        while let Some((m, wrapped)) = doc.find(at, &pattern, false, 1) {
            if wrapped && !all.is_empty() {
                break;
            }
            at = m.start;
            all.push(m.start);
        }
        all
    }

    #[test]
    fn both_directions_wrap_and_counts_skip_whole_cycles() {
        let doc = document(&["one two one", "", "two one"], 80);
        let one = Pattern::new("one", false);
        assert_eq!(starts(&doc, "one", false), [0, 8, 17]);
        assert_eq!(doc.find(0, &one, false, 1), Some((8..11, false)));
        assert_eq!(doc.find(0, &one, true, 1), Some((17..20, true)));
        assert_eq!(doc.find(17, &one, false, 1), Some((0..3, true)));
        assert_eq!(doc.find(17, &one, true, 2), Some((0..3, false)));
        assert_eq!(doc.find(0, &one, false, 9998), Some((17..20, true)));
        assert_eq!(doc.find(0, &Pattern::new("three", false), false, 1), None);
        let single = Pattern::new("two one", false);
        assert_eq!(doc.find(13, &single, false, 1), Some((4..11, true)));
        assert_eq!(starts(&document(&["aaa"], 80), "aa", false), [0, 1]);
    }

    #[test]
    fn folded_matches_keep_source_ranges_at_grapheme_boundaries() {
        let doc = document(&["Éa éA e\u{301}a İx \u{1f469}\u{200d}\u{1f4bb}"], 80);
        assert_eq!(starts(&doc, "éa", true), [0, 4]);
        assert_eq!(starts(&doc, "éa", false), Vec::<usize>::new());
        assert_eq!(starts(&doc, "e", true), Vec::<usize>::new());
        assert_eq!(starts(&document(&["5\u{212a} 5k"], 80), "k", true), [1, 6]);
        assert_eq!(starts(&doc, "\u{1f469}", true), Vec::<usize>::new());
        let dotted = Pattern::new("İX", true);
        let (found, _) = doc.find(0, &dotted, false, 1).unwrap();
        assert_eq!(&doc.text(0)[found], "İx");
    }

    #[test]
    fn labels_match_between_graphemes() {
        let mut doc = Document::default();
        doc.append_media("\u{1f469}\u{200d}\u{1f4bb} e\u{301}".into(), 2);
        let found = |query| doc.find(0, &Pattern::new(query, true), false, 1).is_some();
        for part in ["\u{1f469}", "\u{1f4bb}", "e", "\u{301}", " e"] {
            assert!(!found(part), "{part:?}");
        }
        for whole in ["\u{1f469}\u{200d}\u{1f4bb}", "e\u{301}", " E\u{301}"] {
            assert!(found(whole), "{whole:?}");
        }
    }

    #[test]
    fn cells_without_columns_do_not_match() {
        let mut doc = Document::default();
        doc.append_mapped("name".into(), vec![vec![]], 0);
        let shown = (0..4).map(|i| (i..i + 1, i..i + 1)).collect();
        doc.append_mapped("name".into(), vec![shown], 0);
        let clipped = (0..4).map(|i| (4..4, i..i + 1)).collect();
        doc.append_mapped("name".into(), vec![clipped], 0);
        let name = Pattern::new("name", true);
        assert_eq!(doc.find(0, &name, false, 1), Some((5..9, false)));
        assert_eq!(doc.find(5, &name, false, 1), Some((5..9, true)));
        assert_eq!(doc.find(0, &name, true, 1), Some((5..9, true)));
    }

    #[test]
    fn a_boundary_keeps_the_match_that_follows_it() {
        let doc = document(&["one", "two", "one"], 80);
        let one = Pattern::new("one", false);
        assert_eq!(doc.find_from(8, &one, false, 1), Some((8..11, false)));
        assert_eq!(doc.find_from(8, &one, true, 1), Some((0..3, false)));
        assert_eq!(doc.find_from(0, &one, true, 1), Some((8..11, true)));
        assert_eq!(doc.find_from(12, &one, false, 1), Some((0..3, true)));
        assert_eq!(doc.find_from(12, &one, true, 1), Some((8..11, false)));
    }

    #[test]
    fn rows_above_an_item_have_no_matches() {
        let mut text = document(&["one", "two one"], 80);
        text.prepend_fillers(1);
        let doc = Document::joined([document(&["one"], 80), text].into_iter().map(Arc::new));
        let one = Pattern::new("one", false);
        assert_eq!(starts(&doc, "one", false), [0, 4, 12]);
        assert_eq!(doc.matched_columns(1, &one, 4), []);
        assert_eq!(doc.matched_columns(2, &one, 4), [(0..3, true)]);
        assert_eq!(doc.matched_columns(3, &one, 4), [(4..7, false)]);
    }

    #[test]
    fn wraps_media_and_table_cells_share_one_search() {
        let mut text = Document::default();
        text.append("abcdefgh".into(), 4);
        text.append_media("Sunset view".into(), 3);
        let mut table = Document::default();
        table.append_mapped(
            "de\txy".into(),
            vec![vec![(2..3, 0..1), (3..4, 1..2), (7..8, 3..4), (8..9, 4..5)]],
            0,
        );
        let doc = Document::joined([text, table].into_iter().map(Arc::new));
        let find = |query| doc.find(0, &Pattern::new(query, true), false, 1);
        let wrapped = Pattern::new("def", true);
        assert_eq!(doc.find(9, &wrapped, false, 1), Some((3..6, true)));
        assert_eq!(doc.matched_columns(0, &wrapped, 3), [(3..4, true)]);
        assert_eq!(doc.matched_columns(1, &wrapped, 0), [(0..2, false)]);
        assert_eq!(find("SUN"), Some((9..9, false)));
        let sun = Pattern::new("sun", true);
        assert_eq!(doc.matched_columns(2, &sun, 9), [(0..1, true)]);
        assert_eq!(doc.matched_columns(3, &sun, 9), []);
        assert_eq!(find("xy"), Some((13..15, false)));
        assert_eq!(find("e\tx"), None);
        assert_eq!(
            doc.matched_columns(5, &Pattern::new("xy", true), 0),
            [(7..8, false), (8..9, false)]
        );
    }
}
