//! Shared fuzzy matching powered by `nucleo-matcher` for pickers, file indexing and plugins.
use mlua::{Lua, MetaMethod, Table, UserData, UserDataMethods, Value};
use nucleo_matcher::{
    Config, Matcher, Utf32Str, Utf32String,
    pattern::{CaseMatching, Normalization, Pattern},
};
use std::{cell::RefCell, cmp::Reverse};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
pub(crate) struct MatchOptions {
    pub paths: bool,
    pub case: CaseMatching,
    pub normalize: Normalization,
}

impl Default for MatchOptions {
    fn default() -> Self {
        Self {
            paths: false,
            case: CaseMatching::Smart,
            normalize: Normalization::Smart,
        }
    }
}

impl MatchOptions {
    pub(crate) fn config(self) -> Config {
        if self.paths {
            Config::DEFAULT.match_paths()
        } else {
            Config::DEFAULT
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SearchOptions {
    pub matching: MatchOptions,
    pub limit: Option<usize>,
    pub positions: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub index: usize,
    pub score: u32,
    pub positions: Vec<u32>,
}

struct GraphemeSpans(Box<[(u32, u32)]>);

impl GraphemeSpans {
    fn of(text: &str) -> Option<Self> {
        if text.is_ascii() {
            return None;
        }
        let mut spans = Vec::new();
        let mut codepoint = 1u32;
        let mut multi = false;
        for grapheme in text.graphemes(true) {
            let len = grapheme.chars().count() as u32;
            if len > 1 {
                multi = true;
            }
            spans.push((codepoint, len));
            codepoint += len;
        }
        multi.then(|| Self(spans.into_boxed_slice()))
    }

    fn expand(&self, indices: &[u32]) -> Vec<u32> {
        let mut out = Vec::with_capacity(indices.len());
        for &idx in indices {
            if let Some(&(start, len)) = self.0.get(idx as usize) {
                for offset in 0..len {
                    out.push(start + offset);
                }
            }
        }
        out
    }
}

fn to_codepoint_positions(indices: &mut Vec<u32>, spans: Option<&GraphemeSpans>) -> Vec<u32> {
    indices.sort_unstable();
    indices.dedup();
    match spans {
        Some(spans) => spans.expand(indices),
        None => indices.iter().map(|pos| *pos + 1).collect(),
    }
}

/// Pre-encoded UTF-32 corpus for repeated fuzzy queries without copying strings across Lua.
pub(crate) struct Corpus {
    items: Vec<Utf32String>,
    spans: Vec<Option<GraphemeSpans>>,
    defaults: MatchOptions,
    matcher: RefCell<Matcher>,
}

impl Corpus {
    pub(crate) fn new(items: Vec<String>, defaults: MatchOptions) -> Self {
        Self::from_slice(&items, defaults)
    }

    pub(crate) fn from_slice(items: &[String], defaults: MatchOptions) -> Self {
        let spans = items.iter().map(|item| GraphemeSpans::of(item)).collect();
        let items = items
            .iter()
            .map(|item| Utf32String::from(item.as_str()))
            .collect();
        let matcher = RefCell::new(Matcher::new(defaults.config()));
        Self {
            items,
            spans,
            defaults,
            matcher,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn search(&self, query: &str, opts: SearchOptions) -> Vec<Hit> {
        let pattern = Pattern::parse(query, opts.matching.case, opts.matching.normalize);
        if pattern.atoms.is_empty() {
            let count = opts
                .limit
                .map_or(self.items.len(), |limit| limit.min(self.items.len()));
            return (0..count)
                .map(|index| Hit {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect();
        }
        let mut matcher = self.matcher.borrow_mut();
        matcher.config = opts.matching.config();
        let mut scored: Vec<(usize, u32)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                pattern
                    .score(item.slice(..), &mut matcher)
                    .map(|score| (index, score))
            })
            .collect();
        let items = &self.items;
        let paths = opts.matching.paths;
        let order = |a: &(usize, u32), b: &(usize, u32)| {
            let key = |entry: &(usize, u32)| {
                let tie = if paths { items[entry.0].len() } else { 0 };
                (Reverse(entry.1), tie, entry.0)
            };
            key(a).cmp(&key(b))
        };
        if let Some(limit) = opts.limit
            && limit < scored.len()
        {
            scored.select_nth_unstable_by(limit, order);
            scored.truncate(limit);
        }
        scored.sort_unstable_by(order);
        let mut buf = Vec::new();
        scored
            .into_iter()
            .map(|(index, score)| {
                let positions = if opts.positions {
                    buf.clear();
                    pattern.indices(self.items[index].slice(..), &mut matcher, &mut buf);
                    to_codepoint_positions(&mut buf, self.spans[index].as_ref())
                } else {
                    Vec::new()
                };
                Hit {
                    index,
                    score,
                    positions,
                }
            })
            .collect()
    }
}

/// Match a single candidate string against a query.
pub(crate) fn match_one(text: &str, query: &str, opts: SearchOptions) -> Option<(u32, Vec<u32>)> {
    let pattern = Pattern::parse(query, opts.matching.case, opts.matching.normalize);
    if pattern.atoms.is_empty() {
        return Some((0, Vec::new()));
    }
    let mut matcher = Matcher::new(opts.matching.config());
    let mut char_buf = Vec::new();
    let haystack = Utf32Str::new(text, &mut char_buf);
    if opts.positions {
        let mut positions = Vec::new();
        let score = pattern.indices(haystack, &mut matcher, &mut positions)?;
        let spans = GraphemeSpans::of(text);
        let positions = to_codepoint_positions(&mut positions, spans.as_ref());
        Some((score, positions))
    } else {
        pattern
            .score(haystack, &mut matcher)
            .map(|score| (score, Vec::new()))
    }
}

fn parse_case(value: &str) -> mlua::Result<CaseMatching> {
    match value {
        "smart" => Ok(CaseMatching::Smart),
        "ignore" => Ok(CaseMatching::Ignore),
        "respect" => Ok(CaseMatching::Respect),
        _ => Err(mlua::Error::runtime(
            "Expected case to be \"smart\", \"ignore\" or \"respect\"",
        )),
    }
}

fn parse_match_options(opts: Option<&Table>, base: MatchOptions) -> mlua::Result<MatchOptions> {
    let Some(opts) = opts else {
        return Ok(base);
    };
    let mut result = base;
    for pair in opts.pairs::<String, Value>() {
        let (key, value) = pair?;
        match key.as_str() {
            "paths" => {
                result.paths = bool::try_from_lua_value(value, "paths")?;
            }
            "case" => {
                let text = match value {
                    Value::String(s) => s.to_str()?.to_owned(),
                    _ => return Err(mlua::Error::runtime("Expected string for case")),
                };
                result.case = parse_case(&text)?;
            }
            "normalize" => {
                result.normalize = if bool::try_from_lua_value(value, "normalize")? {
                    Normalization::Smart
                } else {
                    Normalization::Never
                };
            }
            _ => return Err(mlua::Error::runtime(format!("Unknown fuzzy option: {key}"))),
        }
    }
    Ok(result)
}

fn parse_search_options(opts: Option<&Table>, base: MatchOptions) -> mlua::Result<SearchOptions> {
    let Some(opts) = opts else {
        return Ok(SearchOptions {
            matching: base,
            limit: None,
            positions: false,
        });
    };
    let mut result = SearchOptions {
        matching: base,
        limit: None,
        positions: false,
    };
    for pair in opts.pairs::<String, Value>() {
        let (key, value) = pair?;
        match key.as_str() {
            "paths" => {
                result.matching.paths = bool::try_from_lua_value(value, "paths")?;
            }
            "case" => {
                let text = match value {
                    Value::String(s) => s.to_str()?.to_owned(),
                    _ => return Err(mlua::Error::runtime("Expected string for case")),
                };
                result.matching.case = parse_case(&text)?;
            }
            "normalize" => {
                result.matching.normalize = if bool::try_from_lua_value(value, "normalize")? {
                    Normalization::Smart
                } else {
                    Normalization::Never
                };
            }
            "limit" => {
                let limit = match value {
                    Value::Integer(n) if n > 0 => usize::try_from(n).map_err(|_| {
                        mlua::Error::runtime("Expected a positive fuzzy search limit")
                    })?,
                    _ => {
                        return Err(mlua::Error::runtime(
                            "Expected a positive fuzzy search limit",
                        ));
                    }
                };
                result.limit = Some(limit);
            }
            "positions" => {
                result.positions = bool::try_from_lua_value(value, "positions")?;
            }
            _ => return Err(mlua::Error::runtime(format!("Unknown fuzzy option: {key}"))),
        }
    }
    Ok(result)
}

trait BoolValue {
    fn try_from_lua_value(value: Value, name: &str) -> mlua::Result<bool>;
}

impl BoolValue for bool {
    fn try_from_lua_value(value: Value, name: &str) -> mlua::Result<bool> {
        match value {
            Value::Boolean(flag) => Ok(flag),
            _ => Err(mlua::Error::runtime(format!("Expected boolean for {name}"))),
        }
    }
}

fn read_items(table: Table) -> mlua::Result<Vec<String>> {
    let len = table.raw_len();
    let mut items = Vec::with_capacity(len);
    for i in 1..=len {
        let value: Value = table.raw_get(i)?;
        match value {
            Value::String(text) => items.push(text.to_string_lossy()),
            _ => {
                return Err(mlua::Error::runtime(format!(
                    "Expected string at fuzzy item {i}"
                )));
            }
        }
    }
    Ok(items)
}

fn hits_to_lua(lua: &Lua, hits: Vec<Hit>, include_positions: bool) -> mlua::Result<Table> {
    let out = lua.create_table_with_capacity(hits.len(), 0)?;
    for (slot, hit) in hits.into_iter().enumerate() {
        let entry = lua.create_table_with_capacity(0, if include_positions { 3 } else { 2 })?;
        entry.raw_set("index", hit.index + 1)?;
        entry.raw_set("score", hit.score)?;
        if include_positions {
            let pos = lua.create_table_with_capacity(hit.positions.len(), 0)?;
            for (k, at) in hit.positions.into_iter().enumerate() {
                pos.raw_set(k + 1, at)?;
            }
            entry.raw_set("positions", pos)?;
        }
        out.raw_set(slot + 1, entry)?;
    }
    Ok(out)
}

impl UserData for Corpus {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("len", |_, this, ()| Ok(this.len()));
        methods.add_meta_method(MetaMethod::Len, |_, this, ()| Ok(this.len()));
        methods.add_method(
            "search",
            |lua, this, (query, opts): (mlua::LuaString, Option<Table>)| {
                let search = parse_search_options(opts.as_ref(), this.defaults)?;
                let hits = this.search(&query.to_string_lossy(), search);
                hits_to_lua(lua, hits, search.positions)
            },
        );
    }
}

/// Expose `naive.fuzzy` (`match`, `filter`, `new`).
pub fn api(lua: &Lua) -> mlua::Result<Table> {
    let fuzzy = lua.create_table()?;
    fuzzy.set(
        "match",
        lua.create_function(
            |lua, (text, query, opts): (mlua::LuaString, mlua::LuaString, Option<Table>)| {
                let search = parse_search_options(opts.as_ref(), MatchOptions::default())?;
                match match_one(&text.to_string_lossy(), &query.to_string_lossy(), search) {
                    Some((score, positions)) => {
                        if search.positions {
                            let pos = lua.create_table_with_capacity(positions.len(), 0)?;
                            for (i, at) in positions.into_iter().enumerate() {
                                pos.raw_set(i + 1, at)?;
                            }
                            Ok((Some(score), Some(pos)))
                        } else {
                            Ok((Some(score), None))
                        }
                    }
                    None => Ok((None, None)),
                }
            },
        )?,
    )?;
    fuzzy.set(
        "filter",
        lua.create_function(
            |lua, (items, query, opts): (Table, mlua::LuaString, Option<Table>)| {
                let search = parse_search_options(opts.as_ref(), MatchOptions::default())?;
                let corpus = Corpus::new(read_items(items)?, search.matching);
                let hits = corpus.search(&query.to_string_lossy(), search);
                hits_to_lua(lua, hits, search.positions)
            },
        )?,
    )?;
    fuzzy.set(
        "new",
        lua.create_function(|_, (items, opts): (Table, Option<Table>)| {
            let defaults = parse_match_options(opts.as_ref(), MatchOptions::default())?;
            Ok(Corpus::new(read_items(items)?, defaults))
        })?,
    )?;
    Ok(fuzzy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_picker_candidates_and_supports_multi_word_and_unicode() {
        let items = vec![
            "my-server".into(),
            "docs".into(),
            "src/view.rs".into(),
            "servo".into(),
            "Übersicht".into(),
        ];
        let corpus = Corpus::new(items.clone(), MatchOptions::default());
        let names = |query: &str| -> Vec<&str> {
            corpus
                .search(query, SearchOptions::default())
                .into_iter()
                .map(|hit| items[hit.index].as_str())
                .collect()
        };
        assert_eq!(names("serv"), ["servo", "my-server"]);
        assert_eq!(names("sv"), ["src/view.rs", "servo", "my-server"]);
        assert_eq!(names("rs view"), ["src/view.rs"]);
        assert_eq!(names("über"), ["Übersicht"]);
        assert_eq!(names("uber"), ["Übersicht"]);
        assert!(names("zzz").is_empty());
    }

    #[test]
    fn returns_sorted_one_based_unicode_positions_and_top_k_limit() {
        let items = vec!["αβγ/view.rs".into(), "view_extra.rs".into()];
        let corpus = Corpus::new(
            items,
            MatchOptions {
                paths: true,
                ..Default::default()
            },
        );
        let hits = corpus.search(
            "rs view",
            SearchOptions {
                matching: MatchOptions {
                    paths: true,
                    ..Default::default()
                },
                limit: Some(1),
                positions: true,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].index, 0);
        assert_eq!(hits[0].positions, [5, 6, 7, 8, 10, 11]);
    }

    #[test]
    fn path_mode_prefers_basename_matches() {
        let items = vec![
            "src/composer/helpers/other.lua".into(),
            "src/composer.lua".into(),
        ];
        let opts = MatchOptions {
            paths: true,
            ..Default::default()
        };
        let corpus = Corpus::new(items.clone(), opts);
        let hits = corpus.search(
            "cmpsr",
            SearchOptions {
                matching: opts,
                limit: Some(2),
                positions: false,
            },
        );
        assert_eq!(items[hits[0].index], "src/composer.lua");
    }

    #[test]
    fn maps_grapheme_matches_back_to_unicode_codepoint_positions() {
        let items = vec!["👩‍💻 task".into(), "e\u{0301}x".into()];
        let corpus = Corpus::new(items, MatchOptions::default());
        let search = SearchOptions {
            positions: true,
            ..Default::default()
        };

        let hits = corpus.search("task", search);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].positions, [5, 6, 7, 8]);

        let (_, one_pos) = match_one("👩‍💻 task", "task", search).unwrap();
        assert_eq!(one_pos, [5, 6, 7, 8]);

        let combined = corpus.search("e", search);
        assert_eq!(combined.len(), 1);
        assert_eq!(combined[0].positions, [1, 2]);
    }
}
