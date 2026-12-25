//! Apply token colors before wrapping. The lexer sees the displayed text, so
//! tabs, control characters and Markdown prefixes cannot shift source anchors.
use super::{Glyph, Run, TextRow, TextStyle, Writer, glyphs, wrap};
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
    TextStyle::tone(match kind {
        Keyword => "syntax.keyword",
        Section => "syntax.section",
        Func => "syntax.function",
        Property => "syntax.property",
        String => "syntax.string",
        Inserted => "syntax.inserted",
        Number => "syntax.number",
        Constant => "syntax.constant",
        Escape => "syntax.escape",
        Type => "syntax.type",
        Deleted => "syntax.deleted",
        Error => "syntax.error",
        Comment => "syntax.comment",
        Plain | Variable | Operator | Punctuation => "",
    })
}

/// Highlight the complete input before wrapping, preserving multiline tokens.
pub fn highlight_rows(text: &str, language: &str, width: usize) -> Vec<TextRow> {
    let runs = [Run {
        text: text.into(),
        source: 0..text.len(),
        style: TextStyle::default(),
    }];
    let mut glyphs = glyphs(&runs);
    if !language.is_empty() {
        highlight(&mut glyphs, language);
    }
    let mut out = Writer::default();
    for range in wrap(&glyphs, width.max(1), false) {
        let start = glyphs.get(range.start).map_or(text.len(), |g| g.source);
        out.push(start, glyphs[range].iter().map(|g| (g.text, g.style)), None);
    }
    out.rows
}
