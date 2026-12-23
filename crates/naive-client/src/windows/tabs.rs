//! The first tab is the Lua workspace. Other tabs each own a split tree.
//! Closing a tab retires its windows, never the underlying processes.
use super::*;

#[derive(Default)]
pub(super) struct Tabs {
    home: Option<(WindowId, Mode)>,
    home_name: String,
    // Zero is home. Public tab numbers start at one.
    current: usize,
    previous: usize,
    items: Vec<Tab>,
}

struct Tab {
    group: Group,
    name: String,
    capture: bool,
}

impl Tabs {
    fn selected(&mut self) -> Option<&mut Tab> {
        self.items.get_mut(self.current.checked_sub(1)?)
    }

    fn remove(&mut self, index: usize) -> Tab {
        let tab = self.items.remove(index - 1);
        if self.current == index {
            self.current = self.previous;
            self.previous = 0;
        }
        if self.previous == index {
            self.previous = 0;
        }
        self.current -= usize::from(self.current > index);
        self.previous -= usize::from(self.previous > index);
        tab
    }
}

impl Windows {
    pub(super) fn group_mut(
        &mut self,
        session: Option<SessionId>,
        id: WindowId,
    ) -> Option<&mut Group> {
        if let Some(tab) = self.tabs.get_mut(&session).and_then(Tabs::selected) {
            return tab.group.tree.contains(id).then_some(&mut tab.group);
        }
        self.groups
            .get_mut(&session?)?
            .values_mut()
            .find(|g| g.tree.contains(id))
    }
}

impl App {
    pub fn toggle_tab_bar(&mut self) {
        self.tab_bar_hidden = !self.tab_bar_hidden;
    }

    pub fn show_tab_bar(&self) -> bool {
        !self.tab_bar_hidden && self.tab_count() > 1
    }

    pub(crate) fn remember_tab_mode(&mut self) {
        if let Some(tab) = self
            .windows
            .tabs
            .get_mut(&self.active)
            .and_then(Tabs::selected)
        {
            tab.capture = self.mode == Mode::Terminal;
        }
    }

    pub fn tab_number(&self) -> usize {
        self.windows
            .tabs
            .get(&self.active)
            .map_or(1, |s| s.current + 1)
    }

    pub fn tab_count(&self) -> usize {
        self.windows
            .tabs
            .get(&self.active)
            .map_or(1, |s| s.items.len() + 1)
    }

    pub fn tab_label(&self, number: usize) -> Option<(&str, Option<ResourceId>)> {
        let set = self.windows.tabs.get(&self.active)?;
        if number == 1 {
            return Some((&set.home_name, None));
        }
        let tab = set.items.get(number.checked_sub(2)?)?;
        Some((
            &tab.name,
            Some(self.panels.window(tab.group.selected)?.resource),
        ))
    }

    pub fn rename_tab(&mut self, name: String) {
        let set = self.windows.tabs.entry(self.active).or_default();
        let name = name.trim().replace(char::is_control, " ");
        if let Some(tab) = set.selected() {
            tab.name = name;
        } else {
            set.home_name = name;
        }
    }

    pub fn last_tab(&mut self) {
        if let Some(set) = self.windows.tabs.get(&self.active) {
            self.select_tab(set.previous + 1);
        }
    }

    pub fn select_tab(&mut self, number: usize) {
        if number == 0 || number > self.tab_count() {
            self.notify("No such tab".into());
            return;
        }
        self.close_float();
        self.terminal_fullscreen = false;
        let panel = self.panel();
        let set = self.windows.tabs.entry(self.active).or_default();
        if number == set.current + 1 {
            return;
        }
        if let Some(tab) = set.selected() {
            tab.capture = self.mode == Mode::Terminal;
        } else {
            // The Lua draft surface may be recreated between sessions.
            let panel = if panel == self.panels.prompt() {
                self.panels.native_prompt()
            } else {
                panel
            };
            set.home = Some((panel, self.mode));
        }
        set.previous = set.current;
        set.current = number - 1;
        self.restore_tab();
    }

    pub(crate) fn restore_terminal_tab(&mut self) {
        if self
            .windows
            .tabs
            .get(&self.active)
            .is_some_and(|s| s.home.is_some())
        {
            self.restore_tab();
        }
    }

    fn restore_tab(&mut self) {
        self.windows.visible.clear();
        self.terminal_revision += 1;
        let set = self.windows.tabs.get_mut(&self.active).unwrap();
        if let Some(tab) = set.selected() {
            let id = tab.group.selected;
            let capture = tab.capture;
            self.remember_terminal(id);
            self.focus_panel(id);
            if capture {
                self.mode = Mode::Terminal;
            }
        } else if let Some((id, mode)) = set.home.take() {
            let id = if id == self.panels.native_prompt() {
                self.panels.prompt()
            } else {
                id
            };
            if self.panels.focusable(id) {
                self.remember_terminal(id);
                self.focus_panel(id);
                self.mode = mode;
            } else {
                self.focus_panel(self.panels.transcript());
            }
        }
    }

    pub(crate) fn new_terminal_tab(&mut self, resource: ResourceId) {
        let id = self
            .panels
            .add_window("Terminal".into(), ViewState::new(resource, None));
        let set = self.windows.tabs.entry(self.active).or_default();
        set.items.push(Tab {
            group: Group {
                tree: Tree::Leaf(id),
                area: Bounds::default(),
                selected: id,
                zoom: false,
            },
            name: String::new(),
            capture: true,
        });
        self.select_tab(self.tab_count());
    }

    pub(crate) fn focus_terminal_tab(&mut self, resource: ResourceId) -> bool {
        let Some(set) = self.windows.tabs.get(&self.active) else {
            return false;
        };
        let Some((index, id)) = set.items.iter().enumerate().find_map(|(index, tab)| {
            self.panels.iter().find_map(|(id, panel)| {
                (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                    && tab.group.tree.contains(id))
                .then_some((index, id))
            })
        }) else {
            return false;
        };
        self.select_tab(index + 2);
        self.focus_panel(id);
        self.mode = Mode::Terminal;
        true
    }

    pub fn mount_tab(&mut self, area: Bounds) -> Vec<(WindowId, Bounds)> {
        let Some(tab) = self
            .windows
            .tabs
            .get_mut(&self.active)
            .and_then(Tabs::selected)
        else {
            return Vec::new();
        };
        tab.group.mount(area, &mut self.panels, "Terminal")
    }

    pub fn close_tab(&mut self) {
        let number = self.tab_number();
        if number == 1 {
            self.notify("The workspace tab stays open".into());
            return;
        }
        self.close_float();
        self.terminal_fullscreen = false;
        let tab = self
            .windows
            .tabs
            .get_mut(&self.active)
            .unwrap()
            .remove(number - 1);
        tab.group.retire(&mut self.panels);
        self.restore_tab();
    }

    pub(super) fn remove_tab_window(&mut self, id: WindowId) {
        let mut restore = false;
        for (session, set) in &mut self.windows.tabs {
            let Some(index) = set.items.iter().position(|t| t.group.tree.contains(id)) else {
                continue;
            };
            let group = &mut set.items[index].group;
            if let Some(other) = group.tree.remove(id) {
                if matches!(group.tree, Tree::Leaf(_)) {
                    group.zoom = false;
                }
                if group.selected != id {
                    continue;
                }
                group.selected = other;
                group.zoom = false;
            } else {
                restore = *session == self.active && index + 1 == set.current;
                set.remove(index + 1);
                break;
            }
            restore = *session == self.active && index + 1 == set.current;
            break;
        }
        if restore {
            self.restore_tab();
        }
    }

    pub(super) fn retire_tabs(&mut self, session: SessionId) {
        if let Some(set) = self.windows.tabs.remove(&Some(session)) {
            for tab in set.items {
                tab.group.retire(&mut self.panels);
            }
        }
    }
}
