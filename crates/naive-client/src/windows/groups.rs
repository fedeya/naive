//! Tabpage keys are client-wide. Lua chooses which trees to mount.
use super::*;
use crate::Event;

impl Windows {
    pub(super) fn tab_mut(&mut self, id: WindowId) -> Option<&mut Tabpage> {
        self.tabs.values_mut().find(|tab| tab.tree.contains(id))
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
            .tabs
            .iter()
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
        Some(self.windows.tabs.get(key)?.root)
    }

    pub fn collapse_below(&self, key: &str) -> u16 {
        let Some(group) = self.windows.tabs.get(key) else {
            return 0;
        };
        group.collapse_below(&self.panels)
    }

    pub fn terminal_windows(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows.tabs.iter().filter_map(|(key, group)| {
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

    pub fn selected_resources(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows.tabs.iter().filter_map(|(key, tab)| {
            Some((key.as_str(), self.panels.window(tab.selected)?.resource))
        })
    }

    /// Reveal the requested resource when entering a layout. Select an
    /// existing leaf first, including leaves hidden by zoom or narrow sizing.
    pub fn reveal_resource(&mut self, key: &str, resource: ResourceId) -> Result<(), &'static str> {
        let Some(tab) = self.windows.tabs.get_mut(key) else {
            return Ok(());
        };
        if self.panels.window(tab.selected).unwrap().resource == resource {
            return Ok(());
        }
        let mut found = None;
        tab.tree.visit(&mut |id| {
            if found.is_none() && self.panels.window(id).unwrap().resource == resource {
                found = Some(id);
            }
        });
        if let Some(id) = found {
            tab.select(id);
        } else {
            let id = tab.content();
            tab.select(id);
            self.set_window_resource(id.get(), resource)?;
        }
        Ok(())
    }

    pub fn resource_tabs(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.windows
            .tabs
            .iter()
            .filter(|(_, g)| g.independent && !matches!(g.root, ResourceId::Terminal(_)))
            .map(|(k, g)| (k.as_str(), g.root))
    }

    pub fn release_window(&mut self, key: &str) -> Result<(), &'static str> {
        let group = self.windows.tabs.remove(key).ok_or("Unknown window key")?;
        self.windows.visible.retain(|id| !group.tree.contains(*id));
        self.windows.last.retain(|_, id| !group.tree.contains(*id));
        group.retire(&mut self.panels);
        self.lifecycle(Event::WindowClosed(key.into()));
        Ok(())
    }

    fn insert_tab(
        &mut self,
        key: String,
        resource: ResourceId,
        independent: bool,
        follow: Option<bool>,
    ) -> WindowId {
        let anchor = match (resource, follow) {
            (ResourceId::Conversation(_), Some(false)) => Some(Anchor {
                turn: 0,
                item: 0,
                offset: 0,
            }),
            (ResourceId::Conversation(session), None) => self.anchors.get(&session).copied(),
            _ => None,
        };
        let mut view = ViewState::new(resource, anchor);
        view.pinned = follow == Some(false);
        let id = self.panels.add_window(String::new(), view);
        self.windows.tabs.insert(
            key,
            Tabpage {
                independent,
                root: resource,
                previous: None,
                resume: matches!(resource, ResourceId::Terminal(_)).then_some((id, Mode::Terminal)),
                tree: Tree::Leaf(id),
                companion: None,
                dividers: Vec::new(),
                area: Bounds::default(),
                selected: id,
                zoom: false,
            },
        );
        id
    }

    /// The resource seeds a new tree. After that the key identifies the
    /// tab, even if a plugin changes every window's resource.
    pub fn mount_group(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
        follow: Option<bool>,
        area: Bounds,
    ) -> Result<WindowLayout, &'static str> {
        self.mount_windows(
            resource,
            key,
            title,
            area,
            WindowOptions {
                follow,
                ..Default::default()
            },
        )
    }

    pub fn mount_windows(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
        area: Bounds,
        options: WindowOptions,
    ) -> Result<WindowLayout, &'static str> {
        let WindowOptions {
            follow,
            left,
            header_height,
        } = options;
        if header_height > 0 && header_height >= area.height {
            return Err("Window header leaves no room for content");
        }
        self.validate_resource(resource)?;
        if let Some((side, _)) = left {
            self.validate_resource(side)?;
            if !matches!(side, ResourceId::Plugin(..)) {
                return Err("Expected a plugin resource for the left window");
            }
        }
        if !self.windows.tabs.contains_key(&key) {
            self.insert_tab(key.clone(), resource, false, follow);
        }
        let tab = self.windows.tabs.get_mut(&key).unwrap();
        tab.sync_companion(&mut self.panels, left, area);
        Ok(tab.mount(area, &mut self.panels, &title, header_height))
    }

    pub(crate) fn open_terminal_window(&mut self, resource: ResourceId, startup: bool) -> String {
        self.open_group(resource, startup).0
    }

    fn open_group(&mut self, resource: ResourceId, startup: bool) -> (String, WindowId) {
        let key = loop {
            self.windows.next_tab += 1;
            let key = format!("tab:{}", self.windows.next_tab);
            if !self.windows.tabs.contains_key(&key) {
                break key;
            }
        };
        let id = self.insert_tab(key.clone(), resource, true, None);
        self.lifecycle(Event::WindowOpened {
            session: self.active,
            key: key.clone(),
            startup,
        });
        (key, id)
    }

    pub(crate) fn resume_window(&mut self, resource: ResourceId) -> Option<String> {
        let groups = &mut self.windows.tabs;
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
                group.select(id);
                group.resume = Some((id, Mode::Terminal));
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
                self.windows
                    .tabs
                    .values()
                    .any(|tab| matches!(tab.root, ResourceId::Terminal(_)) && tab.tree.contains(id))
            })
    }

    // Save focus before the layout retires temporary inputs. A remounted
    // draft has a fresh panel ID, so remember its window and role instead.
    pub fn remember_capture(&mut self) {
        let id = self.panel();
        let owner = self.panels.owner(id);
        // A new session can request insert mode before its first layout.
        if id == self.panels.native_prompt() && self.mode == Mode::Insert {
            self.windows.pending_prompt = true;
        }
        if let Some(tab) = self.windows.tab_mut(owner)
            && tab.selected == owner
        {
            let target = if id == self.panels.prompt() {
                self.panels.native_prompt()
            } else {
                id
            };
            tab.resume = Some((target, self.mode));
        }
    }

    pub(crate) fn restore_focus(&mut self, visible: &[WindowId]) {
        let owner = self.panels.owner(self.panel());
        if visible.contains(&self.panels.prompt())
            && std::mem::take(&mut self.windows.pending_prompt)
        {
            self.focus_panel(self.panels.prompt());
            self.mode = Mode::Insert;
            return;
        }
        if visible.contains(&self.panel()) || self.windows.visible.contains(&owner) {
            return;
        }
        let Some(tab) = self
            .windows
            .visible
            .iter()
            .find_map(|id| self.windows.tabs.values().find(|tab| tab.selected == *id))
        else {
            return;
        };
        let selected = tab.selected;
        let (mut target, mode) = tab.resume.unwrap_or((selected, Mode::Normal));
        if target == self.panels.native_prompt() {
            target = visible
                .iter()
                .copied()
                .find(|&id| {
                    self.panels.owner(id) == selected
                        && matches!(
                            self.panels.get(id).and_then(|p| p.input.as_ref()),
                            Some(crate::InputBuffer::Draft(_))
                        )
                })
                .unwrap_or(selected);
        }
        let restore = visible.contains(&target) && self.panels.focusable(target);
        let id = if restore { target } else { selected };
        self.remember_terminal(id);
        self.focus_panel(id);
        if restore {
            self.mode = mode;
        }
    }
}

impl App {
    fn validate_resource(&self, resource: ResourceId) -> Result<(), &'static str> {
        match resource {
            ResourceId::Conversation(session) | ResourceId::Plugin(_, Some(session))
                if self.workspace.get(session).is_none() =>
            {
                Err("Session is unavailable")
            }
            ResourceId::Terminal(_) if !self.terminals.iter().any(|t| t.resource == resource) => {
                Err("Terminal has exited")
            }
            ResourceId::Draft(_) => Err("Use ui.input for a draft"),
            _ => Ok(()),
        }
    }

    /// Rebind a leaf in place. Widget IDs belong to the old view, while
    /// geometry, selection of the leaf and the window ID belong to the tab.
    pub fn set_window_resource(
        &mut self,
        window: u64,
        resource: ResourceId,
    ) -> Result<WindowId, &'static str> {
        self.validate_resource(resource)?;
        let id = self.resolve_window(window)?;
        let view = self.panels.window(id).unwrap();
        if view.resource == resource {
            return Ok(id);
        }
        if matches!(resource, ResourceId::Terminal(_)) && self.terminal_leaf(id, resource).is_some()
        {
            return Err("Terminal already visible");
        }
        let focused = self.panels.owner(self.panel()) == id;
        let mut next = ViewState::new(resource, None);
        next.zoomed = view.zoomed;
        next.collapse_below = view.collapse_below;
        self.panels.retire_children(id);
        *self.panels.window_mut(id).unwrap() = next;
        let tab = self.windows.tab_mut(id).unwrap();
        if tab.companion == Some(id) {
            tab.companion = None;
        }
        if tab.selected == id {
            tab.resume = None;
        }
        tab.repair_root(&self.panels);
        self.windows.last.retain(|_, last| *last != id);
        if focused {
            self.panels.focus(id);
            self.sync_focus(id);
            if self.window_terminal(id).is_some() {
                self.remember_terminal(id);
                self.mode = Mode::Terminal;
            }
        }
        Ok(id)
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
            let group = self.windows.tab_mut(old).ok_or("Window closed")?;
            let next = self
                .panels
                .add_window(String::new(), ViewState::new(resource, None));
            *group.tree.leaf(old).unwrap() = Tree::Leaf(next);
            if group.companion == Some(old) {
                group.companion = None;
            }
            group.selected = next;
            group.resume = None;
            group.repair_root(&self.panels);
            self.windows.visible.retain(|id| *id != old);
            self.windows.last.retain(|_, id| *id != old);

            self.panels.retire(old);
            next
        } else if let Some(target) = target.filter(|_| !tab) {
            let group = self.windows.tab_mut(target).ok_or("Focus a window first")?;
            let (next, _) = group.split(&mut self.panels, target, resource, right)?;
            group.select(next);
            next
        } else {
            self.remember_capture();
            self.open_group(resource, false).1
        };
        self.panels.window_mut(id).unwrap().collapse_below = collapse_below;
        self.select_window(id);
        Ok(id)
    }

    /// Stable tree order within each tab, including hidden windows.
    pub fn window_leaves(&self) -> Vec<WindowLeaf<'_>> {
        let mut leaves = Vec::new();
        let mut groups: Vec<_> = self.windows.tabs.iter().collect();
        groups.sort_by_key(|(key, _)| *key);
        for (key, group) in groups {
            group.tree.visit(&mut |id| {
                leaves.push(WindowLeaf {
                    group: key,
                    independent: group.independent,
                    companion: group.companion == Some(id),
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
        self.remember_capture();
        self.select_window(id);
        Ok(())
    }

    pub fn close_window(&mut self, window: u64) -> Result<(), &'static str> {
        let id = self.resolve_window(window)?;
        let focused = self.panels.owner(self.panel()) == id;
        let group = self.windows.tab_mut(id).unwrap();
        if group.independent && group.only_content(id) {
            let key = self
                .windows
                .tabs
                .iter()
                .find(|(_, g)| g.tree.contains(id))
                .unwrap()
                .0
                .clone();
            return self.release_window(&key);
        }
        // The workspace owns its last slot. A replacement can release
        // that slot back to the conversation without closing the session.
        let target = if !group.only_content(id) {
            group.tree.remove(id).ok_or("Only one window")?
        } else if self.panels.window(id).unwrap().resource != group.root {
            let next = self
                .panels
                .add_window(String::new(), ViewState::new(group.root, None));
            *group.tree.leaf(id).unwrap() = Tree::Leaf(next);
            next
        } else {
            return Err("Only one window");
        };
        group.removed(id, target, &self.panels);
        let target = group.selected;
        self.windows.visible.retain(|&visible| visible != id);
        self.windows.last.retain(|_, last| *last != id);
        self.panels.retire(id);
        if focused {
            self.select_window(target);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_tracks_the_main_subtree_and_leaves_the_whole_divider_draggable() {
        let mut app = App::default();
        app.open("/work".into());
        let root = ResourceId::Conversation(app.current().unwrap().id);
        let area = Bounds {
            x: 3,
            y: 2,
            width: 101,
            height: 20,
        };
        let mount = |app: &mut App| {
            let layout = app
                .mount_windows(
                    root,
                    "work".into(),
                    "Work".into(),
                    area,
                    WindowOptions {
                        left: Some((ResourceId::Plugin(42, None), 30)),
                        header_height: 2,
                        ..Default::default()
                    },
                )
                .unwrap();
            app.reconcile_focus(layout.windows.iter().map(|&(id, _)| id));
            layout
        };
        let layout = mount(&mut app);
        let (side, bounds) = layout.windows[0];
        assert_eq!(bounds, Bounds { width: 30, ..area });
        assert_eq!(
            layout.header,
            Some(Bounds {
                x: 34,
                y: 2,
                width: 70,
                height: 2
            })
        );
        assert_eq!(
            layout.separators[0],
            Bounds {
                x: 33,
                width: 1,
                ..area
            }
        );
        assert!(app.divider_at(33, 2).is_some());
        app.window_action(WindowAction::SplitRight).unwrap();
        assert_eq!(mount(&mut app).header, layout.header);
        app.focus_window(side.get()).unwrap();
        app.window_action(WindowAction::Swap).unwrap();
        let swapped = mount(&mut app);
        assert_eq!(swapped.header.unwrap().x, area.x);
        assert_eq!(
            swapped.header.unwrap().width,
            swapped.separators[0].x - area.x
        );
        assert_eq!(swapped.windows.last().unwrap().1.height, area.height);
        app.window_action(WindowAction::Zoom).unwrap();
        assert_eq!(mount(&mut app).header, Some(Bounds { height: 2, ..area }));
    }

    #[test]
    fn layout_window_shares_the_tree_and_can_be_replaced() {
        let mut app = App::default();
        app.open("/work".into());
        let root = ResourceId::Conversation(app.current().unwrap().id);
        let side = ResourceId::Plugin(42, None);
        let area = Bounds {
            width: 111,
            height: 24,
            ..Bounds::default()
        };
        let mount = |app: &mut App, left| {
            let layout = app
                .mount_windows(
                    root,
                    "work".into(),
                    "Work".into(),
                    area,
                    WindowOptions {
                        left,
                        ..Default::default()
                    },
                )
                .unwrap();
            app.reconcile_focus(layout.windows.iter().map(|&(id, _)| id));
            layout
        };
        let left = Some((side, 30));
        let layout = mount(&mut app, left);
        let nav = layout.windows[0].0;
        let main = layout.windows[1].0;
        assert_eq!(layout.separators[0].x, 30);
        assert_eq!(app.close_window(main.get()), Err("Only one window"));
        app.focus_window(nav.get()).unwrap();
        app.window_action(WindowAction::Swap).unwrap();
        assert_eq!(mount(&mut app, left).windows[1].0, nav);
        app.window_action(WindowAction::Zoom).unwrap();
        assert_eq!(mount(&mut app, left).windows, [(nav, area)]);
        app.window_action(WindowAction::Zoom).unwrap();
        app.set_window_resource(nav.get(), root).unwrap();
        assert_eq!(mount(&mut app, None).windows[1].0, nav);
        assert!(app.window_leaves().iter().all(|leaf| !leaf.companion));
        app.close_window(nav.get()).unwrap();
        assert_eq!(mount(&mut app, None).windows, [(main, area)]);
    }

    #[test]
    fn drag_targets_the_pressed_split_even_across_nested_splits() {
        let mut app = App::default();
        app.open("/work".into());
        let root = ResourceId::Conversation(app.current().unwrap().id);
        let mount = |app: &mut App| {
            let layout = app
                .mount_group(
                    root,
                    "work".into(),
                    "Work".into(),
                    None,
                    Bounds {
                        x: 10,
                        y: 1,
                        width: 101,
                        height: 20,
                    },
                )
                .unwrap();
            app.reconcile_focus(layout.windows.iter().map(|&(id, _)| id));
            layout
        };
        mount(&mut app);
        app.window_action(WindowAction::SplitRight).unwrap();
        mount(&mut app);
        app.window_action(WindowAction::SplitRight).unwrap();
        let layout = mount(&mut app);
        let focused = app.panel();
        let outer = app.divider_at(60, 3).unwrap();
        let inner = app.divider_at(layout.separators[1].x, 3).unwrap();
        for x in [55, 48] {
            app.window_action(WindowAction::DragDivider(outer, x, 9))
                .unwrap();
        }
        assert_eq!(mount(&mut app).separators[0].x, 48);
        app.window_action(WindowAction::DragDivider(inner, 80, 4))
            .unwrap();
        let moved = mount(&mut app);
        assert_eq!((moved.separators[0].x, moved.separators[1].x), (48, 80));
        assert_eq!(app.panel(), focused);
        app.window_action(WindowAction::Zoom).unwrap();
        mount(&mut app);
        assert!(app.divider_at(80, 4).is_none());
        app.window_action(WindowAction::DragDivider(inner, 90, 4))
            .unwrap();
        app.window_action(WindowAction::Zoom).unwrap();
        assert_eq!(mount(&mut app), moved);
    }

    #[test]
    fn rebinding_a_leaf_preserves_geometry_and_retires_old_widgets() {
        let mut app = App::default();
        app.open("/first".into());
        let first = ResourceId::Conversation(app.current().unwrap().id);
        app.open("/second".into());
        let second = ResourceId::Conversation(app.current().unwrap().id);
        let mount = |app: &mut App| {
            app.mount_group(
                second,
                "work".into(),
                "Work".into(),
                None,
                Bounds {
                    width: 140,
                    height: 30,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let left = mount(&mut app).windows[0].0;
        app.reconcile_focus([left].into_iter());
        let right = app.open_window(first, false, true, 0, None).unwrap();
        let layout = mount(&mut app);
        assert_eq!(
            layout.separators,
            [Bounds {
                x: 69,
                y: 0,
                width: 1,
                height: 30
            }]
        );
        app.reconcile_focus(layout.windows.iter().map(|&(id, _)| id));
        let widget = app.panels.register("Old content");
        app.panels.attach(widget, left);
        app.set_window_resource(left.get(), first).unwrap();
        assert!(app.panels.get(widget).is_none());
        assert_eq!(app.panel(), right);
        assert_eq!(mount(&mut app), layout);
        app.set_window_resource(right.get(), second).unwrap();
        assert_eq!(app.panel(), right);
        assert_eq!(app.current().unwrap().id, second.session().unwrap());
        app.reveal_resource("work", first).unwrap();
        assert_eq!(app.selected_resources().next().unwrap().1, first);
        app.close_window(right.get()).unwrap();
        assert!(app.set_window_resource(right.get(), first).is_err());
        assert_eq!(mount(&mut app).windows[0].0, left);
    }
}
