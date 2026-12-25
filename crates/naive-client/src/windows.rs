//! A Lua window key names a split tree within a session. Each leaf has its own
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
    Zoom,
    PreviousTurn,
    NextTurn,
    SelectTurn,
    SetTurn {
        cursor: usize,
        selection: Option<usize>,
    },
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
    pub(crate) child: Option<WindowId>,
    pub(crate) collapse_below: u16,
    pub anchor: Option<Anchor>,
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
        self.anchor = Some(Anchor {
            turn,
            item: 0,
            offset: 0,
        });
    }
}

#[derive(Default)]
pub(crate) struct Windows {
    // A focused conversation can borrow a slot in another session's tree.
    pub host: Option<SessionId>,
    return_focus: HashMap<Option<SessionId>, (WindowId, Mode)>,
    groups: HashMap<Option<SessionId>, HashMap<String, Group>>,
    pub focused: HashMap<SessionId, WindowId>,
    pub last: HashMap<SessionId, WindowId>,
    pub visible: Vec<WindowId>,
}

struct Group {
    independent: bool,
    root: ResourceId,
    capture: bool,
    tree: Tree,
    area: Bounds,
    selected: WindowId,
    zoom: bool,
}

mod groups;

impl Group {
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
            self.root = panels.window(self.selected).unwrap().resource;
        }
    }

    fn collapse_below(&self, panels: &Panels) -> u16 {
        let mut min = 0;
        self.tree
            .visit(&mut |id| min = min.max(panels.window(id).unwrap().collapse_below));
        min
    }

    fn mount(&mut self, area: Bounds, panels: &mut Panels, title: &str) -> Vec<(WindowId, Bounds)> {
        self.area = area;
        let (width, height) = self.tree.minimum();
        let mut out = Vec::new();
        if self.zoom
            || area.width < self.collapse_below(panels)
            || area.width < width
            || area.height < height
        {
            out.push((self.selected, area));
        } else {
            self.tree.layout(area, &mut out);
        }
        for (id, _) in &out {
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
        let mut layout = Vec::new();
        self.tree.layout(self.area, &mut layout);
        Ok(layout.into_iter().find(|(id, _)| *id == next).unwrap())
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
                    (w + x, h.max(y))
                } else {
                    (w.max(x), h + y)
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
        delta: i32,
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
            return children[side].resize_cells(id, horizontal, length, delta);
        }
        let (min, max) = Self::limits(children, horizontal, length);
        let cut = share.of(length).clamp(min, max);
        let child_length = if side == 0 { cut } else { length - cut };
        if let Some(changed) = children[side].resize_cells(id, horizontal, child_length, delta) {
            return Some(changed);
        }
        let next = (i32::from(cut) + delta).clamp(i32::from(min), i32::from(max)) as u16;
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

    fn layout(&self, area: Bounds, out: &mut Vec<(WindowId, Bounds)>) {
        match self {
            Self::Leaf(id) => out.push((*id, area)),
            Self::Split {
                side_by_side,
                share,
                children,
            } => {
                let length = if *side_by_side {
                    area.width
                } else {
                    area.height
                };
                let (min, max) = Self::limits(children, *side_by_side, length);
                let cut = share.of(length).clamp(min, max);
                let (mut a, mut b) = (area, area);
                if *side_by_side {
                    a.width = cut;
                    b.x += cut;
                    b.width -= cut;
                } else {
                    a.height = cut;
                    b.y += cut;
                    b.height -= cut;
                }
                children[0].layout(a, out);
                children[1].layout(b, out);
            }
        }
    }
}

impl App {
    // A PTY has a single visible size. Also reuse leaves hidden by zoom.
    fn terminal_leaf(&self, target: WindowId, resource: ResourceId) -> Option<WindowId> {
        let group = self
            .windows
            .groups
            .get(&self.window_host())?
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
                && let Some(group) = self.windows.group_mut(self.window_host(), id)
            {
                group.zoom = false;
            }
            self.focus_panel(id);
            return Ok(None);
        }
        let group = self
            .windows
            .group_mut(self.window_host(), split.target)
            .ok_or("Focus a window first")?;
        let (id, bounds) =
            group.split(&mut self.panels, split.target, resource, split.side_by_side)?;
        self.focus_panel(id);
        Ok(Some(bounds))
    }

    /// Programs in these windows keep running without a view.
    pub(crate) fn close_windows(&mut self, session: SessionId) {
        self.lifecycle(crate::Event::SessionClosed(session));
        self.windows.return_focus.remove(&Some(session));
        let mut closed = Vec::new();
        for group in self
            .windows
            .groups
            .remove(&Some(session))
            .iter()
            .flat_map(HashMap::values)
        {
            group.tree.visit(&mut |id| closed.push(id));
        }
        for id in closed {
            self.windows.visible.retain(|visible| *visible != id);
            self.panels.retire(id);
        }
        self.windows.focused.remove(&session);
        self.windows
            .last
            .retain(|_, id| self.panels.window(*id).is_some());
        self.windows.last.remove(&session);
        if self.windows.host == Some(session) {
            self.windows.host = None;
        }
        self.detach_resource(ResourceId::Conversation(session));
    }

    pub(crate) fn detach_resource(&mut self, resource: ResourceId) {
        let ids: Vec<_> = self
            .panels
            .iter()
            .filter_map(|(id, panel)| {
                panel
                    .view
                    .as_ref()
                    .filter(|view| view.resource == resource)
                    .map(|_| id)
            })
            .collect();
        for id in ids {
            let mut fallback = None;
            let mut closed = None;
            for (&session, groups) in &mut self.windows.groups {
                groups.retain(|key, group| {
                    if matches!(group.tree, Tree::Leaf(leaf) if leaf == id) {
                        closed = Some((session, key.clone()));
                        return false;
                    }
                    if let Some(other) = group.tree.remove(id) {
                        if group.selected == id {
                            group.selected = other;
                            group.zoom = false;
                        }
                        if matches!(group.tree, Tree::Leaf(_)) {
                            group.zoom = false;
                        }
                        group.repair_root(&self.panels);
                        fallback = Some(other);
                    }
                    true
                });
            }
            if let Some((session, key)) = closed {
                self.lifecycle(crate::Event::WindowClosed(session, key));
            }
            self.windows.visible.retain(|&visible| visible != id);
            self.windows.focused.retain(|_, focused| *focused != id);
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

    pub fn mount_conversation(
        &mut self,
        session: SessionId,
        key: String,
        title: String,
        follow: Option<bool>,
        area: Bounds,
    ) -> Vec<(WindowId, Bounds)> {
        let groups = self
            .windows
            .groups
            .entry(self.window_host().or(Some(session)))
            .or_default();
        let saved = groups
            .values()
            .all(|g| g.independent)
            .then(|| self.anchors.get(&session).copied())
            .flatten();
        if groups
            .get(&key)
            .is_some_and(|g| g.root != ResourceId::Conversation(session))
        {
            groups.remove(&key).unwrap().retire(&mut self.panels);
        }
        let group = groups.entry(key).or_insert_with(|| {
            let anchor = match follow {
                Some(true) => None,
                Some(false) => Some(Anchor {
                    turn: 0,
                    item: 0,
                    offset: 0,
                }),
                None => saved,
            };
            let id = self.panels.add_window(
                title.clone(),
                ViewState::new(ResourceId::Conversation(session), anchor),
            );
            Group {
                independent: false,
                root: ResourceId::Conversation(session),
                capture: false,
                tree: Tree::Leaf(id),
                area,
                selected: id,
                zoom: false,
            }
        });
        group.mount(area, &mut self.panels, &title)
    }

    pub fn view_anchor(&self, window: WindowId, session: SessionId) -> Option<Anchor> {
        match self.panels.window(window) {
            Some(view) => view.anchor,
            None => self.anchors.get(&session).copied(),
        }
    }

    pub(crate) fn remember_window(&mut self, id: WindowId) {
        let Some(group) = self.windows.group_mut(self.window_host(), id) else {
            return;
        };
        group.selected = id;
        if !group.independent
            && let Some(host) = self.window_host()
            && !matches!(self.panels.window(id).unwrap().resource, ResourceId::Conversation(s) if s != host)
        {
            self.windows.focused.insert(host, id);
        }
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
            view.anchor = anchor;
            view.block = None;
            view.cursor = None;
            view.selection = None;
        }
    }

    pub fn window_action(&mut self, action: WindowAction) -> Result<(), &'static str> {
        use WindowAction::*;
        let id = self.panels.owner(self.panel());
        let group = self
            .windows
            .group_mut(self.window_host(), id)
            .ok_or("Focus a window first")?;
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
                        if matches!(resource, ResourceId::Plugin(_)) {
                            resource
                        } else {
                            ResourceId::Conversation(session)
                        },
                        action == SplitRight,
                    )?
                    .0;
                if matches!(resource, ResourceId::Plugin(_)) {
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
                match group.tree.resize_cells(id, horizontal, length, delta) {
                    Some(true) => {}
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
