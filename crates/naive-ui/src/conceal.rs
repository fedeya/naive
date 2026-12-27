use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

/// Display-only replacements in the original draft's byte coordinates.
pub struct Conceal {
    pub range: Range<usize>,
    pub text: String,
    pub keep: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DraftCursor {
    #[default]
    Inactive,
    At(usize),
    Selecting(usize),
}

/// The visible rows and substitutions of one presented draft.
#[derive(Debug)]
pub struct DraftLayout {
    projected: Option<String>,
    replacements: Vec<(Range<usize>, Range<usize>)>,
    width: u16,
    pub rows: Vec<Range<usize>>,
    pub at: usize,
}

impl DraftLayout {
    pub fn text<'a>(&'a self, source: &'a str) -> &'a str {
        self.projected.as_deref().unwrap_or(source)
    }

    /// The layout a selection shows, or None if no label is concealed here.
    pub fn revealed(&self, source: &str, at: usize) -> Option<Self> {
        (!self.replacements.is_empty())
            .then(|| DraftCursor::Selecting(at).layout(source, &[], self.width))
    }

    /// Where a source byte appears, also after the cursor left `at`.
    pub(crate) fn shown_byte(&self, source: &str, byte: usize) -> usize {
        let index = self
            .replacements
            .partition_point(|(_, original)| original.start <= byte);
        let Some((shown, original)) = self.replacements[..index].last() else {
            return byte;
        };
        if byte >= original.end {
            return shown.end + (byte - original.end);
        }
        shown.start
            + matching_byte(
                &source[original.start..byte],
                &self.text(source)[shown.clone()],
            )
    }

    pub(crate) fn source_byte(&self, source: &str, byte: usize) -> usize {
        let index = self
            .replacements
            .partition_point(|(shown, _)| shown.start <= byte);
        let Some((shown, original)) = self.replacements[..index].last() else {
            return byte;
        };
        if byte >= shown.end {
            return original.end + (byte - shown.end);
        }
        original.start
            + matching_byte(
                &self.text(source)[shown.start..byte],
                &source[original.clone()],
            )
    }
}

fn matching_byte(prefix: &str, target: &str) -> usize {
    target
        .grapheme_indices(true)
        .take(prefix.graphemes(true).count() + 1)
        .last()
        .map_or(0, |(i, _)| i)
}

impl DraftCursor {
    pub fn reveals(self, span: &Conceal) -> bool {
        match self {
            Self::Inactive => false,
            Self::At(at) => !span.keep && span.range.contains(&at),
            Self::Selecting(_) => true,
        }
    }

    /// Map the caret while projecting the same text for wrapping and drawing.
    /// Selections use the source throughout, including rectangular selections.
    pub fn display<'a>(self, source: &'a str, spans: &[Conceal]) -> (Cow<'a, str>, usize) {
        self.project(source, spans, |_, _| {})
    }

    pub fn layout(self, source: &str, spans: &[Conceal], width: u16) -> DraftLayout {
        let mut replacements = Vec::new();
        let (text, at) = self.project(source, spans, |shown, original| {
            replacements.push((shown, original))
        });
        let rows = crate::draft_rows(&text, width)
            .map(|(b, s)| b..b + s.len())
            .collect();
        let projected = match text {
            Cow::Owned(text) => Some(text),
            Cow::Borrowed(_) => None,
        };
        DraftLayout {
            projected,
            replacements,
            width,
            rows,
            at,
        }
    }

    fn project<'a>(
        self,
        source: &'a str,
        spans: &[Conceal],
        mut record: impl FnMut(Range<usize>, Range<usize>),
    ) -> (Cow<'a, str>, usize) {
        let at = match self {
            Self::At(at) | Self::Selecting(at) => at,
            Self::Inactive => source.len(),
        };
        let mut cursor = at;
        let mut text = String::new();
        let mut start = 0;
        for span in spans {
            if self.reveals(span) {
                continue;
            }
            text.push_str(&source[start..span.range.start]);
            if span.range.contains(&at) {
                cursor = text.len() + matching_byte(&source[span.range.start..at], &span.text);
            }
            record(text.len()..text.len() + span.text.len(), span.range.clone());
            text.push_str(&span.text);
            start = span.range.end;
            if start <= at {
                cursor = text.len() + (at - start);
            }
        }
        if start == 0 {
            return (Cow::Borrowed(source), at);
        }
        text.push_str(&source[start..]);
        (Cow::Owned(text), cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_labels_clamp_the_caret_and_reveal_for_selections() {
        let spans = [Conceal {
            range: 1..7,
            text: "é🍊".into(),
            keep: true,
        }];
        let source = "a[link]!";
        let (text, at) = DraftCursor::At(6).display(source, &spans);
        assert_eq!(text, "aé🍊!");
        assert_eq!(&text[..at], "aé");
        assert_eq!(DraftCursor::Selecting(6).display(source, &spans).0, source);
    }

    #[test]
    fn a_moved_cursor_maps_through_the_labels_of_an_earlier_layout() {
        let source = "a [one] b [two] c";
        let spans = [(2..7, "一"), (10..15, "二")].map(|(range, text)| Conceal {
            range,
            keep: true,
            text: text.into(),
        });
        let layout = DraftCursor::At(0).layout(source, &spans, 80);
        assert_eq!(layout.text(source), "a 一 b 二 c");
        for at in 0..=source.len() {
            let moved = DraftCursor::At(at).layout(source, &spans, 80);
            assert_eq!(layout.shown_byte(source, at), moved.at, "{at}");
        }
    }

    #[test]
    fn caret_tracks_visible_bytes_and_reveals_only_the_edited_range() {
        let source = "🍊 [one] [two]!";
        let spans = [
            Conceal {
                range: 5..10,
                keep: false,
                text: "一".into(),
            },
            Conceal {
                range: 11..16,
                keep: false,
                text: "二".into(),
            },
        ];
        let (text, at) = DraftCursor::At(12).display(source, &spans);
        assert_eq!(text, "🍊 一 [two]!");
        assert_eq!(&text[..at], "🍊 一 [");
        let (text, at) = DraftCursor::At(16).display(source, &spans);
        assert_eq!(&text[..at], "🍊 一 二");
        assert_eq!(DraftCursor::Selecting(12).display(source, &spans).0, source);
        assert_eq!(DraftCursor::Inactive.display(source, &spans).0, text);
    }
}
