//! Tabpage keys are client-wide. Lua chooses which windows to mount.
use super::*;
use crate::Event;
#[derive(Debug, PartialEq, Eq)]
pub enum ResourceError {
    Draft,
    TerminalExited,
    Unavailable,
    AlreadyVisible,
    Closed,
}

impl Windows {
    pub(crate) fn group_session(&self, id: WindowId) -> Option<SessionId> {
        self.tabs.values().find(|tab| tab.id == id)?.session
    }

    pub(super) fn tab_mut(&mut self, id: WindowId) -> Option<&mut Tabpage> {
        self.tabs.values_mut().find(|tab| tab.id == id)
    }
}

impl App {
    pub fn last_conversation_window(&self) -> Option<WindowId> {
        self.view.windows.last.get(&self.view.active?).copied()
    }

    /// The identity of a group is available even when Lua is borrowing
    /// the widget registry to handle input.
    pub fn window_root(&self, key: &str) -> Option<ResourceId> {
        Some(self.view.windows.tabs.get(key)?.root)
    }

    pub fn terminal_windows(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.view
            .windows
            .tabs
            .iter()
            .filter(|(_, tab)| matches!(tab.root, ResourceId::Terminal(_)))
            .map(|(key, tab)| (key.as_str(), tab.root))
    }

    pub fn selected_resources(&self) -> impl Iterator<Item = (&str, ResourceId)> + '_ {
        self.view
            .windows
            .tabs
            .iter()
            .map(|(key, tab)| (key.as_str(), tab.root))
    }

    pub fn reveal_resource(
        &mut self,
        key: &str,
        resource: ResourceId,
    ) -> Result<(), ResourceError> {
        if let Some(tab) = self.view.windows.tabs.get(key) {
            self.set_window_resource(tab.id.get(), resource)?;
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
        self.view.windows.visible.retain(|id| group.id != *id);
        self.view.windows.last.retain(|_, id| group.id != *id);
        if self.panels.owner(self.panel()) == group.id {
            self.view.mode = Mode::Normal;
        }
        self.panels.retire(group.id);
        self.lifecycle(Event::WindowClosed(key.into()));
        Ok(())
    }

    fn insert_tab(
        &mut self,
        key: String,
        resource: ResourceId,
        independent: bool,
        follow: Option<bool>,
        area: Bounds,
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
                resume: matches!(resource, ResourceId::Terminal(_)).then_some((id, Mode::Terminal)),
                area,
                id,
            },
        );
        id
    }

    /// The resource seeds the window on first mount.
    pub fn mount_group(
        &mut self,
        resource: ResourceId,
        key: String,
        title: String,
        follow: Option<bool>,
        area: Bounds,
        slot: LayoutSlot,
    ) -> Result<WindowId, ResourceError> {
        self.validate_resource(resource)?;
        let id = if let Some(tab) = self.view.windows.tabs.get_mut(&key) {
            tab.area = area;
            tab.id
        } else {
            self.insert_tab(key, resource, false, follow, area)
        };
        self.panels.show_window(id, &title, slot.layer.is_some());
        Ok(id)
    }

    pub(crate) fn terminal_target(&self, target: WindowId) -> Option<(&str, Bounds)> {
        self.view
            .windows
            .tabs
            .iter()
            .find(|(_, g)| g.id == target)
            .map(|(key, g)| (key.as_str(), g.area))
    }

    pub(crate) fn open_group(
        &mut self,
        resource: ResourceId,
        startup: bool,
        split: Option<(String, bool)>,
    ) -> WindowId {
        let key = loop {
            self.view.windows.next_tab += 1;
            let key = format!("tab:{}", self.view.windows.next_tab);
            if !self.view.windows.tabs.contains_key(&key) {
                break key;
            }
        };
        let id = self.insert_tab(key.clone(), resource, true, None, Bounds::default());
        self.lifecycle(Event::WindowOpened {
            session: self.view.active,
            key,
            startup,
            split,
        });
        id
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

    pub(crate) fn resume_leaf(&mut self, id: WindowId, key: String) {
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

    #[cfg(feature = "test-support")]
    pub fn terminal_layout(&self) -> bool {
        !self.view.windows.visible.is_empty()
            && self.view.windows.visible.iter().all(|&id| {
                self.view
                    .windows
                    .tabs
                    .values()
                    .any(|tab| matches!(tab.root, ResourceId::Terminal(_)) && tab.id == id)
            })
    }

    pub fn remember_capture(&mut self) {
        let id = self.panel();
        let owner = self.panels.owner(id);
        if id == self.panels.native_prompt() && self.view.mode == Mode::Insert {
            self.view.windows.pending_prompt = true;
        }
        if let Some(tab) = self.view.windows.tab_mut(owner) {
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
                .find_map(|(key, group)| (group.id == owner).then_some(key.as_str()))
        })
    }

    pub fn focus_group(&mut self, key: String) {
        self.view.windows.pending_group = Some(key);
    }

    pub(crate) fn restore_focus(&mut self, visible: &[WindowId], previous: &[WindowId]) {
        if let Some(key) = self.view.windows.pending_group.take()
            && let Some(tab) = self.view.windows.tabs.get(&key)
            && self.view.windows.visible.contains(&tab.id)
        {
            self.view.windows.pending_prompt = false;
            return self.resume_focus(visible, tab.id, tab.resume);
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
        let Some(tab) = self
            .view
            .windows
            .visible
            .iter()
            .find_map(|id| self.view.windows.tabs.values().find(|tab| tab.id == *id))
        else {
            return;
        };
        if visible.contains(&self.panel())
            && (!self.has_layout_split(self.panel()) || previous.contains(&tab.id))
        {
            return;
        }
        self.resume_focus(visible, tab.id, tab.resume);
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
                            self.panels.get(id).and_then(|p| p.input()),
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
    fn validate_resource(&self, resource: ResourceId) -> Result<(), ResourceError> {
        match resource {
            ResourceId::Conversation(session) | ResourceId::Plugin(_, Some(session))
                if self.projection.workspace.get(session).is_none() =>
            {
                Err(ResourceError::Unavailable)
            }
            ResourceId::Terminal(_) if !self.terminals.iter().any(|t| t.resource == resource) => {
                Err(ResourceError::TerminalExited)
            }
            ResourceId::Draft(_) => Err(ResourceError::Draft),
            _ => Ok(()),
        }
    }

    /// Rebinding preserves window identity and retires widgets owned by the old view.
    pub fn set_window_resource(
        &mut self,
        window: u64,
        resource: ResourceId,
    ) -> Result<WindowId, ResourceError> {
        self.validate_resource(resource)?;
        let id = self
            .resolve_window(window)
            .map_err(|_| ResourceError::Closed)?;
        let view = self.panels.window(id).ok_or(ResourceError::Closed)?;
        if view.resource == resource {
            return Ok(id);
        }
        if matches!(resource, ResourceId::Terminal(_)) && self.terminal_visible(resource) {
            return Err(ResourceError::AlreadyVisible);
        }
        let focused = self.panels.owner(self.panel()) == id;
        let mut next = ViewState::new(resource, None);
        next.floating = view.floating;
        self.panels.retire_children(id);
        *self.panels.window_mut(id).ok_or(ResourceError::Closed)? = next;
        let tab = self.view.windows.tab_mut(id).ok_or(ResourceError::Closed)?;
        tab.resume = None;
        tab.root = resource;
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

    pub fn window_leaves(&self) -> Vec<WindowLeaf<'_>> {
        let mut leaves = Vec::new();
        let mut groups: Vec<_> = self.view.windows.tabs.iter().collect();
        groups.sort_by_key(|(key, _)| *key);
        for (key, group) in groups {
            let id = group.id;
            leaves.push(WindowLeaf {
                group: key,
                independent: group.independent,
                id,
                visible: self.view.windows.visible.contains(&id),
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

    pub fn focus_window(&mut self, window: u64) -> Result<(), &'static str> {
        let id = self.resolve_window(window)?;
        self.remember_capture();
        self.select_window(id);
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
            app.clear_layout_splits();
            let area = Bounds {
                x: 10,
                y: 1,
                width: 101,
                height: 20,
            };
            let slot = LayoutSlot::default();
            let (outer, [left, a, right]) = app
                .layout_split(
                    "outer".into(),
                    area,
                    true,
                    SplitSize::Percent(50.),
                    slot,
                    [12, 25],
                )
                .unwrap();
            let (_, [middle, b, end]) = app
                .layout_split(
                    "inner".into(),
                    right,
                    true,
                    SplitSize::Percent(50.),
                    slot.child(outer, true),
                    [12; 2],
                )
                .unwrap();
            let ids = [left, middle, end]
                .into_iter()
                .enumerate()
                .map(|(i, area)| {
                    app.mount_group(
                        root,
                        i.to_string(),
                        String::new(),
                        None,
                        area,
                        LayoutSlot::default(),
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            app.reconcile_focus(ids.into_iter());
            [a, b]
        };
        let layout = mount(&mut app);
        let focused = app.panel();
        let outer = app.divider_at(60, 3).unwrap();
        let inner = app.divider_at(layout[1].x, 3).unwrap();
        for x in [55, 48] {
            app.window_action(WindowAction::DragDivider(outer, x, 9))
                .unwrap();
        }
        assert_eq!(mount(&mut app)[0].x, 48);
        app.window_action(WindowAction::DragDivider(inner, 80, 4))
            .unwrap();
        let moved = mount(&mut app);
        assert_eq!((moved[0].x, moved[1].x), (48, 80));
        assert_eq!(app.panel(), focused);
        app.clear_layout_splits();
        assert!(app.divider_at(80, 4).is_none());
        app.window_action(WindowAction::DragDivider(inner, 90, 4))
            .unwrap();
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
            app.clear_layout_splits();
            let (_, [a, divider, b]) = app
                .layout_split(
                    "pair".into(),
                    Bounds {
                        width: 140,
                        height: 30,
                        ..Default::default()
                    },
                    true,
                    SplitSize::Cells(69),
                    LayoutSlot::default(),
                    [12; 2],
                )
                .unwrap();
            let left = app
                .mount_group(
                    second,
                    "work".into(),
                    "Work".into(),
                    None,
                    a,
                    LayoutSlot::default(),
                )
                .unwrap();
            let right = app
                .mount_group(
                    first,
                    "other".into(),
                    String::new(),
                    None,
                    b,
                    LayoutSlot::default(),
                )
                .unwrap();
            (left, right, divider)
        };
        let layout = mount(&mut app);
        let (left, right, divider) = layout;
        assert_eq!(
            divider,
            Bounds {
                x: 69,
                y: 0,
                width: 1,
                height: 30
            }
        );
        app.reconcile_focus([left, right].into_iter());
        app.focus_window(right.get()).unwrap();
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
        assert_eq!(
            app.selected_resources()
                .find(|(key, _)| *key == "work")
                .unwrap()
                .1,
            first
        );
        app.release_window("other").unwrap();
        assert!(app.set_window_resource(right.get(), first).is_err());
        assert_eq!(mount(&mut app).0, left);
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
