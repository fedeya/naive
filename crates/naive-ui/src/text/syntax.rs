//! Apply token colors before wrapping. The lexer sees the displayed text, so
//! tabs, control characters and Markdown prefixes cannot shift source anchors.
use std::{
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    sync::{Arc, LazyLock, Mutex},
};

use super::{Glyph, Run, TextRow, TextStyle, Writer, glyphs, wrap};
use limn::TokenKind;

const CACHE_LIMIT: usize = 512;
const CACHE_BYTES: usize = 4 * 1024 * 1024;

type CacheKey = (u64, usize);

struct CachedTokens {
    language: String,
    text: String,
    tokens: Arc<[(u32, TokenKind)]>,
    last_used: u64,
    bytes: usize,
}

#[derive(Default)]
struct TokenCache {
    entries: HashMap<CacheKey, CachedTokens>,
    lru: BTreeMap<u64, CacheKey>,
    tick: u64,
    bytes: usize,
}

impl TokenCache {
    fn get(
        &mut self,
        key: CacheKey,
        language: &str,
        text: &str,
    ) -> Option<Arc<[(u32, TokenKind)]>> {
        let entry = self.entries.get_mut(&key)?;
        if entry.language != language || entry.text != text {
            return None;
        }
        self.lru.remove(&entry.last_used);
        self.tick += 1;
        entry.last_used = self.tick;
        self.lru.insert(entry.last_used, key);
        Some(entry.tokens.clone())
    }

    fn insert(
        &mut self,
        key: CacheKey,
        language: String,
        text: String,
        tokens: Vec<(u32, TokenKind)>,
    ) {
        let bytes =
            language.len() + text.len() + tokens.len() * std::mem::size_of::<(u32, TokenKind)>();
        if bytes > CACHE_BYTES {
            return;
        }
        if let Some(previous) = self.entries.remove(&key) {
            self.lru.remove(&previous.last_used);
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        while self.entries.len() >= CACHE_LIMIT || self.bytes + bytes > CACHE_BYTES {
            let Some((_, oldest)) = self.lru.pop_first() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(evicted.bytes);
            }
        }
        self.tick += 1;
        let last_used = self.tick;
        self.lru.insert(last_used, key);
        self.bytes += bytes;
        self.entries.insert(
            key,
            CachedTokens {
                language,
                text,
                tokens: tokens.into(),
                last_used,
                bytes,
            },
        );
    }
}

static TOKENS: LazyLock<Mutex<TokenCache>> = LazyLock::new(Mutex::default);

fn cache() -> std::sync::MutexGuard<'static, TokenCache> {
    TOKENS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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
    let hit = cache().get(key, language, &text);
    if let Some(tokens) = hit {
        apply_tokens(glyphs, &tokens);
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
    cache().insert(key, language.to_owned(), text, tokens);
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
    super::expand_tabs(&mut glyphs, width);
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
    use super::*;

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

    #[test]
    fn hot_entries_survive_lru_eviction() {
        let mut cache = TokenCache::default();
        let hot = "fn hot() -> usize { 42 }";
        let hot_key = hash_key("rust", hot);
        cache.insert(hot_key, "rust".into(), hot.into(), vec![]);
        let cold0 = "let cold_0 = 0;";
        let cold0_key = hash_key("rust", cold0);
        cache.insert(cold0_key, "rust".into(), cold0.into(), vec![]);
        for i in 1..=CACHE_LIMIT + 32 {
            if i % 64 == 0 {
                assert!(cache.get(hot_key, "rust", hot).is_some());
            }
            let text = format!("let cold_{i} = {i};");
            let key = hash_key("rust", &text);
            cache.insert(key, "rust".into(), text, vec![]);
        }
        assert!(cache.entries.len() <= CACHE_LIMIT);
        assert!(cache.get(hot_key, "rust", hot).is_some());
        assert!(cache.get(cold0_key, "rust", cold0).is_none());
    }

    #[test]
    fn byte_budget_caps_cached_memory_and_skips_oversized_entries() {
        let mut cache = TokenCache::default();
        let small = "let keep = 1;";
        let small_key = hash_key("rust", small);
        cache.insert(small_key, "rust".into(), small.into(), vec![]);
        let huge = "a".repeat(CACHE_BYTES + 1);
        let huge_key = hash_key("rust", &huge);
        cache.insert(huge_key, "rust".into(), huge.clone(), vec![]);
        assert!(cache.get(small_key, "rust", small).is_some());
        assert!(cache.get(huge_key, "rust", &huge).is_none());
        let chunk = "x".repeat(CACHE_BYTES / 4);
        for i in 0..8 {
            let text = format!("{i}:{chunk}");
            let key = hash_key("rust", &text);
            cache.insert(key, "rust".into(), text, vec![]);
        }
        assert!(cache.bytes <= CACHE_BYTES);
    }
}
