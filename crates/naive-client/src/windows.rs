//! Each Lua key owns a window until release, even when hidden.
use std::collections::HashMap;

use crate::{Anchor, App, Direction, Mode, ResourceId, SessionId, WindowId};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Resize(i8),
    ResizeCells(Direction, u16),
    DragDivider(Divider, u16, u16),
}

/// Drag targets keep their identity across redraws, independently of focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divider(WindowId);

pub struct WindowLeaf<'a> {
    pub group: &'a str,
    pub independent: bool,
    pub id: WindowId,
    pub visible: bool,
}

pub struct ViewState {
    pub resource: ResourceId,
    pub floating: bool,
    pub(crate) child: Option<WindowId>,
    pub anchor: Option<Anchor>,
}

impl ViewState {
    fn new(resource: ResourceId, anchor: Option<Anchor>) -> Self {
        Self {
            resource,
            floating: false,
            child: None,
            anchor,
        }
    }

    /// The user chose this position. None follows new output.
    pub(crate) fn move_to(&mut self, anchor: Option<Anchor>) {
        self.anchor = anchor;
    }
}

#[derive(Default)]
pub(crate) struct Windows {
    tabs: HashMap<String, Tabpage>,
    layout: Vec<LayoutSplit>,
    sizes: HashMap<String, SplitSize>,
    overlays: Vec<LayoutOverlay>,
    pending_group: Option<String>,
    next_tab: u64,
    pub pending_prompt: bool,
    pub last: HashMap<SessionId, WindowId>,
    pub visible: Vec<WindowId>,
}

struct Tabpage {
    session: Option<SessionId>,
    independent: bool,
    root: ResourceId,
    resume: Option<(WindowId, Mode)>,
    area: Bounds,
    id: WindowId,
}

mod groups;
pub use groups::ResourceError;

impl Bounds {
    pub fn overlay(self) -> Self {
        let dx = self.width / 10;
        let dy = self.height / 10;
        Self {
            x: self.x + dx,
            y: self.y + dy,
            width: self.width - 2 * dx,
            height: self.height - 2 * dy,
        }
    }

    pub(crate) fn split(self, side_by_side: bool, cut: u16) -> [Self; 3] {
        let area = self;
        let length = if side_by_side {
            area.width
        } else {
            area.height
        } - 1;
        let (mut a, mut divider, mut b) = (area, area, area);
        if side_by_side {
            a.width = cut;
            divider.x += cut;
            divider.width = 1;
            b.x = divider.x + 1;
            b.width = length - cut;
        } else {
            a.height = cut;
            divider.y += cut;
            divider.height = 1;
            b.y = divider.y + 1;
            b.height = length - cut;
        }

        [a, divider, b]
    }

    fn contains(self, x: u16, y: u16) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Clone, Copy)]
pub enum SplitSize {
    Cells(u16),
    Percent(f64),
}

impl SplitSize {
    fn retained(self, saved: Option<&Self>) -> Self {
        match (self, saved) {
            (Self::Percent(_), Some(size @ Self::Percent(_)))
            | (Self::Cells(_), Some(size @ Self::Cells(_))) => *size,
            _ => self,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct LayoutSlot {
    layer: Option<usize>,
    parent: Option<(WindowId, bool)>,
}

impl LayoutSlot {
    pub fn layer(self) -> Option<usize> {
        self.layer
    }

    pub fn child(self, divider: WindowId, second: bool) -> Self {
        Self {
            parent: Some((divider, second)),
            ..self
        }
    }
}

pub struct LayoutOverlay {
    pub area: Bounds,
    pub cover: Bounds,
    pub panels: Vec<WindowId>,
}

struct LayoutSplit {
    initial: SplitSize,
    slot: LayoutSlot,
    key: String,
    id: WindowId,
    area: Bounds,
    divider: Bounds,
    horizontal: bool,
    min: u16,
    max: u16,
    panels: Vec<(WindowId, bool)>,
}

impl LayoutSplit {
    fn length(&self) -> u16 {
        (if self.horizontal {
            self.area.width
        } else {
            self.area.height
        }) - 1
    }

    fn size_at(&self, cut: u16) -> SplitSize {
        let cut = cut.clamp(self.min, self.max);
        match self.initial {
            SplitSize::Percent(_) => {
                SplitSize::Percent(100.0 * f64::from(cut) / f64::from(self.length()))
            }
            SplitSize::Cells(_) => SplitSize::Cells(cut),
        }
    }

    fn side(&self, panel: WindowId) -> Option<bool> {
        self.panels.iter().find(|(id, _)| *id == panel).map(|p| p.1)
    }

    fn position(&self, x: u16, y: u16) -> u16 {
        if self.horizontal {
            x.saturating_sub(self.area.x)
        } else {
            y.saturating_sub(self.area.y)
        }
    }
}

impl App {
    pub fn clear_layout_splits(&mut self) {
        self.view.windows.layout.clear();
        self.view.windows.overlays.clear();
    }

    pub fn layout_overlays(&self) -> &[LayoutOverlay] {
        &self.view.windows.overlays
    }

    pub fn layout_overlay(&mut self, slot: LayoutSlot, area: Bounds, parent: Bounds) -> LayoutSlot {
        let cover = if area.x > parent.x
            && area.y > parent.y
            && area.x + area.width < parent.x + parent.width
            && area.y + area.height < parent.y + parent.height
        {
            Bounds {
                x: area.x - 1,
                y: area.y - 1,
                width: area.width + 2,
                height: area.height + 2,
            }
        } else {
            area
        };
        let layer = self.view.windows.overlays.len();
        self.view.windows.overlays.push(LayoutOverlay {
            area,
            cover,
            panels: Vec::new(),
        });
        LayoutSlot {
            layer: Some(layer),
            ..slot
        }
    }

    pub fn split_size(&self, key: &str) -> Option<SplitSize> {
        self.view.windows.sizes.get(key).copied()
    }

    pub fn release_split(&mut self, key: &str) {
        self.view.windows.sizes.remove(key);
    }

    /// The key retains the requested size when the viewport temporarily
    /// shrinks. Only the current frame owns the separator's input target.
    pub fn layout_split(
        &mut self,
        key: String,
        area: Bounds,
        horizontal: bool,
        initial: SplitSize,
        slot: LayoutSlot,
        minimum: [u16; 2],
    ) -> Result<(WindowId, [Bounds; 3]), &'static str> {
        let length = if horizontal { area.width } else { area.height };
        let min = minimum[0].max(1);
        let max = length.saturating_sub(1).saturating_sub(minimum[1].max(1));
        if max < min {
            return Err("Not enough room for layout split");
        }
        let cut = match initial.retained(self.view.windows.sizes.get(&key)) {
            SplitSize::Cells(n) => n,
            SplitSize::Percent(percent) => (percent * f64::from(length - 1) / 100.0).round() as u16,
        }
        .clamp(min, max);
        let parts = area.split(horizontal, cut);
        let id = self.panels.text(
            crate::PanelKey::global(key.as_str()),
            String::new(),
            None,
            false,
        );
        self.view.windows.layout.push(LayoutSplit {
            initial,
            slot,
            key,
            id,
            area,
            divider: parts[1],
            horizontal,
            min,
            max,
            panels: Vec::new(),
        });
        Ok((id, parts))
    }

    pub fn layout_panel(&mut self, id: WindowId, slot: LayoutSlot) {
        if let Some(layer) = slot.layer {
            self.view.windows.overlays[layer].panels.push(id);
        }
        let mut parent = slot.parent;
        for split in self.view.windows.layout.iter_mut().rev() {
            let Some((divider, second)) = parent else {
                break;
            };
            if split.id == divider {
                split.panels.push((id, second));
                parent = split.slot.parent;
            }
        }
    }

    pub fn has_layout_split(&self, id: WindowId) -> bool {
        self.view
            .windows
            .layout
            .iter()
            .any(|s| s.side(id).is_some())
    }
}

impl App {
    /// Programs in these windows keep running without a view.
    pub(crate) fn close_windows(&mut self, session: SessionId) {
        self.lifecycle(crate::Event::SessionClosed(session));
        self.view.windows.last.remove(&session);
        self.detach_matching(|resource| resource.session() == Some(session));
    }

    pub(crate) fn detach_resource(&mut self, resource: ResourceId) {
        self.detach_matching(|id| id == resource);
    }

    fn detach_matching(&mut self, matches: impl Fn(ResourceId) -> bool) {
        let keys: Vec<_> = self
            .view
            .windows
            .tabs
            .iter()
            .filter(|(_, tab)| matches(tab.root))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            let _ = self.release_window(&key);
        }
    }

    pub fn view_anchor(&self, window: WindowId, session: SessionId) -> Option<Anchor> {
        match self.panels.window(window) {
            Some(view) => view.anchor,
            None => self.view.anchors.get(&session).copied(),
        }
    }

    pub(crate) fn remember_window(&mut self, id: WindowId) {
        if let Some(ViewState {
            resource: ResourceId::Conversation(session),
            ..
        }) = self.panels.window(id)
        {
            self.view.windows.last.insert(*session, id);
            self.panels.set_transcript(Some(id));
        }
    }

    pub fn read_window(&mut self, window: WindowId, session: SessionId, anchor: Option<Anchor>) {
        if window == self.panels.native_transcript() && self.view.active == Some(session) {
            if let Some(position) = anchor {
                self.view.anchors.insert(session, position);
            } else {
                self.view.anchors.remove(&session);
            }
        } else if self.view.windows.visible.contains(&window)
            && let Some(view) = self.panels.window_mut(window)
            && view.resource == ResourceId::Conversation(session)
        {
            view.move_to(anchor);
            if anchor.is_none() {
                self.view.anchors.remove(&session);
            }
        }
    }

    /// Whether newer output can be out of sight in this window.
    pub fn reading(&self, window: WindowId, session: SessionId) -> bool {
        self.view_anchor(window, session).is_some()
    }

    pub fn divider_at(&self, x: u16, y: u16) -> Option<Divider> {
        let layer = self
            .layout_overlays()
            .iter()
            .rposition(|overlay| overlay.cover.contains(x, y));
        self.view
            .windows
            .layout
            .iter()
            .find(|s| s.slot.layer == layer && s.divider.contains(x, y))
            .map(|split| Divider(split.id))
    }

    fn resize_cells(&mut self, direction: Direction, cells: u16) -> Result<(), &'static str> {
        let horizontal = matches!(direction, Direction::Left | Direction::Right);
        let delta = match direction {
            Direction::Up | Direction::Left => -i32::from(cells),
            Direction::Down | Direction::Right => i32::from(cells),
        };
        let panel = self.panel();
        let s = self
            .view
            .windows
            .layout
            .iter()
            .rev()
            .find(|s| s.horizontal == horizontal && s.side(panel).is_some())
            .ok_or("No divider on that axis")?;
        let cut = s.position(s.divider.x, s.divider.y);
        let next = (i32::from(cut) + delta).clamp(s.min.into(), s.max.into()) as u16;
        if cut == next {
            return Err("Split reached its minimum size");
        }
        self.view
            .windows
            .sizes
            .insert(s.key.clone(), s.size_at(next));
        Ok(())
    }

    pub fn window_action(&mut self, action: WindowAction) -> Result<(), &'static str> {
        use WindowAction::*;
        match action {
            ResizeCells(direction, cells) => self.resize_cells(direction, cells),
            DragDivider(Divider(id), x, y) => {
                if let Some(s) = self.view.windows.layout.iter().find(|s| s.id == id) {
                    self.view
                        .windows
                        .sizes
                        .insert(s.key.clone(), s.size_at(s.position(x, y)));
                }
                Ok(())
            }
            Resize(amount) => {
                let (s, second) = self
                    .view
                    .windows
                    .layout
                    .iter()
                    .rev()
                    .find_map(|s| s.side(self.panel()).map(|second| (s, second)))
                    .ok_or("No visible split to resize")?;
                let change = i32::from(amount) * if second { -1 } else { 1 };
                let next = match s.initial.retained(self.view.windows.sizes.get(&s.key)) {
                    SplitSize::Percent(percent) => {
                        SplitSize::Percent((percent + f64::from(change)).clamp(10.0, 90.0))
                    }
                    SplitSize::Cells(_) => {
                        let cut = s.position(s.divider.x, s.divider.y);
                        let length = i32::from(s.length());
                        let next = ((i32::from(cut) * 100 + change * length)
                            .clamp(10 * length, 90 * length)
                            + 50)
                            / 100;
                        s.size_at(next as u16)
                    }
                };
                self.view.windows.sizes.insert(s.key.clone(), next);
                Ok(())
            }
        }
    }
}
