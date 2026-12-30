//! Apply token colors before wrapping. The lexer sees the displayed text, so
//! tabs, control characters and Markdown prefixes cannot shift source anchors.
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
};

use super::{Glyph, Run, TextRow, TextStyle, Writer, glyphs, wrap};
use limn::TokenKind;

const CACHE_LIMIT: usize = 512;

struct CachedTokens {
    language: String,
    text: String,
    tokens: Vec<(u32, TokenKind)>,
}

thread_local! {
    static TOKENS: RefCell<HashMap<(u64, usize), CachedTokens>> = RefCell::new(HashMap::new());
}

fn hash_key(language: &str, text: &str) -> (u64, usize) {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    language.hash(&mut hasher);
    0u8.hash(&mut hasher);
    text.hash(&mut hasher);
    (hasher.finish(), text.len())
}

fn apply_tokens(glyphs: &mut [Glyph], tokens: &[(u32, TokenKind)]) {
    let mut glyphs = glyphs.iter_mut();
    let mut byte = 0usize;
    for &(end, kind) in tokens {
        let style = style(kind);
        while byte < end as usize {
            let Some(glyph) = glyphs.next() else { break };
            glyph.style = style;
            byte += glyph.text.len();
        }
    }
}

pub(super) fn highlight(glyphs: &mut [Glyph], language: &str) {
    let registry = limn::lang::all();
    let Some(grammar) = registry.lookup(language) else {
        return;
    };
    highlight_with_grammar(glyphs, language, grammar, registry);
}

fn highlight_with_grammar(
    glyphs: &mut [Glyph],
    language: &str,
    grammar: &limn::Grammar,
    registry: &limn::Registry,
) {
    let mut text = String::with_capacity(glyphs.iter().map(|g| g.text.len()).sum());
    for g in glyphs.iter() {
        text.push_str(g.text);
    }
    if text.is_empty() {
        return;
    }
    let key = hash_key(language, &text);
    let hit = TOKENS.with(|cache| {
        let cache = cache.borrow();
        let entry = cache.get(&key)?;
        if entry.language == language && entry.text == text {
            apply_tokens(glyphs, &entry.tokens);
            Some(())
        } else {
            None
        }
    });
    if hit.is_some() {
        return;
    }
    let mut tokens = Vec::new();
    let mut iter = glyphs.iter_mut();
    let mut byte = 0;
    limn::each_token(&text, Some(grammar), Some(registry), |token| {
        tokens.push((token.end, token.kind));
        let style = style(token.kind);
        while byte < token.end as usize {
            let Some(glyph) = iter.next() else { break };
            glyph.style = style;
            byte += glyph.text.len();
        }
    });
    TOKENS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(
            key,
            CachedTokens {
                language: language.to_owned(),
                text,
                tokens,
            },
        );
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
        Variable => "syntax.variable",
        Operator => "syntax.operator",
        Punctuation => "syntax.punctuation",
        Plain => "",
    })
}

/// Highlight the complete input before wrapping, preserving multiline tokens.
/// Returns each wrapped row paired with its 1-based source line index.
pub fn highlight_rows(text: &str, language: &str, width: usize) -> Vec<(usize, TextRow)> {
    let runs = [Run {
        text: text.into(),
        source: 0..text.len(),
        style: TextStyle::default(),
        added: false,
        single: false,
    }];
    let mut glyphs = glyphs(&runs);
    if !language.is_empty() {
        highlight(&mut glyphs, language);
    }
    let mut out = Writer::default();
    let mut lines = Vec::new();
    let mut line = 1usize;
    for range in wrap(&glyphs, width.max(1), false) {
        if range.start > 0 && glyphs[range.start - 1].text == "\n" {
            line += 1;
        }
        let start = glyphs.get(range.start).map_or(text.len(), |g| g.source);
        out.push(start, glyphs[range].iter().map(|g| (g.text, g.style)), None);
        lines.push(line);
    }
    lines.into_iter().zip(out.rows).collect()
}

#[cfg(test)]
mod tests {
    use super::highlight_rows;

    #[test]
    fn highlights_variables_operators_and_punctuation() {
        let rows = highlight_rows("let out = format!(\"{}\", item);", "rust", 80);
        let spans: Vec<_> = rows[0].1.spans().map(|(s, st)| (s, st.tone)).collect();
        assert!(spans.contains(&("let", "syntax.keyword")));
        assert!(spans.contains(&("out", "syntax.variable")));
        assert!(spans.contains(&("=", "syntax.operator")));
        assert!(spans.contains(&("(", "syntax.punctuation")));
        assert!(spans.contains(&(");", "syntax.punctuation")));

        let regex = highlight_rows("const re = /abc\\d+/gi;", "js", 80);
        let spans: Vec<_> = regex[0].1.spans().map(|(s, st)| (s, st.tone)).collect();
        assert!(spans.contains(&("re", "syntax.variable")));
        assert!(spans.contains(&("=", "syntax.operator")));
        assert!(spans.contains(&("/", "syntax.punctuation")));
        assert!(spans.contains(&("+", "syntax.operator")));
    }

    #[test]
    fn tracks_source_lines_across_soft_wraps_empty_lines_and_flag_emoji() {
        let rows = highlight_rows("// 🇺🇸x\n\nok", "rs", 4);
        let summary: Vec<_> = rows
            .iter()
            .map(|(line, row)| (*line, row.text.as_str()))
            .collect();
        assert_eq!(summary, [(1, "// "), (1, "🇺🇸x"), (2, ""), (3, "ok")]);
        assert!(rows[1].1.spans().all(|(_, st)| st.tone == "syntax.comment"));
    }
}
