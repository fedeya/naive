//! A Lua window key names a split tree in the client. Each leaf has its own
//! reading state. Hiding a leaf preserves its identity, closing retires it.
use std::collections::{BTreeSet, HashMap};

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
    PreviousTurn,
    NextTurn,
    SelectTurn,
    SetTurn {
        cursor: usize,
        selection: Option<usize>,
    },
}

/// One leaf on each side identifies a split even when focus is elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divider(WindowId, WindowId);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct WindowLayout {
    pub header: Option<Bounds>,
    pub windows: Vec<(WindowId, Bounds)>,
    pub separators: Vec<Bounds>,
}

#[derive(Default)]
pub struct WindowOptions {
    pub follow: Option<bool>,
    pub left: Option<(ResourceId, u16)>,
    pub header_height: u16,
}

pub struct WindowLeaf<'a> {
    pub group: &'a str,
    pub independent: bool,
    pub companion: bool,
    pub id: WindowId,
    pub visible: bool,
}

pub struct ViewState {
    pub resource: ResourceId,
    pub zoomed: bool,
    pub(crate) child: Option<WindowId>,
    pub(crate) collapse_below: u16,
    pub anchor: Option<Anchor>,
    /// Opened at the first turn. Stay there until the user moves.
    pub(crate) pinned: bool,
    /// The last frame showed the newest row.
    pub(crate) at_end: bool,
    pub cursor: Option<usize>,
    pub selection: Option<usize>,
    pub block: Option<Anchor>,
    pub expanded: BTreeSet<Anchor>,
}

impl ViewState {
    fn new(resource: ResourceId, anchor: Option<Anchor>) -> Self {
        Self {
            resource,
            zoomed: false,
            child: None,
            collapse_below: 0,
            anchor,
            pinned: false,
            at_end: false,
            cursor: None,
            selection: None,
            block: None,
            expanded: BTreeSet::new(),
        }
    }

    pub fn selected(&self, turn: usize) -> bool {
        self.cursor.is_some_and(|cursor| {
            let start = self.selection.unwrap_or(cursor);
            (start.min(cursor)..=start.max(cursor)).contains(&turn)
        })
    }

    fn navigate(&mut self, action: WindowAction, last: usize) {
        let current = self
            .cursor
            .or(self.block.or(self.anchor).map(|a| a.turn))
            .unwrap_or(last)
            .min(last);
        self.block = None;
        let turn = match action {
            WindowAction::SetTurn { cursor, selection } => {
                self.selection = selection;
                cursor
            }
            WindowAction::PreviousTurn => current.saturating_sub(1),
            WindowAction::NextTurn => (current + 1).min(last),
            WindowAction::SelectTurn => {
                self.selection = if self.selection.is_some() {
                    None
                } else {
                    Some(current)
                };
                current
            }
            _ => unreachable!(),
        };
        self.cursor = Some(turn);
        self.move_to(Some(Anchor {
            turn,
            item: 0,
            offset: 0,
        }));
    }

    /// The user chose this position. None follows new output.
    pub(crate) fn move_to(&mut self, anchor: Option<Anchor>) {
        self.anchor = anchor;
        self.pinned = false;
        self.at_end = false;
    }
}

#[derive(Default)]
pub(crate) struct Windows {
    tabs: HashMap<String, Tabpage>,
    next_tab: u64,
    pub pending_prompt: bool,
    // Persist the reading position of the last view of each conversation.
    pub last: HashMap<SessionId, WindowId>,
    pub visible: Vec<WindowId>,
}

struct Tabpage {
    independent: bool,
    root: ResourceId,
    previous: Option<WindowId>,
    resume: Option<(WindowId, Mode)>,
    tree: Tree,
    // A layout-provided leaf participates in the same tree as user splits.
    companion: Option<WindowId>,
    dividers: Vec<(Divider, Bounds)>,
    area: Bounds,
    selected: WindowId,
    zoom: bool,
}

mod groups;

impl Tabpage {
    fn content(&self) -> WindowId {
        if self.companion != Some(self.selected) {
            return self.selected;
        }
        self.previous
            .filter(|&id| self.tree.contains(id))
            .or_else(|| self.tree.other(self.selected, None))
            .expect("a layout window always accompanies a regular window")
    }

    fn only_content(&self, id: WindowId) -> bool {
        self.companion != Some(id) && self.tree.other(id, self.companion).is_none()
    }

    fn sync_companion(
        &mut self,
        panels: &mut Panels,
        left: Option<(ResourceId, u16)>,
        area: Bounds,
    ) {
        if let Some(id) = self.companion {
            if left.is_some_and(|(resource, _)| panels.window(id).unwrap().resource == resource) {
                return;
            }
            if let Some(other) = self.tree.remove(id) {
                self.removed(id, other, panels);
                panels.retire(id);
            }
        }
        if let Some((resource, width)) = left {
            let id = panels.add_window(String::new(), ViewState::new(resource, None));
            let previous = std::mem::replace(&mut self.tree, Tree::Leaf(id));
            let length = area.width.saturating_sub(1).max(1);
            self.tree = Tree::Split {
                side_by_side: true,
                share: Share(width.min(length), length),
                children: Box::new([Tree::Leaf(id), previous]),
            };
            self.companion = Some(id);
        }
    }

    fn select(&mut self, id: WindowId) {
        if self.selected != id {
            self.previous = Some(self.selected);
            self.selected = id;
            self.resume = None;
        }
    }

    fn removed(&mut self, id: WindowId, fallback: WindowId, panels: &Panels) {
        if self.companion == Some(id) {
            self.companion = None;
        }
        if self.selected == id {
            self.selected = self
                .previous
                .filter(|&w| self.tree.contains(w))
                .unwrap_or(fallback);
            self.resume = None;
            self.zoom = false;
        }
        if self.previous == Some(id) || self.previous == Some(self.selected) {
            self.previous = None;
        }
        if matches!(self.tree, Tree::Leaf(_)) {
            self.zoom = false;
        }
        self.repair_root(panels);
    }

    fn retire(self, panels: &mut Panels) {
        self.tree.visit(&mut |id| {
            panels.retire(id);
        });
    }

    // A tab can outlive its original shell or plugin. Its key and remaining
    // windows stay stable when the root resource disappears.
    fn repair_root(&mut self, panels: &Panels) {
        if !self.independent {
            return;
        }
        let mut found = false;
        self.tree
            .visit(&mut |id| found |= panels.window(id).unwrap().resource == self.root);
        if !found {
            self.root = panels.window(self.content()).unwrap().resource;
        }
    }

    fn collapse_below(&self, panels: &Panels) -> u16 {
        let mut min = 0;
        self.tree
            .visit(&mut |id| min = min.max(panels.window(id).unwrap().collapse_below));
        min
    }

    fn mount(
        &mut self,
        mut area: Bounds,
        panels: &mut Panels,
        title: &str,
        header_height: u16,
    ) -> WindowLayout {
        let mut out = WindowLayout::default();
        if header_height > 0 {
            out.header = Some(Bounds {
                height: header_height,
                ..area
            });
            area.y += header_height;
            area.height -= header_height;
        }
        self.area = area;
        self.dividers.clear();
        let (width, height) = self.tree.minimum();
        if self.zoom
            || area.width < self.collapse_below(panels)
            || area.width < width
            || area.height < height
        {
            out.windows.push((self.selected, area));
        } else {
            self.tree
                .layout(area, &mut out, &mut self.dividers, self.companion);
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
            panels.show_window(*id, label, self.zoom);
        }
        out
    }

    fn split(
        &mut self,
        panels: &mut Panels,
        id: WindowId,
        resource: ResourceId,
        side_by_side: bool,
    ) -> Result<(WindowId, Bounds), &'static str> {
        let next = panels.add_window(String::new(), ViewState::new(resource, None));
        *self.tree.leaf(id).unwrap() = Tree::Split {
            side_by_side,
            share: Share(1, 2),
            children: Box::new([Tree::Leaf(id), Tree::Leaf(next)]),
        };
        let (width, height) = self.tree.minimum();
        if self.area.width < width || self.area.height < height {
            self.tree.remove(next);
            panels.retire(next);
            return Err("Not enough space to split this window");
        }
        self.zoom = false;
        let mut layout = WindowLayout::default();
        self.tree
            .layout(self.area, &mut layout, &mut Vec::new(), None);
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
    // Position relative to the subtree, with one leaf across the divider.
    To(WindowId, u16),
}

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

    fn other(&self, id: WindowId, except: Option<WindowId>) -> Option<WindowId> {
        match self {
            Self::Leaf(leaf) => (*leaf != id && Some(*leaf) != except).then_some(*leaf),
            Self::Split { children, .. } => {
                children.iter().find_map(|child| child.other(id, except))
            }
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

    // Follow the path to the leaf and move the nearest divider on the
    // requested axis. An orthogonal split does not change that axis's length.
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
            // The mouse targets the common ancestor of the two leaves.
            // Absolute positions stay accurate across queued drag events.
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

    fn layout(
        &self,
        area: Bounds,
        out: &mut WindowLayout,
        dividers: &mut Vec<(Divider, Bounds)>,
        companion: Option<WindowId>,
    ) {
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
                let (mut a, mut divider, mut b) = (area, area, area);
                if *side_by_side {
                    a.width = cut;
                    divider.x += cut;
                    divider.width = 1;
                    b.x = divider.x + 1;
                    b.width = length - cut;
                    // Only a companion on one whole side of the root split
                    // can extend beside the header. Include the drag target.
                    if let Some(header) = &mut out.header
                        && let Some(id) = companion
                        && let Some(index) = children
                            .iter()
                            .position(|child| matches!(child, Tree::Leaf(leaf) if *leaf == id))
                    {
                        let (side, main) = if index == 0 { (&mut a, b) } else { (&mut b, a) };
                        header.x = main.x;
                        header.width = main.width;
                        for rect in [side, &mut divider] {
                            rect.y = header.y;
                            rect.height += header.height;
                        }
                    }
                } else {
                    a.height = cut;
                    divider.y += cut;
                    divider.height = 1;
                    b.y = divider.y + 1;
                    b.height = length - cut;
                }
                out.separators.push(divider);
                dividers.push((Divider(children[0].first(), children[1].first()), divider));
                children[0].layout(a, out, dividers, None);
                children[1].layout(b, out, dividers, None);
            }
        }
    }
}

impl App {
    // A PTY has a single visible size. Also reuse leaves hidden by zoom.
    fn terminal_leaf(&self, target: WindowId, resource: ResourceId) -> Option<WindowId> {
        let group = self
            .windows
            .tabs
            .values()
            .find(|g| g.tree.contains(target))?;
        self.panels.iter().find_map(|(id, panel)| {
            (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                && (self.windows.visible.contains(&id) || group.tree.contains(id)))
            .then_some(id)
        })
    }

    pub(crate) fn attach_terminal(
        &mut self,
        split: TerminalSplit,
        resource: ResourceId,
    ) -> Result<Option<Bounds>, &'static str> {
        if let Some(id) = self.terminal_leaf(split.target, resource) {
            if !self.windows.visible.contains(&id)
                && let Some(group) = self.windows.tab_mut(id)
            {
                group.zoom = false;
            }
            self.focus_panel(id);
            return Ok(None);
        }
        let group = self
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
        self.windows.last.remove(&session);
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
            self.windows.tabs.retain(|key, tab| {
                if tab.tree.contains(id) && tab.only_content(id) {
                    if let Some(side) = tab.companion {
                        self.panels.retire(side);
                        self.windows.visible.retain(|&visible| visible != side);
                    }
                    closed = Some(key.clone());
                    return false;
                }
                if let Some(other) = tab.tree.remove(id) {
                    tab.removed(id, other, &self.panels);
                    fallback = Some(tab.selected);
                }
                true
            });
            if let Some(key) = closed {
                self.lifecycle(crate::Event::WindowClosed(key));
            }
            self.windows.visible.retain(|&visible| visible != id);
            self.windows.last.retain(|_, last| *last != id);
            let focused = self.panels.owner(self.panel()) == id;
            self.panels.retire(id);
            if focused {
                let capture = self.mode == Mode::Terminal;
                self.mode = Mode::Normal;
                if let Some(other) = fallback {
                    self.focus_panel(other);
                    if capture && self.window_terminal(other).is_some() {
                        self.remember_terminal(other);
                        self.mode = Mode::Terminal;
                    }
                }
            }
        }
    }

    pub fn view_anchor(&self, window: WindowId, session: SessionId) -> Option<Anchor> {
        match self.panels.window(window) {
            Some(view) => view.anchor,
            None => self.anchors.get(&session).copied(),
        }
    }

    pub(crate) fn remember_window(&mut self, id: WindowId) {
        let Some(group) = self.windows.tab_mut(id) else {
            return;
        };
        group.select(id);
        if let ResourceId::Conversation(session) = self.panels.window(id).unwrap().resource {
            self.windows.last.insert(session, id);
            self.panels.set_transcript(Some(id));
        }
    }

    pub(crate) fn read_window(
        &mut self,
        window: WindowId,
        session: SessionId,
        anchor: Option<Anchor>,
    ) {
        if window == self.panels.native_transcript() && self.active == Some(session) {
            if let Some(position) = anchor {
                self.anchors.insert(session, position);
            } else {
                self.anchors.remove(&session);
            }
        } else if self.windows.visible.contains(&window)
            && let Some(view) = self.panels.window_mut(window)
            && view.resource == ResourceId::Conversation(session)
        {
            view.move_to(anchor);
            view.block = None;
            view.cursor = None;
            view.selection = None;
            if anchor.is_none() {
                self.anchors.remove(&session);
            }
        }
    }

    /// The renderer reports whether a window with a reading position shows the
    /// newest row. Only layout knows, since folding, resizing or a shorter
    /// footer can reach the end without a scroll. Resume following there, but
    /// keep the selected block. Return whether the frame is now out of date.
    pub fn settle_window(&mut self, window: WindowId, session: SessionId, at_end: bool) -> bool {
        let Some(view) = self.panels.window_mut(window) else {
            return at_end && self.anchors.remove(&session).is_some();
        };
        if view.resource != ResourceId::Conversation(session) {
            return false;
        }
        let changed = std::mem::replace(&mut view.at_end, at_end) != at_end;
        if !at_end || view.pinned {
            return changed;
        }
        self.anchors.remove(&session);
        view.anchor.take().is_some()
    }

    /// Whether newer output can be out of sight in this window.
    pub fn reading(&self, window: WindowId, session: SessionId) -> bool {
        self.view_anchor(window, session).is_some()
            && self.panels.window(window).is_none_or(|view| !view.at_end)
    }

    pub fn divider_at(&self, x: u16, y: u16) -> Option<Divider> {
        self.windows
            .tabs
            .values()
            .filter(|tab| !tab.zoom && self.windows.visible.contains(&tab.selected))
            .flat_map(|tab| &tab.dividers)
            .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .map(|&(divider, _)| divider)
    }

    pub fn window_action(&mut self, action: WindowAction) -> Result<(), &'static str> {
        use WindowAction::*;
        let id = match action {
            DragDivider(Divider(first, second), ..) => {
                if !self.windows.visible.contains(&first) || !self.windows.visible.contains(&second)
                {
                    return Ok(());
                }
                first
            }
            _ => self.panels.owner(self.panel()),
        };
        let group = self.windows.tab_mut(id).ok_or("Focus a window first")?;
        let terminal = matches!(group.root, ResourceId::Terminal(_));
        let resource = self.panels.window(id).unwrap().resource;
        let mut target = id;
        match action {
            PreviousTurn | NextTurn | SelectTurn | SetTurn { .. } => {
                let session = self.active.ok_or("Open a session first")?;
                if self.panels.window(id).unwrap().resource != ResourceId::Conversation(session) {
                    return Err("Focus a conversation window first");
                }
                let last = self
                    .workspace
                    .get(session)
                    .and_then(|s| s.turns.len().checked_sub(1))
                    .ok_or("No turns yet")?;
                if let SetTurn { cursor, selection } = action
                    && (cursor > last || selection.is_some_and(|i| i > last))
                {
                    return Err("Turn outside loaded history");
                }
                self.panels.window_mut(id).unwrap().navigate(action, last);
            }
            SplitRight | SplitDown => {
                if terminal && matches!(resource, ResourceId::Terminal(_)) {
                    return Err("Use a shell split in a terminal group");
                }
                let session = self.active.ok_or("Open a session first")?;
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
                group.zoom = !group.zoom;
                // Layout callbacks read the selected window before the next mount.
                self.panels.window_mut(id).unwrap().zoomed = group.zoom;
            }
            DragDivider(divider, x, y) => {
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
                    .resize_cells(id, horizontal, length, ResizeTarget::To(divider.1, cell));
                return Ok(());
            }
            ResizeCells(direction, cells) => {
                let (width, height) = group.tree.minimum();
                if group.zoom || group.area.width < width || group.area.height < height {
                    return Err("Split is not visible");
                }
                let horizontal = matches!(direction, Direction::Left | Direction::Right);
                let length = if horizontal {
                    group.area.width
                } else {
                    group.area.height
                };
                let delta = match direction {
                    Direction::Up | Direction::Left => -i32::from(cells),
                    Direction::Down | Direction::Right => i32::from(cells),
                };
                match group
                    .tree
                    .resize_cells(id, horizontal, length, ResizeTarget::By(delta))
                {
                    // Moving a divider leaves the focused input and its mode intact.
                    Some(true) => return Ok(()),
                    Some(false) => return Err("Split reached its minimum size"),
                    None => return Err("No divider on that axis"),
                }
            }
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
        self.terminal_fullscreen = false;
        if self.mode != Mode::Terminal || target != id {
            self.mode = Mode::Normal;
            if target != id {
                self.focus_panel(target);
            }
            if terminal && self.window_terminal(target).is_some() {
                self.mode = Mode::Terminal;
            }
        }
        Ok(())
    }
}
