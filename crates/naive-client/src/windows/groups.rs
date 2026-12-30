//! Tabpage keys are client-wide. Lua chooses which trees to mount.
use super::*;
use crate::Event;

impl Windows {
    pub(crate) fn group_session(&self, id: WindowId) -> Option<SessionId> {
        self.tabs
            .values()
            .find(|tab| tab.tree.contains(id))?
            .session
    }

    pub(super) fn tab_mut(&mut self, id: WindowId) -> Option<&mut Tabpage> {
        self.tabs.values_mut().find(|tab| tab.tree.contains(id))
    }
}

impl App {
    pub fn last_conversation_window(&self) -> Option<WindowId> {
        self.view.windows.last.get(&self.view.active?).copied()
    }

    /// Groups whose tree no longer consists of the original resource alone.
    /// Report the zoomed resource before the layout mounts the group.
    pub fn split_groups(&self) -> impl Iterator<Item = (&str, Option<ResourceId>)> + '_ {
        self.view
            .windows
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
                let zoomed = group.zoomed().and_then(|id| self.panels.window(id));
                (key.as_str(), zoomed.map(|view| view.resource))
            })
    }

    /// The identity of a group is available even when Lua is borrowing
    /// the widget registry to handle input.
    pub fn window_root(&self, key: &str) -> Option<ResourceId> {
        Some(self.view.windows.tabs.get(key)?.root)
    }

    pub fn terminal_windows(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.view.windows.tabs.iter().filter_map(|(key, group)| {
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
        self.view.windows.tabs.iter().filter_map(|(key, tab)| {
            Some((key.as_str(), self.panels.window(tab.selected)?.resource))
        })
    }

    /// Reveal the requested resource when entering a layout. Select an
    /// existing leaf first, including leaves hidden by zoom or narrow sizing.
    pub fn reveal_resource(&mut self, key: &str, resource: ResourceId) -> Result<(), &'static str> {
        let Some(tab) = self.view.windows.tabs.get_mut(key) else {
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
            let id = tab.selected;
            self.set_window_resource(id.get(), resource)?;
        }
        Ok(())
    }

    pub fn resource_tabs(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.view
            .windows
            .tabs
            .iter()
            .filter(|(_, g)| g.independent && !matches!(g.root, ResourceId::Terminal(_)))
            .map(|(k, g)| (k.as_str(), g.root))
    }

    pub fn release_window(&mut self, key: &str) -> Result<(), &'static str> {
        let group = self
            .view
            .windows
            .tabs
            .remove(key)
            .ok_or("Unknown window key")?;
        self.view
            .windows
            .visible
            .retain(|id| !group.tree.contains(*id));
        self.view
            .windows
            .last
            .retain(|_, id| !group.tree.contains(*id));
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
            (ResourceId::Conversation(session), None) => self.view.anchors.get(&session).copied(),
            _ => None,
        };
        let view = ViewState::new(resource, anchor);
        let id = self.panels.add_window(String::new(), view);
        self.view.windows.tabs.insert(
            key,
            Tabpage {
                independent,
                session: resource.session().or(self.view.active),
                root: resource,
                previous: None,
                resume: matches!(resource, ResourceId::Terminal(_)).then_some((id, Mode::Terminal)),
                tree: Tree::Leaf(id),
                dividers: Vec::new(),
                area: Bounds::default(),
                selected: id,
                zoom: false,
                overlay: None,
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
        self.validate_resource(resource)?;
        if !self.view.windows.tabs.contains_key(&key) {
            self.insert_tab(key.clone(), resource, false, follow);
        }
        let tab = self.view.windows.tabs.get_mut(&key).unwrap();
        Ok(tab.mount(area, &mut self.panels, &title))
    }

    pub(crate) fn open_terminal_window(&mut self, resource: ResourceId, startup: bool) {
        self.open_group(resource, startup, None);
    }

    pub(super) fn open_group(
        &mut self,
        resource: ResourceId,
        startup: bool,
        split: Option<(String, bool)>,
    ) -> (String, WindowId) {
        let key = loop {
            self.view.windows.next_tab += 1;
            let key = format!("tab:{}", self.view.windows.next_tab);
            if !self.view.windows.tabs.contains_key(&key) {
                break key;
            }
        };
        let id = self.insert_tab(key.clone(), resource, true, None);
        self.lifecycle(Event::WindowOpened {
            session: self.view.active,
            key: key.clone(),
            startup,
            split,
        });
        (key, id)
    }

    pub(crate) fn resume_window(&mut self, resource: ResourceId) -> bool {
        let Some(view) = self
            .window_leaves()
            .into_iter()
            .filter(|w| {
                self.panels
                    .window(w.id)
                    .is_some_and(|v| v.resource == resource)
            })
            .min_by_key(|w| !w.visible)
        else {
            return false;
        };
        let (id, key) = (view.id, view.group.to_owned());
        self.resume_leaf(id, key);
        true
    }

    pub(super) fn resume_leaf(&mut self, id: WindowId, key: String) {
        let previous = self.view.active;
        self.remember_capture();
        self.focus_panel(id);
        self.view.mode = Mode::Terminal;
        if self.view.active != previous {
            self.view.previous = previous;
            if let Some(session) = self.current().filter(|s| s.host.is_none()) {
                self.view
                    .last_focused
                    .insert(session.project().to_owned(), session.id);
            }
        }
        self.lifecycle(Event::WindowOpened {
            session: self.view.active,
            key,
            startup: false,
            split: None,
        });
    }

    pub fn terminal_layout(&self) -> bool {
        !self.view.windows.visible.is_empty()
            && self.view.windows.visible.iter().all(|&id| {
                self.view
                    .windows
                    .tabs
                    .values()
                    .any(|tab| matches!(tab.root, ResourceId::Terminal(_)) && tab.tree.contains(id))
            })
    }

    pub fn remember_capture(&mut self) {
        let id = self.panel();
        let owner = self.panels.owner(id);
        if id == self.panels.native_prompt() && self.view.mode == Mode::Insert {
            self.view.windows.pending_prompt = true;
        }
        if let Some(tab) = self.view.windows.tab_mut(owner)
            && tab.selected == owner
        {
            let target = if id == self.panels.prompt() {
                self.panels.native_prompt()
            } else {
                id
            };
            tab.resume = Some((target, self.view.mode));
        }
    }

    pub fn focused_group(&self) -> Option<&str> {
        self.view.windows.pending_group.as_deref().or_else(|| {
            let owner = self.panels.owner(self.panel());
            self.view
                .windows
                .tabs
                .iter()
                .find_map(|(key, group)| group.tree.contains(owner).then_some(key.as_str()))
        })
    }

    pub fn focus_group(&mut self, key: String) {
        self.view.windows.pending_group = Some(key);
    }

    pub(crate) fn restore_focus(&mut self, visible: &[WindowId], previous: &[WindowId]) {
        if let Some(key) = self.view.windows.pending_group.take()
            && let Some(tab) = self.view.windows.tabs.get(&key)
            && self.view.windows.visible.contains(&tab.selected)
        {
            self.view.windows.pending_prompt = false;
            return self.resume_focus(visible, tab.selected, tab.resume);
        }
        let owner = self.panels.owner(self.panel());
        if visible.contains(&self.panels.prompt())
            && std::mem::take(&mut self.view.windows.pending_prompt)
        {
            self.focus_panel(self.panels.prompt());
            self.view.mode = Mode::Insert;
            return;
        }
        if self.view.windows.visible.contains(&owner) {
            return;
        }
        let Some(tab) = self.view.windows.visible.iter().find_map(|id| {
            self.view
                .windows
                .tabs
                .values()
                .find(|tab| tab.selected == *id)
        }) else {
            return;
        };
        if visible.contains(&self.panel())
            && (!self.has_layout_split(self.panel())
                || previous.iter().any(|&id| tab.tree.contains(id)))
        {
            return;
        }
        self.resume_focus(visible, tab.selected, tab.resume);
    }

    fn resume_focus(
        &mut self,
        visible: &[WindowId],
        selected: WindowId,
        resume: Option<(WindowId, Mode)>,
    ) {
        let (mut target, mode) = if self.window_terminal(selected).is_some() {
            resume
                .filter(|&(target, mode)| {
                    target == selected && matches!(mode, Mode::Terminal | Mode::Normal)
                })
                .unwrap_or((selected, Mode::Terminal))
        } else {
            resume.unwrap_or((selected, Mode::Normal))
        };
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
            self.view.mode = mode;
        }
    }
}

impl App {
    fn validate_resource(&self, resource: ResourceId) -> Result<(), &'static str> {
        match resource {
            ResourceId::Conversation(session) | ResourceId::Plugin(_, Some(session))
                if self.projection.workspace.get(session).is_none() =>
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
        self.panels.retire_children(id);
        *self.panels.window_mut(id).unwrap() = next;
        let tab = self.view.windows.tab_mut(id).unwrap();
        if tab.overlay == Some(id) && !matches!(resource, ResourceId::Plugin(..)) {
            tab.overlay = None;
            tab.zoom = false;
        }
        if tab.selected == id {
            tab.resume = None;
        }
        tab.repair_root(&self.panels);
        self.view.windows.last.retain(|_, last| *last != id);
        if focused {
            self.panels.focus(id);
            self.sync_focus(id);
            if self.window_terminal(id).is_some() {
                self.remember_terminal(id);
                self.view.mode = Mode::Terminal;
            }
        }
        Ok(id)
    }

    pub fn open_window(
        &mut self,
        resource: ResourceId,
        tab: bool,
        right: bool,
        replace: Option<u64>,
        placement: Option<&str>,
    ) -> Result<WindowId, &'static str> {
        self.validate_resource(resource)?;
        if let Some(place) = placement
            && (!matches!(place, "float" | "maximized")
                || !matches!(resource, ResourceId::Plugin(..)))
        {
            return Err("Expected a floating or maximized plugin window");
        }
        let focused = self.panels.owner(self.panel());
        let target = self
            .view
            .windows
            .visible
            .iter()
            .copied()
            .find(|id| *id == focused)
            .or_else(|| {
                self.last_conversation_window()
                    .filter(|id| self.view.windows.visible.contains(id))
            })
            .or_else(|| self.view.windows.visible.first().copied());
        if placement == Some("float") && (tab || replace.is_some() || target.is_none()) {
            return Err("A float needs a sibling");
        }
        let previous = replace
            .map(|old| {
                self.view
                    .windows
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
            let group = self.view.windows.tab_mut(old).ok_or("Window closed")?;
            let next = self
                .panels
                .add_window(String::new(), ViewState::new(resource, None));
            *group.tree.leaf(old).unwrap() = Tree::Leaf(next);
            group.overlay = None;
            group.selected = next;
            group.resume = None;
            group.repair_root(&self.panels);
            self.view.windows.visible.retain(|id| *id != old);
            self.view.windows.last.retain(|_, id| *id != old);

            self.panels.retire(old);
            next
        } else if let Some(target) = target.filter(|_| !tab) {
            let group = self
                .view
                .windows
                .tab_mut(target)
                .ok_or("Focus a window first")?;
            let next = group.insert_leaf(&mut self.panels, target, resource, right);
            if placement.is_none() {
                group.reveal_split(target);
            }
            group.select(next);
            next
        } else {
            self.remember_capture();
            self.open_group(resource, false, None).1
        };
        self.select_window(id);
        if let Some(place) = placement {
            self.place_window(id.get(), place)?;
        }
        Ok(id)
    }

    /// Stable tree order within each tab, including hidden windows.
    pub fn window_leaves(&self) -> Vec<WindowLeaf<'_>> {
        let mut leaves = Vec::new();
        let mut groups: Vec<_> = self.view.windows.tabs.iter().collect();
        groups.sort_by_key(|(key, _)| *key);
        for (key, group) in groups {
            group.tree.visit(&mut |id| {
                leaves.push(WindowLeaf {
                    group: key,
                    independent: group.independent,
                    id,
                    visible: self.view.windows.visible.contains(&id),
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
        self.focus_panel(id);
        if self.window_terminal(id).is_some() {
            self.remember_terminal(id);
            self.view.mode = Mode::Terminal;
        }
    }

    /// Change placement without replacing the leaf or its focused child.
    pub fn place_window(&mut self, window: u64, placement: &str) -> Result<(), &'static str> {
        let id = self.resolve_window(window)?;
        let group = self.view.windows.tab_mut(id).unwrap();
        match placement {
            "right" | "down" => {
                let Some((
                    Tree::Split {
                        side_by_side,
                        children,
                        share,
                    },
                    side,
                )) = group.tree.parent(id)
                else {
                    return Err("Only one window");
                };
                *side_by_side = placement == "right";
                if side == 0 {
                    children.swap(0, 1);
                    share.0 = share.1 - share.0;
                }
            }
            "float" if matches!(group.tree, Tree::Leaf(_)) => {
                return Err("A float needs a sibling");
            }
            "float"
                if !matches!(
                    self.panels.window(id).unwrap().resource,
                    ResourceId::Plugin(..)
                ) =>
            {
                return Err("Expected a plugin window");
            }
            "float" | "maximized" => (),
            _ => return Err("Unknown placement"),
        }
        group.select(id);
        group.overlay = (placement == "float").then_some(id);
        if placement != "float" {
            group.zoom = placement == "maximized";
        }
        group.sync_placement(&mut self.panels);
        if self.panels.owner(self.panel()) != id {
            self.select_window(id);
        }
        Ok(())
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
        let group = self.view.windows.tab_mut(id).unwrap();
        if group.independent && matches!(group.tree, Tree::Leaf(_)) {
            let key = self
                .view
                .windows
                .tabs
                .iter()
                .find(|(_, g)| g.tree.contains(id))
                .unwrap()
                .0
                .clone();
            return self.release_window(&key);
        }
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
        group.removed(id, target, &mut self.panels);
        let target = group.selected;
        self.view.windows.visible.retain(|&visible| visible != id);
        self.view.windows.last.retain(|_, last| *last != id);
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
    fn layout_ratios_retain_exact_drag_and_keyboard_positions() {
        let mut app = App::default();
        let panel = app.panels.register("Log");
        app.reconcile_focus([panel].into_iter());
        let mount = |app: &mut App, width| {
            app.clear_layout_splits();
            let area = Bounds {
                x: 5,
                y: 2,
                width,
                height: 14,
            };
            let slot = LayoutSlot::default();
            let (divider, parts) = app
                .layout_split(
                    "log".into(),
                    area,
                    true,
                    SplitSize::Percent(50.0),
                    slot,
                    [10, 10],
                )
                .unwrap();
            app.layout_panel(panel, slot.child(divider, false));
            parts[0].width
        };
        assert_eq!(mount(&mut app, 301), 150);
        let drag = app.divider_at(155, 3).unwrap();
        app.window_action(WindowAction::DragDivider(drag, 132, 3))
            .unwrap();
        assert_eq!(mount(&mut app, 301), 127);
        assert_eq!(mount(&mut app, 601), 254);
        app.window_action(WindowAction::ResizeCells(Direction::Right, 10))
            .unwrap();
        assert_eq!(mount(&mut app, 301), 132);
        app.window_action(WindowAction::Resize(10)).unwrap();
        assert_eq!(mount(&mut app, 601), 324);
        assert_eq!(mount(&mut app, 21), 10);
        assert_eq!(mount(&mut app, 301), 162);
        app.release_split("log");
        assert!(app.view.windows.sizes.is_empty());
        assert_eq!(mount(&mut app, 301), 150);
    }

    #[test]
    fn layout_dividers_keep_requested_cells_and_ignore_retired_targets() {
        let mut app = App::default();
        let mount = |app: &mut App, height| {
            app.clear_layout_splits();
            let area = Bounds {
                x: 5,
                y: 3,
                width: 40,
                height,
            };
            app.layout_split(
                "files".into(),
                area,
                false,
                SplitSize::Cells(9),
                LayoutSlot::default(),
                [4, 5],
            )
            .unwrap()
            .1
        };
        let [top, divider, bottom] = mount(&mut app, 30);
        assert_eq!(
            (top.height, divider.y, bottom.y, bottom.height),
            (9, 12, 13, 20)
        );
        let handle = app.divider_at(6, 12).unwrap();
        assert_eq!(app.divider_at(4, 12), None);
        app.window_action(WindowAction::DragDivider(handle, 6, 22))
            .unwrap();
        assert_eq!(mount(&mut app, 15)[0].height, 9);
        assert_eq!(mount(&mut app, 30)[0].height, 19);
        app.clear_layout_splits();
        app.panels.retain_views(None, |_| false);
        assert_eq!(app.divider_at(6, 22), None);
        mount(&mut app, 30);
        app.window_action(WindowAction::DragDivider(handle, 6, 0))
            .unwrap();
        assert_eq!(mount(&mut app, 30)[0].height, 19);
        let handle = app.divider_at(6, 22).unwrap();
        app.window_action(WindowAction::DragDivider(handle, 6, 0))
            .unwrap();
        assert_eq!(mount(&mut app, 30)[0].height, 4);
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

    fn mount_work(app: &mut App, width: u16) -> Vec<(WindowId, Bounds)> {
        let root = ResourceId::Conversation(app.current().unwrap().id);
        let layout = app
            .mount_group(
                root,
                "work".into(),
                String::new(),
                None,
                Bounds {
                    width,
                    height: 20,
                    ..Default::default()
                },
            )
            .unwrap();
        app.reconcile_focus(layout.windows.iter().map(|(id, _)| *id));
        layout.windows
    }

    #[test]
    fn resource_split_shows_both_windows_as_soon_as_they_fit() {
        let mut app = App::default();
        app.open("/work".into());
        let first = mount_work(&mut app, 24)[0].0;
        let plugin = ResourceId::Plugin(12, None);
        let id = app.open_window(plugin, false, true, None, None).unwrap();
        let narrow = mount_work(&mut app, 24);
        assert_eq!(narrow.len(), 1);
        assert_eq!(narrow[0].0, id);
        let wide = mount_work(&mut app, 25);
        assert_eq!((wide[0].0, wide[1].0), (first, id));
    }

    #[test]
    fn overlay_can_open_before_the_tree_has_room_to_dock() {
        let mut app = App::default();
        app.open("/work".into());
        let first = mount_work(&mut app, 24)[0].0;
        let id = app
            .open_window(
                ResourceId::Plugin(12, None),
                false,
                true,
                None,
                Some("float"),
            )
            .unwrap();
        let overlay = mount_work(&mut app, 24);
        assert_eq!((overlay[0].0, overlay[1].0), (first, id));
        assert!(overlay[1].1.x > 0 && overlay[1].1.width < overlay[0].1.width);
        app.place_window(id.get(), "right").unwrap();
        assert_eq!(mount_work(&mut app, 24)[0].0, id);
        assert_eq!(mount_work(&mut app, 90)[1].0, id);
        app.place_window(id.get(), "maximized").unwrap();
        assert_eq!(mount_work(&mut app, 90).len(), 1);
        app.close_window(id.get()).unwrap();
        assert_eq!(mount_work(&mut app, 90)[0].0, first);
        assert!(app.place_window(id.get(), "float").is_err());
    }

    #[test]
    fn moving_a_leaf_preserves_its_share_and_the_last_leaf_cannot_float() {
        let mut app = App::default();
        app.open("/work".into());
        let root = ResourceId::Conversation(app.current().unwrap().id);
        let mount = |app: &mut App| {
            let layout = app
                .mount_group(
                    root,
                    "work".into(),
                    String::new(),
                    None,
                    Bounds {
                        width: 101,
                        height: 24,
                        ..Default::default()
                    },
                )
                .unwrap();
            app.reconcile_focus(layout.windows.iter().map(|(id, _)| *id));
            layout.windows
        };
        let base = mount(&mut app)[0].0;
        let plugin = ResourceId::Plugin(2, None);
        assert!(
            app.open_window(plugin, true, true, None, Some("float"))
                .is_err()
        );
        let left = app.open_window(plugin, false, true, None, None).unwrap();
        mount(&mut app);
        app.window_action(WindowAction::Swap).unwrap();
        app.window_action(WindowAction::Resize(20)).unwrap();
        let width = mount(&mut app)[0].1.width;
        assert_ne!(width, 50);
        app.place_window(left.get(), "right").unwrap();
        let moved = mount(&mut app);
        assert_eq!((moved[1].0, moved[1].1.width), (left, width));
        app.place_window(left.get(), "float").unwrap();
        assert_eq!(mount(&mut app).len(), 2);
        app.close_window(base.get()).unwrap();
        assert_eq!(mount(&mut app)[0].1.width, 101);
        assert!(!app.panels.window(left).unwrap().floating);
        assert!(app.place_window(left.get(), "float").is_err());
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
        let right = app.open_window(first, false, true, None, None).unwrap();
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

    #[test]
    fn resuming_a_mounted_terminal_does_not_redirect_a_local_project() {
        use crate::{Command, TerminalPlacement, TerminalSpec};

        let mut app = App::default();
        app.open("/work".into());
        let local = app.current().unwrap().id;
        let remote = app.workspace_mut().restore_on_host(
            Some("studio".into()),
            "/work".into(),
            naive_core::Record::new(),
        );
        app.dispatch(Command::Focus(remote));
        app.show_new_terminal(
            1,
            TerminalSpec {
                host: Some("studio".into()),
                cwd: "/work".into(),
                argv: vec![],
            },
            TerminalPlacement::Window,
        )
        .unwrap();
        app.dispatch(Command::Focus(local));
        assert!(app.resume_window(ResourceId::Terminal(1)));
        assert_eq!(app.current().unwrap().id, remote);
        app.open("/work".into());
        assert_eq!(app.current().unwrap().id, local);
    }
}
