//! What each turn shows, before any text is wrapped. Rows sort by visual slot.
//! Client commands always use source IDs (or stable display keys), even when
//! Lua reorders, hides or composes source items.
use super::*;
use naive_ui::{TranscriptBlock, TranscriptText, TranscriptView};

/// The inputs of a layout that stay the same for a frame.
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub window: WindowId,
    pub width: u16,
    pub version: TranscriptView,
    /// Open folds and tools of the window, by source.
    pub expanded: &'a BTreeSet<Anchor>,
}

/// Plans are cheap and stay cached. Only turns near the viewport get one.
#[derive(Default)]
pub(super) struct Projection {
    turns: BTreeMap<usize, Plan>,
}

#[derive(Default)]
pub(super) struct Plan {
    revision: Option<u64>,
    structure: Option<u64>,
    finished: bool,
    blocks: Vec<TranscriptBlock>,
    composed: HashMap<usize, Composed>,
    opened: Vec<usize>,
    pub visible: Vec<Slot>,
    slots: HashMap<usize, usize>,
    // A hidden child scrolls to its closest visible ancestor.
    hidden: HashMap<usize, usize>,
    tools: BTreeSet<usize>,
    /// Changes whenever `visible` is rebuilt.
    pub serial: u64,
}

/// What Lua made of an item, for one revision of it.
struct Composed {
    revision: u64,
    blocks: Option<Vec<TranscriptBlock>>,
}

pub(super) enum Content {
    Item(usize),
    Text(Rc<TranscriptText>),
    Lines(Rc<[naive_ui::Line]>),
    Fold(Rc<[naive_ui::Span]>),
}

pub(super) struct Slot {
    pub id: usize,
    pub content: Content,
    /// None when an earlier layout of the same ID cannot be trusted.
    pub revision: Option<u64>,
}

fn revision(turn: &Turn, source: usize) -> u64 {
    match source.checked_sub(1) {
        None => turn.prompt_status as u64,
        Some(index) => turn.items[index].revision,
    }
}

impl Plan {
    fn refresh(&mut self, session: &Session, index: usize, view: View, ui: &impl Workspace) {
        let turn = &session.turns[index];
        let stale = !self.finished && self.revision != Some(session.revision);
        let mut structural = false;
        let mut revision_only = false;
        if stale {
            self.revision = Some(session.revision);
            self.finished = finished(turn);
            let structure_changed = self.structure != Some(turn.structure_revision);
            if structure_changed {
                self.structure = Some(turn.structure_revision);
                self.blocks = if view.version.custom {
                    ui.transcript_blocks(view.window, turn, index, view.width)
                } else {
                    (0..=turn.items.len()).map(TranscriptBlock::Item).collect()
                };
                structural = true;
            }
            // Text arrives in one item at a time. Keep what Lua made of the rest.
            for source in 0..=turn.items.len() {
                let revision = revision(turn, source);
                if self.composed.get(&source).map(|c| c.revision) != Some(revision) {
                    let blocks = ui.transcript_item(turn, source, view.width);
                    let had_blocks = self
                        .composed
                        .get(&source)
                        .is_some_and(|c| c.blocks.is_some());
                    if had_blocks || blocks.is_some() {
                        structural = true;
                    } else if let Some(&slot) = self.slots.get(&source)
                        && let Some(entry) = self.visible.get_mut(slot)
                    {
                        entry.revision = Some(revision);
                        revision_only = true;
                    } else {
                        structural = true;
                    }
                    self.composed.insert(source, Composed { revision, blocks });
                }
            }
        }
        let at = |turn| Anchor {
            turn,
            item: 0,
            offset: 0,
        };
        let opened = || {
            let open = view.expanded.range(at(index)..at(index + 1));
            open.filter(|a| a.is_display()).map(|a| a.item)
        };
        if structural || !opened().eq(self.opened.iter().copied()) {
            self.opened = opened().collect();
            self.arrange(turn);
        } else if revision_only {
            self.serial += 1;
        }
    }

    fn arrange(&mut self, turn: &Turn) {
        let blocks = std::mem::take(&mut self.blocks);
        let composed = std::mem::take(&mut self.composed);
        self.visible.clear();
        self.slots.clear();
        self.hidden.clear();
        self.tools.clear();
        self.serial += 1;
        self.place(&blocks, turn, &composed, None, None);
        self.blocks = blocks;
        self.composed = composed;
    }

    /// `within` is the revision of the item that Lua composed these blocks from.
    fn place(
        &mut self,
        blocks: &[TranscriptBlock],
        turn: &Turn,
        composed: &HashMap<usize, Composed>,
        within: Option<u64>,
        closed: Option<usize>,
    ) {
        for block in blocks {
            let (id, content) = match block {
                TranscriptBlock::Item(source) => {
                    if within.is_none()
                        && let Some(Composed {
                            revision,
                            blocks: Some(blocks),
                        }) = composed.get(source)
                    {
                        // The item keeps a position where its first part is.
                        let first = closed.unwrap_or(self.visible.len());
                        self.hidden.insert(*source, first);
                        self.place(blocks, turn, composed, Some(*revision), closed);
                        continue;
                    }
                    (*source, Content::Item(*source))
                }
                TranscriptBlock::Text(text) => (text.id, Content::Text(text.clone())),
                TranscriptBlock::Lines { id, lines } => (*id, Content::Lines(lines.clone())),
                TranscriptBlock::Fold { id, summary, .. } => (*id, Content::Fold(summary.clone())),
            };
            let slot = self.visible.len();
            if let Some(parent) = closed {
                self.hidden.insert(id, parent);
            } else {
                let foldable = match content {
                    Content::Item(0) | Content::Text(_) | Content::Lines(_) => false,
                    Content::Item(i) => turn.items[i - 1].is_foldable(),
                    Content::Fold(_) => true,
                };
                if foldable {
                    self.tools.insert(slot);
                }
                self.slots.insert(id, slot);
                self.visible.push(Slot {
                    id,
                    revision: match content {
                        Content::Item(source) => Some(revision(turn, source)),
                        _ => within,
                    },
                    content,
                });
            }
            if let TranscriptBlock::Fold { children, .. } = block {
                let open = self.opened.contains(&id);
                let closed = closed.or_else(|| (!open).then_some(slot));
                self.place(children, turn, composed, within, closed);
            }
        }
    }

    /// Rows that the last visible block leaves empty after it.
    fn gap(&self, turn: &Turn, theme: &naive_ui::Theme) -> Option<usize> {
        let style = match self.visible.last()?.content {
            Content::Item(0) => &theme.prompt,
            Content::Item(i) => match turn.items[i - 1].info.kind.as_str() {
                "prompt" => &theme.prompt,
                "message" => &theme.message,
                _ => return Some(0),
            },
            _ => return Some(0),
        };
        Some(style.after.into())
    }

    fn slot(&self, source: usize) -> Option<usize> {
        self.slots.get(&source).copied()
    }
}

impl Projection {
    pub fn prune(&mut self, keep: &BTreeMap<usize, Layout>) {
        // Retain plans for visible turns plus turn 0 (used by `first_block`).
        if self.turns.len() > keep.len().saturating_add(4) {
            self.turns
                .retain(|index, _| *index == 0 || keep.contains_key(index));
        }
    }

    pub fn turn(
        &mut self,
        session: &Session,
        index: usize,
        view: View,
        ui: &impl Workspace,
    ) -> &Plan {
        let plan = self.turns.entry(index).or_default();
        plan.refresh(session, index, view, ui);
        plan
    }

    /// Match the spacing of the previous visible turn without formatting it.
    pub fn lead(
        &mut self,
        session: &Session,
        index: usize,
        view: View,
        ui: &impl Workspace,
    ) -> usize {
        let theme = ui.theme();
        (0..index)
            .rev()
            .find_map(|i| {
                self.turn(session, i, view, ui)
                    .gap(&session.turns[i], &theme)
            })
            // No leading gap before the first block.
            .unwrap_or(usize::MAX)
    }

    /// The first block of the closest visible turn in a range.
    pub fn first_block(
        &mut self,
        session: &Session,
        mut turns: impl Iterator<Item = usize>,
        view: View,
        ui: &impl Workspace,
    ) -> Option<Anchor> {
        let turn = turns.find(|&i| !self.turn(session, i, view, ui).visible.is_empty())?;
        Some(Anchor {
            turn,
            item: 0,
            offset: 0,
        })
    }

    /// The closest block that folds before or after a slot, in any turn.
    pub fn tool(
        &mut self,
        session: &Session,
        from: Anchor,
        forward: bool,
        view: View,
        ui: &impl Workspace,
    ) -> Option<Anchor> {
        let mut index = from.turn;
        loop {
            let tools = &self.turn(session, index, view, ui).tools;
            let item = match (index == from.turn, forward) {
                (true, true) => tools.range(from.item + 1..).next(),
                (true, false) => tools.range(..from.item).next_back(),
                (false, true) => tools.first(),
                (false, false) => tools.last(),
            };
            if let Some(&item) = item {
                return Some(Anchor {
                    turn: index,
                    item,
                    offset: 0,
                });
            }
            index = if forward {
                (index + 1 < session.turns.len()).then_some(index + 1)?
            } else {
                index.checked_sub(1)?
            };
        }
    }

    pub fn is_tool(&self, slot: Anchor) -> bool {
        let plan = self.turns.get(&slot.turn);
        plan.is_some_and(|plan| plan.tools.contains(&slot.item))
    }

    pub fn source(&self, slot: Anchor) -> Anchor {
        Anchor {
            item: self.content(slot).id,
            ..slot
        }
    }

    pub fn content(&self, slot: Anchor) -> &Slot {
        &self.turns[&slot.turn].visible[slot.item]
    }

    pub fn slot(&self, source: Anchor) -> Option<Anchor> {
        Some(Anchor {
            item: self.turns.get(&source.turn)?.slot(source.item)?,
            ..source
        })
    }

    pub fn position(&self, source: Anchor) -> Anchor {
        self.slot(source).unwrap_or_else(|| Anchor {
            turn: source.turn,
            item: self
                .turns
                .get(&source.turn)
                .and_then(|plan| plan.hidden.get(&source.item))
                .copied()
                .unwrap_or(0),
            offset: 0,
        })
    }
}

/// Format one block. The caller places it after the rows before it.
pub(super) fn measure_block(
    slot: &Slot,
    turn: &Turn,
    anchor: Anchor,
    mode: ToolMode,
    gap: usize,
    reader: &mut Reader,
    ui: &impl Workspace,
) -> Vec<Row> {
    let width = reader.view.width;
    let mut rows = Vec::new();
    match &slot.content {
        Content::Item(0) => {
            let source = Message::Prompt(&turn.prompt, turn.prompt_status);
            message(&mut rows, anchor, source, gap, reader, ui);
        }
        Content::Item(i) => {
            let item = &turn.items[i - 1];
            if item.info.is_tool() {
                append_tool(&mut rows, anchor, item, mode, width, ui);
            } else {
                message(&mut rows, anchor, Message::Item(*i, item), gap, reader, ui);
            }
        }
        Content::Text(block) => {
            let inner = usize::from(width - 2 * gutter(&ui.theme(), width));
            let actions = ui.transcript_actions("message", &block.text);
            let guide = block.guide.is_some() && inner >= GUIDE_MIN;
            let inner = if guide { inner - GUIDE } else { inner };
            let lines = block.format.message_rows(&block.text, inner, &actions);
            rows.extend(body(anchor, lines));
            if rows.is_empty() {
                rows.push(Row::plain(anchor, String::new()));
            }
            if guide {
                frame_rows(&mut rows);
            }
            rows[0].anchor.offset = 0;
        }
        Content::Lines(lines) => {
            rows.extend(
                (0..lines.len())
                    .map(|offset| Row::plain(Anchor { offset, ..anchor }, String::new())),
            );
        }
        Content::Fold(_) => rows.push(Row {
            part: Part::Fold,
            ..Row::plain(anchor, String::new())
        }),
    }
    rows
}
