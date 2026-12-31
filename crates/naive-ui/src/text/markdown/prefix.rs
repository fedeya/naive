use std::{cell::RefCell, rc::Rc};

use super::{Renderer, TextAction, TextRow, Writer, parse_events};

#[derive(Clone, Copy)]
pub(super) struct Checkpoint {
    /// Reused before a blank line in the new text, which is also always between
    /// two characters. Most candidates fail that check, before a long comparison.
    pub(super) byte_end: usize,
    pub(super) row_end: usize,
    pub(super) gap: bool,
}

struct PrefixCache {
    width: usize,
    text: String,
    actions: Vec<TextAction>,
    rows: Vec<Rc<TextRow>>,
    checkpoints: Vec<Checkpoint>,
}

const PREFIX_CACHE_LIMIT: usize = 8;

thread_local! {
    static PREFIXES: RefCell<Vec<PrefixCache>> = const { RefCell::new(Vec::new()) };
}

/// Whether the last line of a top-level code block closes its fence, by the
/// rule of the parser, which also ends an open fence at the end of the text.
/// When in doubt it doesn't, which only costs a layout.
pub(super) fn closed_fence(block: &str) -> bool {
    let block = block.trim_start_matches(' ');
    let Some(marker @ ('`' | '~')) = block.chars().next() else {
        return false;
    };
    let opening = block.len() - block.trim_start_matches(marker).len();
    let Some((_, line)) = block.rsplit_once('\n') else {
        return false;
    };
    let fence = line.trim_start_matches(' ');
    let indent = line.len() - fence.len();
    let fence = fence.trim_end_matches(' ');
    indent <= 3 && fence.len() >= opening && fence.chars().all(|c| c == marker)
}

fn actions_before(actions: &[TextAction], cut: usize) -> Option<&[TextAction]> {
    let idx = actions.partition_point(|a| a.range.end <= cut);
    if actions.get(idx).is_some_and(|a| a.range.start < cut) {
        return None;
    }
    Some(&actions[..idx])
}

impl PrefixCache {
    fn matching_checkpoint(
        &self,
        text: &str,
        width: usize,
        actions: &[TextAction],
    ) -> Option<Checkpoint> {
        if self.width != width {
            return None;
        }
        self.checkpoints.iter().rev().copied().find(|cp| {
            text.as_bytes()
                .get(cp.byte_end..)
                .is_some_and(|rest| rest.starts_with(b"\n\n"))
                && text.as_bytes()[..cp.byte_end] == self.text.as_bytes()[..cp.byte_end]
                && matches!(
                    (actions_before(actions, cp.byte_end), actions_before(&self.actions, cp.byte_end)),
                    (Some(new), Some(old)) if new == old
                )
        })
    }
}

struct Reused {
    checkpoint: Checkpoint,
    rows: Vec<Rc<TextRow>>,
    checkpoints: Vec<Checkpoint>,
}

fn reuse(text: &str, width: usize, actions: &[TextAction]) -> Option<Reused> {
    PREFIXES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let (index, cp) = cache.iter().enumerate().rev().find_map(|(index, entry)| {
            entry
                .matching_checkpoint(text, width, actions)
                .map(|cp| (index, cp))
        })?;
        let entry = cache.remove(index);
        let rows = entry.rows[..cp.row_end].to_vec();
        let checkpoints = entry
            .checkpoints
            .iter()
            .copied()
            .take_while(|c| c.byte_end <= cp.byte_end)
            .collect();
        cache.push(entry);
        Some(Reused {
            checkpoint: cp,
            rows,
            checkpoints,
        })
    })
}

fn remember(entry: PrefixCache, reused: bool) {
    PREFIXES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if reused {
            cache.retain(|old| {
                !(old.width == entry.width
                    && entry
                        .text
                        .starts_with(&old.text[..old.checkpoints.last().map_or(0, |c| c.byte_end)]))
            });
        }
        if cache.len() == PREFIX_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push(entry);
    });
}

pub(super) fn rows_shared(
    text: &str,
    width: usize,
    actions: &[TextAction],
    tail: Option<usize>,
) -> Vec<Rc<TextRow>> {
    let cacheable = text.len() > 256 && !text.contains("]:");
    let cached = cacheable.then(|| reuse(text, width, actions)).flatten();
    let reused = cached.is_some();
    let (cut, gap, mut rows, mut checkpoints) = match cached {
        Some(Reused {
            checkpoint: cp,
            rows,
            checkpoints,
        }) => (cp.byte_end, cp.gap, rows, checkpoints),
        None => (0, false, Vec::new(), Vec::new()),
    };
    let mut renderer = Renderer {
        actions,
        width,
        gap,
        has_prior_rows: !rows.is_empty(),
        writer: Writer {
            rows: Vec::new(),
            above: rows.last().cloned(),
        },
        source: Some(text),
        ..Default::default()
    };
    for (event, range) in parse_events(&text[cut..]) {
        renderer.event(event, range.start + cut..range.end + cut);
    }
    if cacheable {
        let base_rows = rows.len();
        checkpoints.extend(renderer.checkpoints.into_iter().map(|mut cp| {
            cp.row_end += base_rows;
            cp
        }));
    }
    let suffix = renderer.writer.rows.into_iter().map(Rc::new);
    if rows.is_empty() {
        rows = suffix.collect();
    } else {
        rows.extend(suffix);
    }
    if !checkpoints.is_empty() {
        remember(
            PrefixCache {
                width,
                text: text.to_owned(),
                actions: actions.to_vec(),
                rows: rows.clone(),
                checkpoints,
            },
            reused,
        );
    }
    if rows.is_empty() {
        return vec![Rc::new(TextRow::plain(1, String::new()))];
    }
    if let Some(limit) = tail
        && rows.len() > limit
    {
        return rows.split_off(rows.len() - limit);
    }
    rows
}

#[cfg(test)]
pub(super) fn clear() {
    PREFIXES.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
pub(super) fn cuts() -> Vec<usize> {
    PREFIXES.with(|cache| {
        let cache = cache.borrow();
        cache
            .last()
            .unwrap()
            .checkpoints
            .iter()
            .map(|cut| cut.byte_end)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_prefix_survives_eviction_after_a_fork() {
        clear();
        let prefix = format!("```\n{}\n```", "code ".repeat(60));
        let original = format!("{prefix}\n\noriginal");
        let fork = format!("{prefix}\n\nfork");
        for width in 20..20 + PREFIX_CACHE_LIMIT {
            rows_shared(&original, width, &[], None);
        }

        rows_shared(&fork, 20, &[], None);

        PREFIXES.with(|cache| {
            let cache = cache.borrow();
            assert_eq!(cache.len(), PREFIX_CACHE_LIMIT);
            assert!(
                cache
                    .iter()
                    .any(|entry| entry.width == 20 && entry.text == original)
            );
            assert!(!cache.iter().any(|entry| entry.width == 21));
        });
    }
}
