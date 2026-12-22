//! Apply token colors before wrapping. The lexer sees the displayed text, so
//! tabs, control characters and Markdown prefixes cannot shift source anchors.
use super::{Glyph, TextStyle};
use limn::TokenKind;

pub(super) fn highlight(glyphs: &mut [Glyph], language: &str) {
    let registry = limn::lang::all();
    let Some(grammar) = registry.lookup(language) else {
        return;
    };
    let text: String = glyphs.iter().map(|g| g.text).collect();
    let mut glyphs = glyphs.iter_mut();
    let mut byte = 0;
    limn::each_token(&text, Some(grammar), Some(registry), |token| {
        // A token boundary can fall inside a grapheme. Keep the entire
        // grapheme in the style of its first byte.
        let style = style(token.kind);
        while byte < token.end as usize {
            let Some(glyph) = glyphs.next() else { break };
            glyph.style = style;
            byte += glyph.text.len();
        }
    });
}

fn style(kind: TokenKind) -> TextStyle {
    use TokenKind::*;
    let tone = match kind {
        Keyword | Section => "special",
        Func | Property => "info",
        String | Inserted => "accent",
        Number | Constant | Escape => "warning",
        Type | Deleted | Error => "removed",
        Comment => "muted",
        Plain | Variable | Operator | Punctuation => "",
    };
    TextStyle {
        tone,
        italic: kind == Comment,
        bold: kind == Section,
    }
}
