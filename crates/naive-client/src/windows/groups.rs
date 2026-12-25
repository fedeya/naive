//! Each session keeps its split trees by Lua key.
//! The layout determines visibility. Hiding a tree never retires its leaves.
use super::*;
use crate::Event;

impl Windows {
    pub(crate) fn clear_return_focus(&mut self, session: Option<SessionId>) {
        self.return_focus.remove(&session);
    }
    pub(super) fn group_mut(
        &mut self,
        session: Option<SessionId>,
        id: WindowId,
    ) -> Option<&mut Group> {
        self.groups
            .get_mut(&session)?
            .values_mut()
            .find(|g| g.tree.contains(id))
    }
}

impl App {
    /// Session containing the current tab and split trees.
    pub fn window_host(&self) -> Option<SessionId> {
        self.windows.host.or(self.active)
    }

    pub fn last_conversation_window(&self) -> Option<WindowId> {
        self.windows.last.get(&self.active?).copied()
    }

    /// Groups whose tree no longer consists of the original resource alone.
    /// Report the zoomed resource before the layout mounts the group.
    pub fn split_groups(&self) -> impl Iterator<Item = (&str, Option<ResourceId>)> + '_ {
        self.windows
            .groups
            .get(&self.window_host())
            .into_iter()
            .flatten()
            .filter(|(_, group)| match group.tree {
                Tree::Split { .. } => true,
                Tree::Leaf(id) => self
                    .panels
                    .window(id)
                    .is_some_and(|v| v.resource != group.root),
            })
            .map(|(key, group)| {
                let zoomed = self.panels.window(group.selected).filter(|_| group.zoom);
                (key.as_str(), zoomed.map(|view| view.resource))
            })
    }

    /// The identity of a group is available even when Lua is borrowing
    /// the widget registry to handle input.
    pub fn window_root(&self, key: &str) -> Option<ResourceId> {
        Some(self.windows.groups.get(&self.window_host())?.get(key)?.root)
    }

    pub fn collapse_below(&self, key: &str) -> u16 {
        let Some(group) = self
            .windows
            .groups
            .get(&self.window_host())
            .and_then(|groups| groups.get(key))
        else {
            return 0;
        };
        group.collapse_below(&self.panels)
    }

    pub fn terminal_windows(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows
            .groups
            .get(&self.window_host())
            .into_iter()
            .flatten()
            .filter_map(|(key, group)| {
                if !matches!(group.root, ResourceId::Terminal(_)) {
                    return None;
                }
                let selected = self.panels.window(group.selected)?.resource;
                let active = if matches!(selected, ResourceId::Terminal(_)) {
                    selected
                } else {
                    group.root
                };
                Some((key.as_str(), active))
            })
    }

    pub fn resource_tabs(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows
            .groups
            .get(&self.window_host())
            .into_iter()
            .flatten()
            .filter(|(_, g)| g.independent && !matches!(g.root, ResourceId::Terminal(_)))
            .map(|(k, g)| (k.as_str(), g.root))
    }

    pub fn release_window(&mut self, key: &str) -> Result<(), &'static str> {
        let group = self
            .windows
            .groups
            .get_mut(&self.window_host())
            .and_then(|groups| groups.remove(key))
            .ok_or("Unknown window key")?;
        self.windows.visible.retain(|id| !group.tree.contains(*id));
        self.windows
            .focused
            .retain(|_, id| !group.tree.contains(*id));
        self.windows.last.retain(|_, id| !group.tree.contains(*id));
        group.retire(&mut self.panels);
        self.lifecycle(Event::WindowClosed(self.window_host(), key.into()));
        Ok(())
    }

    fn insert_group(&mut self, key: String, resource: ResourceId, title: String) -> WindowId {
        let id = self
            .panels
            .add_window(title, ViewState::new(resource, None));
        let groups = self.windows.groups.entry(self.window_host()).or_default();
        if let Some(old) = groups.insert(
            key,
            Group {
                independent: true,
                root: resource,
                capture: matches!(resource, ResourceId::Terminal(_)),
                tree: Tree::Leaf(id),
                area: Bounds::default(),
                selected: id,
                zoom: false,
            },
        ) {
            old.retire(&mut self.panels);
        }
        id
    }

    pub fn mount_group(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
        area: Bounds,
    ) -> Result<Vec<(WindowId, Bounds)>, &'static str> {
        self.validate_resource(resource)?;
        let existing = self
            .windows
            .groups
            .get(&self.window_host())
            .and_then(|groups| groups.get(&key));
        if !existing.is_some_and(|group| {
            group.root == resource
                || (matches!(
                    (group.root, resource),
                    (ResourceId::Terminal(_), ResourceId::Terminal(_))
                ) && self.panels.iter().any(|(id, panel)| {
                    panel.view.as_ref().is_some_and(|v| v.resource == resource)
                        && group.tree.contains(id)
                }))
        }) {
            self.insert_group(key.clone(), resource, title.clone());
        }
        let group = self
            .windows
            .groups
            .get_mut(&self.window_host())
            .unwrap()
            .get_mut(&key)
            .unwrap();
        Ok(group.mount(area, &mut self.panels, &title))
    }

    pub(crate) fn open_terminal_window(&mut self, resource: ResourceId, startup: bool) -> String {
        self.open_group(resource, startup).0
    }

    fn open_group(&mut self, resource: ResourceId, startup: bool) -> (String, WindowId) {
        let mut key = match resource {
            ResourceId::Conversation(session) => format!("conversation:{}", session.index()),
            ResourceId::Terminal(id) => format!("terminal:{id}"),
            ResourceId::Plugin(id) => format!("plugin:{id}"),
            ResourceId::Draft(_) => unreachable!(),
        };
        while self
            .windows
            .groups
            .get(&self.window_host())
            .is_some_and(|groups| groups.contains_key(&key))
        {
            key.push('_');
        }
        let title = if matches!(resource, ResourceId::Terminal(_)) {
            "Terminal"
        } else {
            ""
        };
        let id = self.insert_group(key.clone(), resource, title.into());
        self.lifecycle(Event::WindowOpened {
            session: self.window_host(),
            key: key.clone(),
            startup,
        });
        (key, id)
    }

    pub(crate) fn resume_window(&mut self, resource: ResourceId) -> Option<String> {
        let groups = self.windows.groups.get_mut(&self.window_host())?;
        for (key, group) in groups {
            if !matches!(group.root, ResourceId::Terminal(_)) {
                continue;
            }
            let target = self.panels.iter().find_map(|(id, panel)| {
                (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                    && group.tree.contains(id))
                .then_some(id)
            });
            if let Some(id) = target {
                group.selected = id;
                group.capture = true;
                let key = key.clone();
                if group.tree.contains(self.panels.focused()) {
                    self.focus_panel(id);
                    self.mode = Mode::Terminal;
                }
                self.lifecycle(Event::WindowOpened {
                    session: self.window_host(),
                    key: key.clone(),
                    startup: false,
                });
                return Some(key);
            }
        }
        None
    }

    pub fn terminal_layout(&self) -> bool {
        !self.windows.visible.is_empty()
            && self.windows.visible.iter().all(|&id| {
                self.windows
                    .groups
                    .get(&self.window_host())
                    .is_some_and(|groups| {
                        groups.values().any(|g| {
                            matches!(g.root, ResourceId::Terminal(_)) && g.tree.contains(id)
                        })
                    })
            })
    }

    pub(crate) fn remember_capture(&mut self) {
        if let Some(group) = self
            .windows
            .group_mut(self.window_host(), self.panels.owner(self.panel()))
        {
            group.capture = self.mode == Mode::Terminal;
        }
    }

    // Restore the selected leaf when a keyed tree becomes visible again.
    pub(crate) fn restore_focus(&mut self, visible: &[WindowId]) {
        let separate_tab = !self.windows.visible.is_empty()
            && self.windows.visible.iter().all(|&id| {
                self.windows
                    .groups
                    .get(&self.window_host())
                    .is_some_and(|groups| {
                        groups
                            .values()
                            .any(|g| g.independent && g.tree.contains(id))
                    })
            });
        if separate_tab {
            if visible.contains(&self.panel())
                || self
                    .windows
                    .visible
                    .contains(&self.panels.owner(self.panel()))
            {
                return;
            }
            let groups = &self.windows.groups[&self.window_host()];
            let Some((id, capture)) = self.windows.visible.iter().find_map(|&id| {
                groups
                    .values()
                    .find(|g| g.selected == id)
                    .map(|g| (id, g.capture))
            }) else {
                return;
            };
            let panel = if self.panel() == self.panels.prompt() {
                self.panels.native_prompt()
            } else {
                self.panel()
            };
            self.windows
                .return_focus
                .entry(self.window_host())
                .or_insert((panel, self.mode));
            self.remember_terminal(id);
            self.focus_panel(id);
            if capture && self.window_terminal(id).is_some() {
                self.mode = Mode::Terminal;
            }
        } else if let Some((id, mode)) = self.windows.return_focus.remove(&self.window_host()) {
            let id = if id == self.panels.native_prompt() {
                self.panels.prompt()
            } else {
                id
            };
            if visible.contains(&id) && self.panels.focusable(id) {
                self.remember_terminal(id);
                self.focus_panel(id);
                self.mode = mode;
            }
        }
    }
}

impl App {
    fn validate_resource(&self, resource: ResourceId) -> Result<(), &'static str> {
        match resource {
            ResourceId::Conversation(session)
                if self.window_host().is_none() || self.workspace.get(session).is_none() =>
            {
                Err("Conversation is unavailable")
            }
            ResourceId::Terminal(_) if !self.terminals.iter().any(|t| t.resource == resource) => {
                Err("Terminal has exited")
            }
            ResourceId::Plugin(_) if self.window_host().is_none() => Err("Open a session first"),
            ResourceId::Draft(_) => Err("Use ui.input for a draft"),
            _ => Ok(()),
        }
    }

    pub fn open_window(
        &mut self,
        resource: ResourceId,
        tab: bool,
        right: bool,
        collapse_below: u16,
        replace: Option<u64>,
    ) -> Result<WindowId, &'static str> {
        self.validate_resource(resource)?;
        let focused = self.panels.owner(self.panel());
        let target = self
            .windows
            .visible
            .iter()
            .copied()
            .find(|id| *id == focused)
            .or_else(|| {
                self.last_conversation_window()
                    .filter(|id| self.windows.visible.contains(id))
            })
            .or_else(|| self.windows.visible.first().copied());
        let previous = replace
            .map(|old| {
                self.windows
                    .visible
                    .iter()
                    .copied()
                    .find(|id| id.get() == old)
                    .ok_or("Window closed")
            })
            .transpose()?;
        if matches!(resource, ResourceId::Terminal(_))
            && !tab
            && let Some(target) = previous.or(target)
            && let Some(id) = self.terminal_leaf(target, resource)
        {
            self.focus_window(id.get())?;
            return Ok(id);
        }
        let id = if let Some(old) = previous {
            let group = self
                .windows
                .group_mut(self.window_host(), old)
                .ok_or("Window closed")?;
            let next = self
                .panels
                .add_window(String::new(), ViewState::new(resource, None));
            *group.tree.leaf(old).unwrap() = Tree::Leaf(next);
            group.selected = next;
            group.repair_root(&self.panels);
            self.windows.visible.retain(|id| *id != old);
            self.windows.last.retain(|_, id| *id != old);
            self.windows.focused.retain(|_, id| *id != old);
            self.panels.retire(old);
            next
        } else if let Some(target) = target.filter(|_| !tab) {
            let group = self
                .windows
                .group_mut(self.window_host(), target)
                .ok_or("Focus a window first")?;
            let (next, _) = group.split(&mut self.panels, target, resource, right)?;
            group.selected = next;
            next
        } else {
            let panel = if self.panel() == self.panels.prompt() {
                self.panels.native_prompt()
            } else {
                self.panel()
            };
            self.windows
                .return_focus
                .entry(self.window_host())
                .or_insert((panel, self.mode));
            self.open_group(resource, false).1
        };
        self.panels.window_mut(id).unwrap().collapse_below = collapse_below;
        self.select_window(id);
        Ok(id)
    }

    /// Stable tree order within each group. Other sessions are private.
    pub fn window_leaves(&self) -> Vec<WindowLeaf<'_>> {
        let mut leaves = Vec::new();
        let Some(groups) = self.windows.groups.get(&self.window_host()) else {
            return leaves;
        };
        let mut groups: Vec<_> = groups.iter().collect();
        groups.sort_by_key(|(key, _)| *key);
        for (key, group) in groups {
            group.tree.visit(&mut |id| {
                leaves.push(WindowLeaf {
                    group: key,
                    independent: group.independent,
                    id,
                    visible: self.windows.visible.contains(&id),
                })
            });
        }
        leaves
    }

    fn resolve_window(&self, window: u64) -> Result<WindowId, &'static str> {
        self.window_leaves()
            .into_iter()
            .find(|leaf| leaf.id.get() == window)
            .map(|leaf| leaf.id)
            .ok_or("Window closed")
    }

    fn select_window(&mut self, id: WindowId) {
        self.terminal_fullscreen = false;
        self.focus_panel(id);
        if self.window_terminal(id).is_some() {
            self.remember_terminal(id);
            self.mode = Mode::Terminal;
        }
    }

    pub fn focus_window(&mut self, window: u64) -> Result<(), &'static str> {
        let id = self.resolve_window(window)?;
        if !self
            .windows
            .group_mut(self.window_host(), id)
            .unwrap()
            .independent
        {
            self.windows.clear_return_focus(self.window_host());
        }
        self.select_window(id);
        Ok(())
    }

    pub fn close_window(&mut self, window: u64) -> Result<(), &'static str> {
        let id = self.resolve_window(window)?;
        let focused = self.panels.owner(self.panel()) == id;
        let group = self.windows.group_mut(self.window_host(), id).unwrap();
        if group.independent && matches!(group.tree, Tree::Leaf(_)) {
            let key = self.windows.groups[&self.window_host()]
                .iter()
                .find(|(_, g)| g.tree.contains(id))
                .unwrap()
                .0
                .clone();
            return self.release_window(&key);
        }
        // The workspace owns its last slot. A replacement can release
        // that slot back to the conversation without closing the session.
        let target = if let Some(other) = group.tree.remove(id) {
            other
        } else if self.panels.window(id).unwrap().resource != group.root {
            let next = self
                .panels
                .add_window(String::new(), ViewState::new(group.root, None));
            group.tree = Tree::Leaf(next);
            next
        } else {
            return Err("Only one window");
        };
        if group.selected == id {
            group.selected = target;
            group.zoom = false;
        }
        if matches!(group.tree, Tree::Leaf(_)) {
            group.zoom = false;
        }
        group.repair_root(&self.panels);
        self.windows.visible.retain(|&visible| visible != id);
        self.windows.last.retain(|_, last| *last != id);
        self.windows.focused.retain(|_, last| *last != id);
        self.panels.retire(id);
        if focused {
            self.select_window(target);
        }
        Ok(())
    }
}
