//! A Lua window key names a split tree in the client. Each leaf has its own
//! reading state. Hiding a leaf preserves its identity, closing retires it.
use std::collections::HashMap;

use crate::{Anchor, App, Direction, Mode, Panels, ResourceId, SessionId, TerminalSplit, WindowId};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    SplitRight,
    SplitDown,
    Close,
    Swap,
    Resize(i8),
    ResizeCells(Direction, u16),
    DragDivider(Divider, u16, u16),
    Zoom,
}

/// Drag targets keep their identity across redraws, independently of focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Divider {
    Windows(WindowId, WindowId),
    Layout(WindowId),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct WindowLayout {
    pub windows: Vec<(WindowId, Bounds)>,
    pub separators: Vec<Bounds>,
}

pub struct WindowLeaf<'a> {
    pub group: &'a str,
    pub independent: bool,
    pub id: WindowId,
    pub visible: bool,
}

pub struct ViewState {
    pub resource: ResourceId,
    pub zoomed: bool,
    pub floating: bool,
    pub(crate) child: Option<WindowId>,
    pub(crate) collapse_below: u16,
    pub anchor: Option<Anchor>,
}

impl ViewState {
    fn new(resource: ResourceId, anchor: Option<Anchor>) -> Self {
        Self {
            resource,
            zoomed: false,
            floating: false,
            child: None,
            collapse_below: 0,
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
    previous: Option<WindowId>,
    resume: Option<(WindowId, Mode)>,
    tree: Tree,
    dividers: Vec<(Divider, Bounds)>,
    area: Bounds,
    selected: WindowId,
    zoom: bool,
    overlay: Option<WindowId>,
}

mod groups;

impl Tabpage {
    fn select(&mut self, id: WindowId) {
        if self.selected != id {
            self.previous = Some(self.selected);
            self.selected = id;
            self.resume = None;
        }
    }

    fn zoomed(&self) -> Option<WindowId> {
        if !self.zoom {
            None
        } else if self.overlay == Some(self.selected) {
            self.previous
        } else {
            Some(self.selected)
        }
    }

    fn sync_placement(&self, panels: &mut Panels) {
        let zoomed = self.zoomed();
        self.tree.visit(&mut |id| {
            let view = panels.window_mut(id).unwrap();
            view.floating = self.overlay == Some(id);
            view.zoomed = zoomed == Some(id);
        });
    }

    fn removed(&mut self, id: WindowId, fallback: WindowId, panels: &mut Panels) {
        let was_overlay = self.overlay == Some(id);
        if was_overlay {
            self.overlay = None;
        }
        if self.selected == id {
            self.selected = self
                .previous
                .filter(|&w| self.tree.contains(w))
                .unwrap_or(fallback);
            self.resume = None;
            self.zoom &= was_overlay;
        }
        if self.previous == Some(id) || self.previous == Some(self.selected) {
            self.previous = None;
        }
        if matches!(self.tree, Tree::Leaf(_)) {
            self.zoom = false;
            self.overlay = None;
        }
        self.sync_placement(panels);
        self.repair_root(panels);
    }

    fn retire(self, panels: &mut Panels) {
        self.tree.visit(&mut |id| {
            panels.retire(id);
        });
    }

    fn repair_root(&mut self, panels: &Panels) {
        if !self.independent {
            return;
        }
        let mut found = false;
        self.tree
            .visit(&mut |id| found |= panels.window(id).unwrap().resource == self.root);
        if !found {
            self.root = panels.window(self.selected).unwrap().resource;
        }
    }

    fn collapse_below(&self, panels: &Panels) -> u16 {
        let mut min = 0;
        self.tree
            .visit(&mut |id| min = min.max(panels.window(id).unwrap().collapse_below));
        min
    }

    fn mount(&mut self, area: Bounds, panels: &mut Panels, title: &str) -> WindowLayout {
        self.sync_placement(panels);
        self.area = area;
        self.dividers.clear();
        let (width, height) = self.tree.minimum();
        let mut out = WindowLayout::default();
        if let Some(id) = self.overlay {
            let mut behind = self.tree.clone();
            if let Some(other) = behind.remove(id) {
                let (w, h) = behind.minimum();
                if let Some(zoomed) = self.zoomed().filter(|id| behind.contains(*id)) {
                    out.windows.push((zoomed, area));
                } else if area.width >= w && area.height >= h {
                    behind.layout(area, &mut out, &mut Vec::new());
                } else {
                    out.windows.push((other, area));
                }
            }
            out.windows.push((id, area.overlay()));
        } else if self.zoom
            || area.width < self.collapse_below(panels)
            || area.width < width
            || area.height < height
        {
            out.windows.push((self.selected, area));
        } else {
            self.tree.layout(area, &mut out, &mut self.dividers);
        }
        for (id, _) in &out.windows {
            let label = if matches!(self.root, ResourceId::Conversation(_))
                && matches!(
                    panels.window(*id).unwrap().resource,
                    ResourceId::Terminal(_)
                ) {
                "Terminal"
            } else {
                title
            };
            panels.show_window(*id, label, self.zoomed() == Some(*id));
        }
        out
    }

    fn insert_leaf(
        &mut self,
        panels: &mut Panels,
        id: WindowId,
        resource: ResourceId,
        side_by_side: bool,
    ) -> WindowId {
        let next = panels.add_window(String::new(), ViewState::new(resource, None));
        self.tree.split_leaf(id, next, side_by_side);
        next
    }

    fn split(
        &mut self,
        panels: &mut Panels,
        id: WindowId,
        resource: ResourceId,
        side_by_side: bool,
    ) -> Result<(WindowId, Bounds), &'static str> {
        let next = self.insert_leaf(panels, id, resource, side_by_side);
        if let Err(reason) = self.tree.check_size(self.area) {
            self.tree.remove(next);
            panels.retire(next);
            return Err(reason);
        }
        self.zoom = false;
        if self.overlay == Some(id) {
            self.overlay = None;
        }
        let mut layout = WindowLayout::default();
        self.tree.layout(self.area, &mut layout, &mut Vec::new());
        Ok(layout
            .windows
            .into_iter()
            .find(|(id, _)| *id == next)
            .unwrap())
    }
}

/// Keep cell-based changes exact, even on a display wider than 100 columns.
#[derive(Clone, Copy)]
struct Share(u16, u16);

impl Share {
    fn of(self, length: u16) -> u16 {
        (u32::from(length) * u32::from(self.0) / u32::from(self.1)) as u16
    }
}

#[derive(Clone, Copy)]
enum ResizeTarget {
    By(i32),
    To(WindowId, u16),
}

#[derive(Clone)]
enum Tree {
    Leaf(WindowId),
    Split {
        side_by_side: bool,
        share: Share,
        children: Box<[Tree; 2]>,
    },
}

impl Tree {
    fn visit(&self, f: &mut impl FnMut(WindowId)) {
        match self {
            Self::Leaf(id) => f(*id),
            Self::Split { children, .. } => {
                children[0].visit(f);
                children[1].visit(f);
            }
        }
    }

    fn first(&self) -> WindowId {
        match self {
            Self::Leaf(id) => *id,
            Self::Split { children, .. } => children[0].first(),
        }
    }

    fn contains(&self, id: WindowId) -> bool {
        match self {
            Self::Leaf(leaf) => *leaf == id,
            Self::Split { children, .. } => children.iter().any(|child| child.contains(id)),
        }
    }

    fn leaf(&mut self, id: WindowId) -> Option<&mut Self> {
        match self {
            Self::Leaf(leaf) if *leaf == id => Some(self),
            Self::Leaf(_) => None,
            Self::Split { children, .. } => children.iter_mut().find_map(|c| c.leaf(id)),
        }
    }

    fn parent(&mut self, id: WindowId) -> Option<(&mut Self, usize)> {
        if let Self::Split { children, .. } = self
            && let Some(side) = children
                .iter()
                .position(|c| matches!(c, Self::Leaf(i) if *i == id))
        {
            return Some((self, side));
        }
        match self {
            Self::Split { children, .. } => children.iter_mut().find_map(|c| c.parent(id)),
            Self::Leaf(_) => None,
        }
    }

    fn remove(&mut self, id: WindowId) -> Option<WindowId> {
        let (parent, side) = self.parent(id)?;
        let Tree::Split { children, .. } = parent else {
            unreachable!()
        };
        let other = std::mem::replace(&mut children[1 - side], Tree::Leaf(id));
        let target = other.first();
        *parent = other;
        Some(target)
    }

    fn split_leaf(&mut self, id: WindowId, next: WindowId, side_by_side: bool) {
        *self.leaf(id).unwrap() = Tree::Split {
            side_by_side,
            share: Share(1, 2),
            children: Box::new([Tree::Leaf(id), Tree::Leaf(next)]),
        };
    }

    fn check_size(&self, area: Bounds) -> Result<(), &'static str> {
        let (width, height) = self.minimum();
        if area.width < width || area.height < height {
            return Err("Not enough space to split this window");
        }
        Ok(())
    }

    fn minimum(&self) -> (u16, u16) {
        match self {
            Self::Leaf(_) => (12, 4),
            Self::Split {
                side_by_side,
                children,
                ..
            } => {
                let (w, h) = children[0].minimum();
                let (x, y) = children[1].minimum();
                if *side_by_side {
                    (w + 1 + x, h.max(y))
                } else {
                    (w.max(x), h + 1 + y)
                }
            }
        }
    }

    fn resize_cells(
        &mut self,
        id: WindowId,
        horizontal: bool,
        length: u16,
        target: ResizeTarget,
    ) -> Option<bool> {
        let Self::Split {
            side_by_side,
            share,
            children,
        } = self
        else {
            return None;
        };
        let side = usize::from(!children[0].contains(id));
        if *side_by_side != horizontal {
            return children[side].resize_cells(id, horizontal, length, target);
        }
        let length = length - 1;
        let (min, max) = Self::limits(children, horizontal, length);
        let cut = share.of(length).clamp(min, max);
        let child_length = if side == 0 { cut } else { length - cut };
        let next = match target {
            ResizeTarget::By(delta) => {
                if let Some(changed) =
                    children[side].resize_cells(id, horizontal, child_length, target)
                {
                    return Some(changed);
                }
                (i32::from(cut) + delta).clamp(i32::from(min), i32::from(max)) as u16
            }
            ResizeTarget::To(other, cell) if children[side].contains(other) => {
                let offset = if side == 0 { 0 } else { cut + 1 };
                return children[side].resize_cells(
                    id,
                    horizontal,
                    child_length,
                    ResizeTarget::To(other, cell.saturating_sub(offset)),
                );
            }
            ResizeTarget::To(_, cell) => cell.clamp(min, max),
        };
        if next == cut {
            return Some(false);
        }
        *share = Share(next, length);
        Some(true)
    }

    fn limits(children: &[Tree; 2], horizontal: bool, length: u16) -> (u16, u16) {
        let axis = |(w, h)| if horizontal { w } else { h };
        (
            axis(children[0].minimum()),
            length - axis(children[1].minimum()),
        )
    }

    fn layout(&self, area: Bounds, out: &mut WindowLayout, dividers: &mut Vec<(Divider, Bounds)>) {
        match self {
            Self::Leaf(id) => out.windows.push((*id, area)),
            Self::Split {
                side_by_side,
                share,
                children,
            } => {
                let length = if *side_by_side {
                    area.width
                } else {
                    area.height
                } - 1;
                let (min, max) = Self::limits(children, *side_by_side, length);
                let cut = share.of(length).clamp(min, max);
                let [a, divider, b] = area.split(*side_by_side, cut);
                out.separators.push(divider);
                dividers.push((
                    Divider::Windows(children[0].first(), children[1].first()),
                    divider,
                ));
                children[0].layout(a, out, dividers);
                children[1].layout(b, out, dividers);
            }
        }
    }
}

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

    fn split(self, side_by_side: bool, cut: u16) -> [Self; 3] {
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

    pub fn layout_window(
        &mut self,
        slot: LayoutSlot,
        id: WindowId,
        area: Bounds,
        viewport: Bounds,
    ) -> LayoutSlot {
        let view = self.panels.window_mut(id).unwrap();
        if view.floating {
            return self.layout_overlay(slot, area, viewport);
        }
        view.floating = slot.layer.is_some();
        slot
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
        let id = self.panels.text(&key, String::new(), None, false);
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
    fn terminal_leaf(&self, target: WindowId, resource: ResourceId) -> Option<WindowId> {
        let group = self
            .view
            .windows
            .tabs
            .values()
            .find(|g| g.tree.contains(target))?;
        self.panels.iter().find_map(|(id, panel)| {
            (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                && (self.view.windows.visible.contains(&id) || group.tree.contains(id)))
            .then_some(id)
        })
    }

    pub(crate) fn check_split(&self, split: TerminalSplit) -> Result<(), &'static str> {
        let group = self
            .view
            .windows
            .tabs
            .values()
            .find(|g| g.tree.contains(split.target))
            .ok_or("Focus a window first")?;
        let mut tree = group.tree.clone();
        tree.split_leaf(split.target, split.target, split.side_by_side);
        tree.check_size(group.area)
    }

    pub(crate) fn attach_terminal(
        &mut self,
        split: TerminalSplit,
        resource: ResourceId,
    ) -> Result<Option<Bounds>, &'static str> {
        if let Some(id) = self.terminal_leaf(split.target, resource) {
            if !self.view.windows.visible.contains(&id)
                && let Some(group) = self.view.windows.tab_mut(id)
            {
                group.zoom = false;
            }
            self.focus_panel(id);
            return Ok(None);
        }
        if let Some(handler) = &self.handles_split
            && let Some((key, group)) = self
                .view
                .windows
                .tabs
                .iter()
                .find(|(_, g)| g.tree.contains(split.target))
            && matches!(group.tree, Tree::Leaf(_))
            && handler(key, None)
        {
            if let Some(view) = self.window_leaves().into_iter().find(|view| {
                self.panels
                    .window(view.id)
                    .is_some_and(|v| v.resource == resource)
                    && handler(key, Some(view.group))
            }) {
                let (id, group) = (view.id, view.group.to_owned());
                self.resume_leaf(id, group);
                return Ok(None);
            }
            self.check_split(split)?;
            let area = group.area;
            let length = if split.side_by_side {
                area.width
            } else {
                area.height
            };
            let bounds = area.split(split.side_by_side, (length - 1) / 2)[2];
            let (_, id) =
                self.open_group(resource, false, Some((key.to_owned(), split.side_by_side)));
            self.focus_panel(id);
            return Ok(Some(bounds));
        }
        let group = self
            .view
            .windows
            .tab_mut(split.target)
            .ok_or("Focus a window first")?;
        let (id, bounds) =
            group.split(&mut self.panels, split.target, resource, split.side_by_side)?;
        self.focus_panel(id);
        Ok(Some(bounds))
    }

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
        let ids: Vec<_> = self
            .panels
            .iter()
            .filter_map(|(id, panel)| {
                panel
                    .view
                    .as_ref()
                    .filter(|view| matches(view.resource))
                    .map(|_| id)
            })
            .collect();
        for id in ids {
            let mut fallback = None;
            let mut closed = None;
            self.view.windows.tabs.retain(|key, tab| {
                if matches!(tab.tree, Tree::Leaf(leaf) if leaf == id) {
                    closed = Some(key.clone());
                    return false;
                }
                if let Some(other) = tab.tree.remove(id) {
                    tab.removed(id, other, &mut self.panels);
                    fallback = Some(tab.selected);
                }
                true
            });
            if let Some(key) = closed {
                self.lifecycle(crate::Event::WindowClosed(key));
            }
            self.view.windows.visible.retain(|&visible| visible != id);
            self.view.windows.last.retain(|_, last| *last != id);
            let focused = self.panels.owner(self.panel()) == id;
            self.panels.retire(id);
            if focused {
                let capture = self.view.mode == Mode::Terminal;
                self.view.mode = Mode::Normal;
                if let Some(other) = fallback {
                    self.focus_panel(other);
                    if capture && self.window_terminal(other).is_some() {
                        self.remember_terminal(other);
                        self.view.mode = Mode::Terminal;
                    }
                }
            }
        }
    }

    pub fn view_anchor(&self, window: WindowId, session: SessionId) -> Option<Anchor> {
        match self.panels.window(window) {
            Some(view) => view.anchor,
            None => self.view.anchors.get(&session).copied(),
        }
    }

    pub(crate) fn remember_window(&mut self, id: WindowId) {
        let Some(group) = self.view.windows.tab_mut(id) else {
            return;
        };
        group.select(id);
        if let ResourceId::Conversation(session) = self.panels.window(id).unwrap().resource {
            self.view.windows.last.insert(session, id);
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
        if let Some(split) = self
            .view
            .windows
            .layout
            .iter()
            .find(|s| s.slot.layer == layer && s.divider.contains(x, y))
        {
            return Some(Divider::Layout(split.id));
        }
        self.view
            .windows
            .tabs
            .values()
            .filter(|tab| !tab.zoom && self.view.windows.visible.contains(&tab.selected))
            .filter(|tab| {
                self.layout_overlays().iter().position(|overlay| {
                    overlay
                        .panels
                        .iter()
                        .any(|&id| tab.tree.contains(self.panels.owner(id)))
                }) == layer
            })
            .flat_map(|tab| &tab.dividers)
            .find(|(_, r)| r.contains(x, y))
            .map(|&(divider, _)| divider)
    }

    fn resize_cells(
        &mut self,
        id: WindowId,
        direction: Direction,
        cells: u16,
    ) -> Result<(), &'static str> {
        let horizontal = matches!(direction, Direction::Left | Direction::Right);
        let delta = match direction {
            Direction::Up | Direction::Left => -i32::from(cells),
            Direction::Down | Direction::Right => i32::from(cells),
        };
        if let Some(group) = self.view.windows.tab_mut(id) {
            let (width, height) = group.tree.minimum();
            if !group.zoom
                && !group.dividers.is_empty()
                && group.area.width >= width
                && group.area.height >= height
            {
                let length = if horizontal {
                    group.area.width
                } else {
                    group.area.height
                };
                if let Some(changed) =
                    group
                        .tree
                        .resize_cells(id, horizontal, length, ResizeTarget::By(delta))
                {
                    return changed
                        .then_some(())
                        .ok_or("Split reached its minimum size");
                }
            }
        }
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
        let id = match action {
            DragDivider(Divider::Layout(id), x, y) => {
                if let Some(s) = self.view.windows.layout.iter().find(|s| s.id == id) {
                    self.view
                        .windows
                        .sizes
                        .insert(s.key.clone(), s.size_at(s.position(x, y)));
                }
                return Ok(());
            }
            DragDivider(Divider::Windows(first, second), ..) => {
                if !self.view.windows.visible.contains(&first)
                    || !self.view.windows.visible.contains(&second)
                {
                    return Ok(());
                }
                first
            }
            _ => self.panels.owner(self.panel()),
        };
        if let ResizeCells(direction, cells) = action {
            return self.resize_cells(id, direction, cells);
        }
        if let Resize(amount) = action
            && !self
                .view
                .windows
                .tabs
                .values()
                .any(|tab| matches!(tab.tree, Tree::Split { .. }) && tab.tree.contains(id))
            && let Some((s, second)) = self
                .view
                .windows
                .layout
                .iter()
                .rev()
                .find_map(|s| s.side(self.panel()).map(|second| (s, second)))
        {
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
            return Ok(());
        }
        let group = self
            .view
            .windows
            .tab_mut(id)
            .ok_or("Focus a window first")?;
        let terminal = matches!(group.root, ResourceId::Terminal(_));
        let resource = self.panels.window(id).unwrap().resource;
        let mut target = id;
        match action {
            SplitRight | SplitDown => {
                if terminal && matches!(resource, ResourceId::Terminal(_)) {
                    return Err("Use a shell split in a terminal group");
                }
                let session = self.view.active.ok_or("Open a session first")?;
                target = group
                    .split(
                        &mut self.panels,
                        id,
                        if matches!(resource, ResourceId::Plugin(..)) {
                            resource
                        } else {
                            ResourceId::Conversation(session)
                        },
                        action == SplitRight,
                    )?
                    .0;
                if matches!(resource, ResourceId::Plugin(..)) {
                    let threshold = self.panels.window(id).unwrap().collapse_below;
                    self.panels.window_mut(target).unwrap().collapse_below = threshold;
                }
            }
            Close => return self.close_window(id.get()),
            Zoom => {
                if matches!(group.tree, Tree::Leaf(_)) {
                    return Err("Only one window");
                }
                group.zoom = group.overlay.take().is_some() || !group.zoom;
                group.sync_placement(&mut self.panels);
            }
            DragDivider(divider @ Divider::Windows(_, second), x, y) => {
                let Some((_, area)) = group.dividers.iter().find(|(d, _)| *d == divider) else {
                    return Ok(());
                };
                let horizontal = area.width == 1;
                let (length, cell) = if horizontal {
                    (group.area.width, x.saturating_sub(group.area.x))
                } else {
                    (group.area.height, y.saturating_sub(group.area.y))
                };
                group
                    .tree
                    .resize_cells(id, horizontal, length, ResizeTarget::To(second, cell));
                return Ok(());
            }
            ResizeCells(..) | DragDivider(Divider::Layout(_), ..) => unreachable!(),
            Swap | Resize(_) => {
                let (parent, side) = group.tree.parent(id).ok_or("Only one window")?;
                let Tree::Split {
                    children, share, ..
                } = parent
                else {
                    unreachable!()
                };
                match action {
                    Swap => {
                        children.swap(0, 1);
                        share.0 = share.1 - share.0;
                    }
                    Resize(amount) => {
                        let change = i16::from(amount) * if side == 0 { 1 } else { -1 };
                        *share = Share(
                            share.of(100).saturating_add_signed(change).clamp(10, 90),
                            100,
                        );
                    }
                    _ => unreachable!(),
                }
                group.zoom = false;
                self.panels.window_mut(id).unwrap().zoomed = false;
            }
        }
        if self.view.mode != Mode::Terminal || target != id {
            self.view.mode = Mode::Normal;
            if target != id {
                self.focus_panel(target);
            }
            if terminal && self.window_terminal(target).is_some() {
                self.view.mode = Mode::Terminal;
            }
        }
        Ok(())
    }
}
