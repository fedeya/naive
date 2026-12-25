//! The layout sorts by visual slot. Client commands always use source IDs
//! (or stable display keys), even when Lua reorders or hides source items.
use super::*;
use naive_ui::TranscriptBlock;

#[derive(Default)]
pub(super) struct Projection {
    turns: Vec<Plan>,
    revision: Option<u64>,
    finished: usize,
    opened: BTreeSet<Anchor>,
}

#[derive(Default)]
struct Plan {
    blocks: Vec<TranscriptBlock>,
    visible: Vec<Slot>,
    slots: HashMap<usize, usize>,
    // A hidden child scrolls to its closest visible ancestor.
    hidden: HashMap<usize, usize>,
}

impl Projection {
    pub fn is_identity(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn source(&self, slot: Anchor) -> Anchor {
        let Some(plan) = self.turns.get(slot.turn) else {
            return slot;
        };
        Anchor {
            item: plan.visible[slot.item].id,
            ..slot
        }
    }

    pub fn summary(&self, slot: Anchor) -> &[naive_ui::Span] {
        &self.turns[slot.turn].visible[slot.item].summary
    }

    pub fn slot(&self, source: Anchor) -> Option<Anchor> {
        let Some(plan) = self.turns.get(source.turn) else {
            return (!source.is_display()).then_some(source);
        };
        Some(Anchor {
            item: *plan.slots.get(&source.item)?,
            ..source
        })
    }

    pub fn position(&self, source: Anchor) -> Anchor {
        self.slot(source).unwrap_or_else(|| Anchor {
            turn: source.turn,
            item: self
                .turns
                .get(source.turn)
                .and_then(|plan| plan.hidden.get(&source.item))
                .copied()
                .unwrap_or(0),
            offset: 0,
        })
    }

    pub fn refresh(
        &mut self,
        layout: &mut Layout,
        session: &Session,
        window: WindowId,
        width: u16,
        expanded: &BTreeSet<Anchor>,
        ui: &impl Workspace,
    ) {
        layout.used = true;
        let opened = expanded
            .iter()
            .copied()
            .filter(|a| a.is_display())
            .collect();
        let mut dirty: BTreeSet<_> = self
            .opened
            .symmetric_difference(&opened)
            .map(|a| a.turn)
            .collect();
        self.opened = opened;
        if self.revision != Some(session.revision) {
            self.revision = Some(session.revision);
            for (index, turn) in session.turns.iter().enumerate().skip(self.finished) {
                if index == self.turns.len() {
                    self.turns.push(Plan::default());
                }
                self.turns[index].blocks = ui.transcript_blocks(window, turn, index, width);
                dirty.insert(index);
                if !turn.active() {
                    self.finished += 1;
                }
            }
        }
        while let Some(index) = dirty.pop_first() {
            let Some(plan) = self.turns.get_mut(index) else {
                continue;
            };
            let end = layout.rows.partition_point(|r| r.anchor.turn <= index);
            let old_gap = trailing_gap(&layout.rows[..end]);
            let after = plan.measure(
                layout,
                &session.turns[index],
                index,
                width,
                &self.opened,
                ui,
            );
            // A changed trailing margin can affect the next visible block.
            if old_gap != trailing_gap(&layout.rows[..after])
                && let Some(next) = layout.rows.get(after)
            {
                dirty.insert(next.anchor.turn);
            }
        }
    }
}

struct Slot {
    summary: Box<[naive_ui::Span]>,
    id: usize,
    revision: u64,
    mode: ToolMode,
    gap: usize,
    rows: usize,
}

impl Plan {
    fn measure(
        &mut self,
        layout: &mut Layout,
        turn: &naive_client::Turn,
        index: usize,
        width: u16,
        opened: &BTreeSet<Anchor>,
        ui: &impl Workspace,
    ) -> usize {
        let mut start = layout.rows.partition_point(|r| r.anchor.turn < index);
        self.slots.clear();
        self.hidden.clear();
        let mut count = 0;
        walk(
            &self.blocks,
            index,
            opened,
            None,
            &mut |id, block, parent| {
                if let Some(parent) = parent {
                    self.hidden.insert(id, self.slots[&parent]);
                    return;
                }
                let anchor = Anchor {
                    turn: index,
                    item: count,
                    offset: 0,
                };
                self.slots.insert(id, count);
                count += 1;
                let old = self.visible.get(anchor.item);
                let gap = trailing_gap(&layout.rows[..start]);
                let mode = folded_mode(turn, id);
                let revision = match block {
                    TranscriptBlock::Item(0) => turn.prompt_status as u64,
                    TranscriptBlock::Item(i) => turn.items[i - 1].revision,
                    _ => 0,
                };
                // A delta to one source must not reformat earlier Markdown or logs.
                if let Some(slot) = old
                    && slot.id == id
                    && slot.revision == revision
                    && slot.mode == mode
                    && slot.gap == gap
                    && matches!(block, TranscriptBlock::Item(_))
                {
                    start += slot.rows;
                    return;
                }
                layout.tools.remove(&anchor);
                layout.bodies.remove(&anchor);
                let (rows, foldable) = measure_block(block, turn, anchor, mode, gap, width, ui);
                if foldable {
                    layout.tools.insert(anchor);
                }
                let slot = Slot {
                    summary: match block {
                        TranscriptBlock::Fold { summary, .. } => summary.clone().into_boxed_slice(),
                        _ => Box::default(),
                    },
                    id,
                    revision,
                    mode,
                    gap,
                    rows: rows.len(),
                };
                let end = start + old.map_or(0, |s| s.rows);
                layout.rows.splice(start..end, rows);
                start += slot.rows;
                if anchor.item == self.visible.len() {
                    self.visible.push(slot);
                } else {
                    self.visible[anchor.item] = slot;
                }
            },
        );
        let mut end = start;
        for (item, slot) in self.visible.iter().enumerate().skip(count) {
            let at = Anchor {
                turn: index,
                item,
                offset: 0,
            };
            layout.tools.remove(&at);
            layout.bodies.remove(&at);
            end += slot.rows;
        }
        self.visible.truncate(count);
        layout.rows.drain(start..end);
        start
    }
}

fn measure_block(
    block: &TranscriptBlock,
    turn: &naive_client::Turn,
    anchor: Anchor,
    mode: ToolMode,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) -> (Vec<Row>, bool) {
    let mut rows = Vec::new();
    let foldable = match block {
        TranscriptBlock::Item(0) => {
            message(
                &mut rows,
                anchor,
                Message::Prompt(&turn.prompt, turn.prompt_status),
                gap,
                width,
                ui,
            );
            false
        }
        TranscriptBlock::Item(i) => {
            let item = &turn.items[i - 1];
            append_item(&mut rows, anchor, item, mode, gap, width, ui);
            item.is_foldable()
        }
        TranscriptBlock::Text { text, .. } => {
            let inner = width - 2 * gutter(&ui.theme(), width);
            rows.extend(body(anchor, TextFormat::Plain.rows(text, inner.into())));
            rows[0].anchor.offset = 0;
            false
        }
        TranscriptBlock::Fold { .. } => {
            let mut row = Row::plain(anchor, String::new());
            row.part = Part::Fold;
            rows.push(row);
            true
        }
    };
    (rows, foldable)
}

fn walk(
    blocks: &[TranscriptBlock],
    turn: usize,
    opened: &BTreeSet<Anchor>,
    hidden: Option<usize>,
    visit: &mut impl FnMut(usize, &TranscriptBlock, Option<usize>),
) {
    for block in blocks {
        let id = match block {
            TranscriptBlock::Item(id)
            | TranscriptBlock::Text { id, .. }
            | TranscriptBlock::Fold { id, .. } => *id,
        };
        visit(id, block, hidden);
        if let TranscriptBlock::Fold { children, .. } = block {
            let parent = hidden.or_else(|| {
                (!opened.contains(&Anchor {
                    turn,
                    item: id,
                    offset: 0,
                }))
                .then_some(id)
            });
            walk(children, turn, opened, parent, visit);
        }
    }
}
