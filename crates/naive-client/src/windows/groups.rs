//! A detached split tree keeps its windows while another view is mounted.
//! Its ID is the original window ID, which is never recycled.
use super::*;
use crate::{Effect, Session};

#[derive(Clone, Copy)]
pub enum GroupEvent {
    Enter,
    Created(u64),
    Show(u64),
    Removed(u64),
    Toggle,
    Forget,
}

#[derive(Default)]
pub struct GroupPlan {
    pub group: Option<u64>,
    pub connect: bool,
    pub terminal: Option<Vec<String>>,
    pub edit: bool,
}

pub type GroupHandler = Box<dyn Fn(Option<&Session>, GroupEvent) -> Result<GroupPlan, String>>;

pub(super) struct Detached {
    session: Option<SessionId>,
    group: Group,
    capture: bool,
}

impl Windows {
    pub(super) fn group_mut(
        &mut self,
        session: Option<SessionId>,
        id: WindowId,
    ) -> Option<&mut Group> {
        if let Some(key) = self.mounted {
            let group = &mut self.detached.get_mut(&key)?.group;
            return group.tree.contains(id).then_some(group);
        }
        self.groups
            .get_mut(&session?)?
            .values_mut()
            .find(|g| g.tree.contains(id))
    }
}

impl App {
    pub fn mounted_group(&self) -> Option<u64> {
        self.windows.mounted
    }

    pub fn window_groups(&self) -> impl Iterator<Item = (u64, ResourceId)> + '_ {
        self.windows.detached.iter().filter_map(|(&key, view)| {
            if view.session != self.active {
                return None;
            }
            Some((key, self.panels.window(view.group.selected)?.resource))
        })
    }

    pub(crate) fn group_event(
        &mut self,
        session: Option<SessionId>,
        event: GroupEvent,
    ) -> GroupPlan {
        let fallback = || GroupPlan {
            group: match event {
                GroupEvent::Created(id) | GroupEvent::Show(id) => Some(id),
                _ => None,
            },
            connect: matches!(event, GroupEvent::Enter),
            ..Default::default()
        };
        let Some(handler) = &self.on_group else {
            return fallback();
        };
        let result = handler(
            session.and_then(|id| self.sessions().get(id.index())),
            event,
        );
        match result {
            Ok(plan)
                if plan.group.is_none_or(|id| {
                    self.windows
                        .detached
                        .get(&id)
                        .is_some_and(|g| g.session == session)
                }) =>
            {
                plan
            }
            other => {
                self.notify(other.err().unwrap_or_else(|| "Unknown window group".into()));
                fallback()
            }
        }
    }

    pub(crate) fn remember_capture(&mut self) {
        if let Some(id) = self.windows.mounted {
            self.windows.detached.get_mut(&id).unwrap().capture = self.mode == Mode::Terminal;
        }
    }

    pub fn change_group(
        &mut self,
        target: Option<u64>,
        release: Option<u64>,
        edit: bool,
    ) -> Result<Effect, &'static str> {
        for id in [target, release].into_iter().flatten() {
            if !self
                .windows
                .detached
                .get(&id)
                .is_some_and(|g| g.session == self.active)
            {
                return Err("Unknown window group");
            }
        }
        if release.is_some() && target == release || edit && target.is_some() {
            return Err("Invalid window group transition");
        }
        self.close_float();
        self.terminal_fullscreen = false;
        if target != self.windows.mounted {
            self.remember_capture();
            if self.windows.mounted.is_none() {
                let panel = if self.panel() == self.panels.prompt() {
                    self.panels.native_prompt()
                } else {
                    self.panel()
                };
                self.windows
                    .return_focus
                    .insert(self.active, (panel, self.mode));
            }
            self.restore_group(target);
        }
        if let Some(id) = release {
            self.windows
                .detached
                .remove(&id)
                .unwrap()
                .group
                .retire(&mut self.panels);
            self.terminal_revision += 1;
        }
        if edit && let Some(id) = self.active {
            self.pending_terminal = None;
            self.edit_prompt();
            return Ok(self.connect_agent(id));
        }
        Ok(Effect::None)
    }

    fn edit_prompt(&mut self) {
        self.focus_panel(self.panels.prompt());
        self.mode = Mode::Insert;
    }

    pub(crate) fn restore_group(&mut self, target: Option<u64>) {
        self.windows.visible.clear();
        self.windows.mounted = target;
        self.terminal_revision += 1;
        if let Some(key) = target {
            let view = &self.windows.detached[&key];
            let id = view.group.selected;
            let capture = view.capture;
            self.remember_terminal(id);
            self.focus_panel(id);
            if capture {
                self.mode = Mode::Terminal;
            }
        } else {
            let (id, mode) = self
                .windows
                .return_focus
                .remove(&self.active)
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

    pub(crate) fn create_group(&mut self, resource: ResourceId) {
        let id = self
            .panels
            .add_window("Terminal".into(), ViewState::new(resource, None));
        self.windows.detached.insert(
            id.get(),
            Detached {
                session: self.active,
                group: Group {
                    tree: Tree::Leaf(id),
                    area: Bounds::default(),
                    selected: id,
                    zoom: false,
                },
                capture: true,
            },
        );
        let plan = self.group_event(self.active, GroupEvent::Created(id.get()));
        let _ = self.change_group(plan.group, None, false);
    }

    pub(crate) fn focus_resource_group(&mut self, resource: ResourceId) -> bool {
        let Some((key, id)) = self.windows.detached.iter().find_map(|(&key, view)| {
            if view.session != self.active {
                return None;
            }
            self.panels.iter().find_map(|(id, panel)| {
                (panel.view.as_ref().is_some_and(|v| v.resource == resource)
                    && view.group.tree.contains(id))
                .then_some((key, id))
            })
        }) else {
            return false;
        };
        let plan = self.group_event(self.active, GroupEvent::Show(key));
        let _ = self.change_group(plan.group, None, false);
        if plan.group == Some(key) {
            self.focus_panel(id);
            self.mode = Mode::Terminal;
        }
        true
    }

    pub fn mount_group(&mut self, area: Bounds) -> Vec<(WindowId, Bounds)> {
        let Some(key) = self.windows.mounted else {
            return Vec::new();
        };
        self.windows
            .detached
            .get_mut(&key)
            .unwrap()
            .group
            .mount(area, &mut self.panels, "Terminal")
    }

    pub(super) fn remove_group_window(&mut self, id: WindowId) {
        let Some((&key, view)) = self
            .windows
            .detached
            .iter_mut()
            .find(|(_, v)| v.group.tree.contains(id))
        else {
            return;
        };
        let group = &mut view.group;
        let (target, edit) = if let Some(other) = group.tree.remove(id) {
            if matches!(group.tree, Tree::Leaf(_)) {
                group.zoom = false;
            }
            if group.selected != id {
                return;
            }
            group.selected = other;
            group.zoom = false;
            (Some(key), false)
        } else {
            let session = self.windows.detached.remove(&key).unwrap().session;
            let plan = self.group_event(session, GroupEvent::Removed(key));
            (plan.group, plan.edit)
        };
        if self.windows.mounted == Some(key) {
            self.restore_group(target);
            if edit && target.is_none() && self.active.is_some() {
                self.edit_prompt();
            }
        }
    }

    pub(super) fn retire_groups(&mut self, session: SessionId) {
        let _ = self.group_event(Some(session), GroupEvent::Forget);
        self.windows.return_focus.remove(&Some(session));
        let keys: Vec<_> = self
            .windows
            .detached
            .iter()
            .filter_map(|(&key, view)| (view.session == Some(session)).then_some(key))
            .collect();
        for key in keys {
            if self.windows.mounted == Some(key) {
                self.windows.mounted = None;
            }
            self.windows
                .detached
                .remove(&key)
                .unwrap()
                .group
                .retire(&mut self.panels);
        }
    }
}
