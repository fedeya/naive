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
                // Keep the cursor on a visible grapheme even inside a hidden suffix.
                let column = source[span.range.start..at].graphemes(true).count();
                cursor = text.len()
                    + span
                        .text
                        .grapheme_indices(true)
                        .take(column + 1)
                        .last()
                        .map_or(0, |(i, _)| i);
            }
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
