//! A Lua window key names a split tree within a session. Each leaf has its own
//! reading state. Hiding a leaf preserves its identity, closing retires it.
use std::collections::HashMap;

use crate::{Anchor, App, Mode, ResourceId, SessionId, WindowId};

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
    pub last: HashMap<SessionId, WindowId>,
    pub visible: Vec<WindowId>,
}

struct Group {
    tree: Tree,
    area: Bounds,
    selected: WindowId,
    zoom: bool,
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
            self.panels.show_window(*id, &title, group.zoom);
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
                let panel = self.panels.get(id).unwrap();
                let next = self.panels.add_window(
                    panel.title.clone(),
                    ViewState::new(ResourceId::Conversation(session), None),
                );
                *group.tree.leaf(id).unwrap() = Tree::Split {
                    side_by_side: action == SplitRight,
                    percent: 50,
                    children: Box::new([Tree::Leaf(id), Tree::Leaf(next)]),
                };
                let (width, height) = group.tree.minimum();
                if group.area.width < width || group.area.height < height {
                    let (parent, _) = group.tree.parent(next).unwrap();
                    *parent = Tree::Leaf(id);
                    self.panels.retire(next);
                    return Err("Not enough space to split this window");
                }
                group.zoom = false;
                target = next;
            }
            Zoom => {
                if matches!(group.tree, Tree::Leaf(_)) {
                    return Err("Only one window");
                }
                group.zoom = !group.zoom;
            }
            Close | Swap | Resize(_) => {
                let (parent, side) = group.tree.parent(id).ok_or("Only one window")?;
                let Tree::Split {
                    children, percent, ..
                } = parent
                else {
                    unreachable!()
                };
                match action {
                    Close => {
                        let other = std::mem::replace(&mut children[1 - side], Tree::Leaf(id));
                        target = other.first();
                        *parent = other;
                        self.panels.retire(id);
                    }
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
