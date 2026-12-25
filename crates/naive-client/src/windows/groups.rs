//! Both terminal and conversation windows keep their split tree by Lua key.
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
    pub fn last_conversation_window(&self) -> Option<WindowId> {
        self.windows.last.get(&self.active?).copied()
    }

    /// Groups whose tree no longer consists of the original resource alone.
    /// Report the zoomed resource before the layout mounts the group.
    pub fn split_groups(&self) -> impl Iterator<Item = (&str, Option<ResourceId>)> + '_ {
        self.windows
            .groups
            .get(&self.active)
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

    pub fn terminal_windows(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows
            .groups
            .get(&self.active)
            .into_iter()
            .flatten()
            .filter_map(|(key, group)| {
                if !matches!(group.root, ResourceId::Terminal(_)) {
                    return None;
                }
                Some((key.as_str(), self.panels.window(group.selected)?.resource))
            })
    }

    pub fn release_window(&mut self, key: &str) -> Result<(), &'static str> {
        let group = self
            .windows
            .groups
            .get_mut(&self.active)
            .and_then(|groups| groups.remove(key))
            .ok_or("Unknown window key")?;
        self.windows.visible.retain(|id| !group.tree.contains(*id));
        self.windows
            .focused
            .retain(|_, id| !group.tree.contains(*id));
        self.windows.last.retain(|_, id| !group.tree.contains(*id));
        group.retire(&mut self.panels);
        self.lifecycle(Event::WindowClosed(self.active, key.into()));
        Ok(())
    }

    fn insert_terminal(&mut self, key: String, resource: ResourceId, title: String) -> WindowId {
        let id = self
            .panels
            .add_window(title, ViewState::new(resource, None));
        let groups = self.windows.groups.entry(self.active).or_default();
        if let Some(old) = groups.insert(
            key,
            Group {
                root: resource,
                capture: true,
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

    pub fn mount_terminal(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
        area: Bounds,
    ) -> Result<Vec<(WindowId, Bounds)>, &'static str> {
        if !self.terminals.iter().any(|t| t.resource == resource) {
            return Err("Terminal has exited");
        }
        let existing = self
            .windows
            .groups
            .get(&self.active)
            .and_then(|groups| groups.get(&key));
        if !existing.is_some_and(|group| {
            group.root == resource
                || (matches!(group.root, ResourceId::Terminal(_))
                    && self.panels.iter().any(|(id, panel)| {
                        panel.view.as_ref().is_some_and(|v| v.resource == resource)
                            && group.tree.contains(id)
                    }))
        }) {
            self.insert_terminal(key.clone(), resource, title.clone());
        }
        let group = self
            .windows
            .groups
            .get_mut(&self.active)
            .unwrap()
            .get_mut(&key)
            .unwrap();
        Ok(group.mount(area, &mut self.panels, &title))
    }

    pub(crate) fn open_terminal_window(&mut self, resource: ResourceId, startup: bool) -> String {
        let ResourceId::Terminal(id) = resource else {
            unreachable!()
        };
        let mut key = format!("terminal:{id}");
        while self
            .windows
            .groups
            .get(&self.active)
            .is_some_and(|groups| groups.contains_key(&key))
        {
            key.push('_');
        }
        self.insert_terminal(key.clone(), resource, "Terminal".into());
        self.lifecycle(Event::WindowOpened {
            session: self.active,
            key: key.clone(),
            startup,
        });
        key
    }

    pub(crate) fn resume_window(&mut self, resource: ResourceId) -> Option<String> {
        let groups = self.windows.groups.get_mut(&self.active)?;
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
                    session: self.active,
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
                self.windows.groups.get(&self.active).is_some_and(|groups| {
                    groups
                        .values()
                        .any(|g| matches!(g.root, ResourceId::Terminal(_)) && g.tree.contains(id))
                })
            })
    }

    pub(crate) fn remember_capture(&mut self) {
        if let Some(group) = self.windows.group_mut(self.active, self.panel()) {
            group.capture = self.mode == Mode::Terminal;
        }
    }

    // Restore the selected leaf when a keyed tree becomes visible again.
    pub(crate) fn restore_focus(&mut self, visible: &[WindowId]) {
        if self.terminal_layout() {
            if visible.contains(&self.panel()) {
                return;
            }
            let groups = &self.windows.groups[&self.active];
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
                .entry(self.active)
                .or_insert((panel, self.mode));
            self.remember_terminal(id);
            self.focus_panel(id);
            if capture {
                self.mode = Mode::Terminal;
            }
        } else if let Some((id, mode)) = self.windows.return_focus.remove(&self.active) {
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
