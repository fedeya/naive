//! A session has at most one Lua workspace, at any position among its terminals.
//! Closing a tab retires its windows, never the underlying processes.
use super::*;
use crate::Effect;

pub(super) struct Tabs {
    home: Option<(WindowId, Mode)>,
    current: usize,
    previous: usize,
    items: Vec<Tab>,
}

#[derive(Default)]
struct Tab {
    name: String,
    terminal: Option<TerminalTab>,
}

struct TerminalTab {
    group: Group,
    capture: bool,
}

impl Default for Tabs {
    fn default() -> Self {
        Self::new(Tab::default())
    }
}

impl Tabs {
    fn new(first: Tab) -> Self {
        Self {
            home: None,
            current: 0,
            previous: 0,
            items: vec![first],
        }
    }

    fn selected(&mut self) -> Option<&mut TerminalTab> {
        self.items[self.current].terminal.as_mut()
    }

    fn workspace(&self) -> Option<usize> {
        self.items.iter().position(|tab| tab.terminal.is_none())
    }

    fn remove(&mut self, index: usize) -> Tab {
        let tab = self.items.remove(index);
        // The last shell can exit on its own. Leave a usable session.
        if self.items.is_empty() {
            self.items.push(Tab::default());
        }
        let remaining = |i: usize| (i != index).then(|| i - usize::from(i > index));
        let previous = remaining(self.previous);
        self.current = remaining(self.current).or(previous).unwrap_or(0);
        self.previous = previous
            .filter(|&i| i != self.current)
            .or_else(|| self.workspace().filter(|&i| i != self.current))
            .unwrap_or_else(|| {
                if self.current > 0 {
                    self.current - 1
                } else {
                    self.items.len() - 1
                }
            });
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
            .map_or(1, |s| s.items.len())
    }

    pub fn in_terminal_tab(&self) -> bool {
        self.windows
            .tabs
            .get(&self.active)
            .is_some_and(|set| set.items[set.current].terminal.is_some())
    }

    // Decide once per live session. Clearing a restored draft must not change its layout.
    pub fn wants_shell(&self, id: SessionId) -> bool {
        self.shell_first
            && !self.windows.tabs.contains_key(&Some(id))
            && self.workspace.get(id).is_some_and(|s| {
                s.parent.is_none()
                    && s.conversation.is_none()
                    && s.turns.is_empty()
                    && s.draft.is_empty()
                    && s.backend.is_none()
            })
    }

    pub fn shell_only(&self, id: SessionId) -> bool {
        self.windows
            .tabs
            .get(&Some(id))
            .is_some_and(|set| set.workspace().is_none())
    }

    pub(crate) fn workspace_tab(&self) -> Option<usize> {
        self.windows
            .tabs
            .get(&self.active)?
            .workspace()
            .map(|i| i + 1)
    }

    pub(crate) fn ensure_workspace_tab(&mut self) -> usize {
        let set = self.windows.tabs.entry(self.active).or_default();
        if let Some(index) = set.workspace() {
            return index + 1;
        }
        set.items.push(Tab::default());
        set.items.len()
    }

    pub fn open_agent_tab(&mut self) -> Effect {
        let Some(id) = self.active else {
            self.notify("Open a session first".into());
            return Effect::None;
        };
        let number = self.ensure_workspace_tab();
        self.select_tab(number);
        self.focus_panel(self.panels.prompt());
        self.mode = Mode::Insert;
        self.connect_agent(id)
    }

    pub fn tab_label(&self, number: usize) -> Option<(&str, Option<ResourceId>)> {
        let tab = self
            .windows
            .tabs
            .get(&self.active)?
            .items
            .get(number.checked_sub(1)?)?;
        let resource = match &tab.terminal {
            Some(t) => Some(self.panels.window(t.group.selected)?.resource),
            None => None,
        };
        Some((&tab.name, resource))
    }

    pub fn rename_tab(&mut self, name: String) {
        let set = self.windows.tabs.entry(self.active).or_default();
        set.items[set.current].name = name.trim().replace(char::is_control, " ");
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
        if self.in_terminal_tab() {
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
        } else {
            let (id, mode) = set
                .home
                .take()
                .unwrap_or((self.panels.native_prompt(), Mode::Insert));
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

    pub(crate) fn new_terminal_tab(&mut self, resource: ResourceId, first: bool) {
        let id = self
            .panels
            .add_window("Terminal".into(), ViewState::new(resource, None));
        let tab = Tab {
            name: String::new(),
            terminal: Some(TerminalTab {
                group: Group {
                    tree: Tree::Leaf(id),
                    area: Bounds::default(),
                    selected: id,
                    zoom: false,
                },
                capture: true,
            }),
        };
        let entry = self.windows.tabs.entry(self.active);
        if first && let std::collections::hash_map::Entry::Vacant(slot) = entry {
            slot.insert(Tabs::new(tab));
            self.restore_tab();
        } else {
            entry.or_default().items.push(tab);
            self.select_tab(self.tab_count());
        }
    }

    pub(crate) fn focus_terminal_tab(&mut self, resource: ResourceId) -> bool {
        let Some(set) = self.windows.tabs.get(&self.active) else {
            return false;
        };
        let Some((index, id)) = set.items.iter().enumerate().find_map(|(index, tab)| {
            let tab = tab.terminal.as_ref()?;
            self.panels.iter().find_map(|(id, panel)| {
                (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                    && tab.group.tree.contains(id))
                .then_some((index, id))
            })
        }) else {
            return false;
        };
        self.select_tab(index + 1);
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
        if !self.in_terminal_tab() && (self.active.is_none() || self.tab_count() == 1) {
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
        if let Some(terminal) = tab.terminal {
            terminal.group.retire(&mut self.panels);
        }
        self.restore_tab();
    }

    pub(super) fn remove_tab_window(&mut self, id: WindowId) {
        let mut restore = false;
        for (session, set) in &mut self.windows.tabs {
            let Some((index, group)) = set.items.iter_mut().enumerate().find_map(|(i, tab)| {
                let group = &mut tab.terminal.as_mut()?.group;
                group.tree.contains(id).then_some((i, group))
            }) else {
                continue;
            };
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
                restore = *session == self.active && index == set.current;
                set.remove(index);
                break;
            }
            restore = *session == self.active && index == set.current;
            break;
        }
        if restore {
            self.restore_tab();
        }
    }

    pub(super) fn retire_tabs(&mut self, session: SessionId) {
        if let Some(set) = self.windows.tabs.remove(&Some(session)) {
            for tab in set.items {
                if let Some(terminal) = tab.terminal {
                    terminal.group.retire(&mut self.panels);
                }
            }
        }
    }
}
