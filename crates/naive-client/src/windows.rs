//! A Lua window key names a split tree within a session. Each leaf has its own
//! reading state. Hiding a leaf preserves its identity, closing retires it.
use std::collections::HashMap;

use crate::{Anchor, App, Mode, Panels, ResourceId, SessionId, TerminalSplit, WindowId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    Zoom,
    PreviousTurn,
    NextTurn,
    SelectTurn,
}

pub struct ViewState {
    pub resource: ResourceId,
    pub zoomed: bool,
    pub anchor: Option<Anchor>,
    pub cursor: Option<usize>,
    pub selection: Option<usize>,
}

impl ViewState {
    fn new(resource: ResourceId, anchor: Option<Anchor>) -> Self {
        Self {
            resource,
            zoomed: false,
            anchor,
            cursor: None,
            selection: None,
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
            .or(self.anchor.map(|a| a.turn))
            .unwrap_or(last)
            .min(last);
        let turn = match action {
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
    groups: HashMap<SessionId, HashMap<String, Group>>,
    terminal_views: HashMap<(ResourceId, String), WindowId>,
    pub focused: HashMap<SessionId, WindowId>,
    pub last: HashMap<SessionId, WindowId>,
    pub visible: Vec<WindowId>,
}

struct Group {
    tree: Tree,
    area: Bounds,
    selected: WindowId,
    zoom: bool,
}

impl Group {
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
            percent: 50,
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

enum Tree {
    Leaf(WindowId),
    Split {
        side_by_side: bool,
        percent: u16,
        children: Box<[Tree; 2]>,
    },
}

impl Tree {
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

    fn layout(&self, area: Bounds, out: &mut Vec<(WindowId, Bounds)>) {
        match self {
            Self::Leaf(id) => out.push((*id, area)),
            Self::Split {
                side_by_side,
                percent,
                children,
            } => {
                let axis = |(w, h)| if *side_by_side { w } else { h };
                let length = axis((area.width, area.height));
                let cut = (u32::from(length) * u32::from(*percent) / 100) as u16;
                let cut = cut.clamp(
                    axis(children[0].minimum()),
                    length - axis(children[1].minimum()),
                );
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
    pub fn mount_terminal(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
    ) -> Result<WindowId, &'static str> {
        if !self.terminals.iter().any(|t| t.resource == resource) {
            return Err("Terminal has exited");
        }
        let id = *self
            .windows
            .terminal_views
            .entry((resource, key))
            .or_insert_with(|| {
                self.panels
                    .add_window(title.clone(), ViewState::new(resource, None))
            });
        self.panels.show_window(id, &title, false);
        Ok(id)
    }

    pub(crate) fn attach_terminal(
        &mut self,
        split: TerminalSplit,
        resource: ResourceId,
    ) -> Result<Option<Bounds>, &'static str> {
        let existing = self.windows.visible.iter().copied().find(|&id| {
            self.panels
                .window(id)
                .is_some_and(|view| view.resource == resource)
        });
        if let Some(id) = existing {
            self.focus_panel(id);
            return Ok(None);
        }
        let group = self
            .active
            .and_then(|session| self.windows.groups.get_mut(&session))
            .and_then(|groups| groups.values_mut().find(|g| g.tree.contains(split.target)))
            .ok_or("Focus a conversation group first")?;
        // Zoom and narrow layouts can hide an existing leaf.
        let hidden = self.panels.iter().find_map(|(id, panel)| {
            (panel.view.as_ref().is_some_and(|v| v.resource == resource) && group.tree.contains(id))
                .then_some(id)
        });
        if let Some(id) = hidden {
            group.zoom = false;
            self.focus_panel(id);
            return Ok(None);
        }
        let (id, bounds) =
            group.split(&mut self.panels, split.target, resource, split.side_by_side)?;
        self.focus_panel(id);
        Ok(Some(bounds))
    }

    pub(crate) fn detach_terminal(&mut self, resource: ResourceId) {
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
        self.windows
            .terminal_views
            .retain(|(r, _), _| *r != resource);
        for id in ids {
            let mut fallback = None;
            for groups in self.windows.groups.values_mut() {
                groups.retain(|_, group| {
                    if matches!(group.tree, Tree::Leaf(leaf) if leaf == id) {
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
                        fallback = Some(other);
                    }
                    true
                });
            }
            self.windows.visible.retain(|&visible| visible != id);
            self.windows.focused.retain(|_, focused| *focused != id);
            let focused = self.panel() == id;
            self.panels.retire(id);
            if focused {
                self.mode = Mode::Normal;
                if let Some(other) = fallback {
                    self.focus_panel(other);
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
        let groups = self.windows.groups.entry(session).or_default();
        let saved = groups
            .is_empty()
            .then(|| self.anchors.get(&session).copied())
            .flatten();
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
                tree: Tree::Leaf(id),
                area,
                selected: id,
                zoom: false,
            }
        });
        group.area = area;
        let (width, height) = group.tree.minimum();
        let mut out = Vec::new();
        if group.zoom || area.width < width || area.height < height {
            out.push((group.selected, area));
        } else {
            group.tree.layout(area, &mut out);
        }
        for (id, _) in &out {
            let label = if matches!(
                self.panels.window(*id).unwrap().resource,
                ResourceId::Terminal(_)
            ) {
                "Terminal"
            } else {
                &title
            };
            self.panels.show_window(*id, label, group.zoom);
        }
        out
    }

    pub fn view_anchor(&self, window: WindowId, session: SessionId) -> Option<Anchor> {
        match self.panels.window(window) {
            Some(view) => view.anchor,
            None => self.anchors.get(&session).copied(),
        }
    }

    pub(crate) fn remember_window(&mut self, id: WindowId) {
        if let Some(session) = self.active
            && let Some(group) = self
                .windows
                .groups
                .get_mut(&session)
                .and_then(|groups| groups.values_mut().find(|g| g.tree.contains(id)))
        {
            group.selected = id;
            self.windows.focused.insert(session, id);
            if self.panels.window(id).unwrap().resource == ResourceId::Conversation(session) {
                self.windows.last.insert(session, id);
                self.panels.set_transcript(Some(id));
            }
        }
    }

    pub(crate) fn read_window(
        &mut self,
        window: WindowId,
        session: SessionId,
        anchor: Option<Anchor>,
    ) {
        if self.active != Some(session) {
            return;
        }
        if window == self.panels.native_transcript() {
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
            view.cursor = None;
            view.selection = None;
        }
    }

    pub(crate) fn window_action(&mut self, action: WindowAction) -> Result<(), &'static str> {
        use WindowAction::*;
        let id = self.panel();
        let session = self.active.ok_or("Open a session first")?;
        let group = self
            .windows
            .groups
            .get_mut(&session)
            .and_then(|groups| groups.values_mut().find(|g| g.tree.contains(id)))
            .ok_or("Focus a conversation window first")?;
        let mut target = id;
        match action {
            PreviousTurn | NextTurn | SelectTurn => {
                if self.panels.window(id).unwrap().resource != ResourceId::Conversation(session) {
                    return Err("Focus a conversation window first");
                }
                let last = self
                    .workspace
                    .get(session)
                    .and_then(|s| s.latest())
                    .ok_or("No turns yet")?
                    .id
                    .index;
                self.panels.window_mut(id).unwrap().navigate(action, last);
            }
            SplitRight | SplitDown => {
                target = group
                    .split(
                        &mut self.panels,
                        id,
                        ResourceId::Conversation(session),
                        action == SplitRight,
                    )?
                    .0;
            }
            Close => {
                target = group.tree.remove(id).ok_or("Only one window")?;
                group.zoom = false;
                self.windows.visible.retain(|&visible| visible != id);
                if self.windows.last.get(&session) == Some(&id) {
                    self.windows.last.remove(&session);
                }
                self.panels.retire(id);
            }
            Zoom => {
                if matches!(group.tree, Tree::Leaf(_)) {
                    return Err("Only one window");
                }
                group.zoom = !group.zoom;
            }
            Swap | Resize(_) => {
                let (parent, side) = group.tree.parent(id).ok_or("Only one window")?;
                let Tree::Split {
                    children, percent, ..
                } = parent
                else {
                    unreachable!()
                };
                match action {
                    Swap => {
                        children.swap(0, 1);
                        *percent = 100 - *percent;
                    }
                    Resize(amount) => {
                        let change = i16::from(amount) * if side == 0 { 1 } else { -1 };
                        *percent = percent.saturating_add_signed(change).clamp(10, 90);
                    }
                    _ => unreachable!(),
                }
                group.zoom = false;
            }
        }
        self.mode = Mode::Normal;
        self.focus_panel(target);
        Ok(())
    }
}
