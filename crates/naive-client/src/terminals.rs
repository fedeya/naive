//! Processes live independently of their full-screen or split presentation.
use crate::{App, Bounds, Mode, ResourceId, WindowId};
use std::{fmt, path::PathBuf, rc::Rc};

/// A live, client-local terminal. Its process never enters the saved agent workspace.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalSpec {
    pub cwd: PathBuf,
    /// Empty launches the user's interactive shell.
    pub argv: Vec<String>,
}

/// Asks the host for the name of the foreground program. Only the owner of the
/// PTY can answer, and the answer changes without any event.
#[derive(Clone)]
pub struct Foreground(Rc<dyn Fn() -> Option<String>>);

impl Foreground {
    pub fn new(read: impl Fn() -> Option<String> + 'static) -> Self {
        Self(Rc::new(read))
    }
}

impl fmt::Debug for Foreground {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Foreground").field(&(self.0)()).finish()
    }
}

#[derive(Clone, Debug)]
pub struct LiveTerminal {
    pub resource: ResourceId,
    pub spec: TerminalSpec,
    foreground: Option<Foreground>,
}

impl LiveTerminal {
    /// The program running in the terminal right now, if the host can tell.
    pub fn process(&self) -> Option<String> {
        (self.foreground.as_ref()?.0)()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalScroll {
    /// Negative values move toward older output.
    Rows(i32),
    Top,
    Bottom,
}

/// Something a program wants the user to notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalAlert {
    Bell,
    Notification { title: String, body: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalEvent {
    pub terminal: ResourceId,
    pub visible: bool,
    /// The program has the keyboard in an active window.
    pub focused: bool,
    pub alert: TerminalAlert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSplit {
    pub target: WindowId,
    pub side_by_side: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalPlacement {
    Fullscreen,
    Split(TerminalSplit),
    NewSplit(TerminalSplit),
    Window,
    /// A new window requested by the session entry callback.
    Startup,
    Resume(ResourceId, Option<TerminalSplit>),
}

impl TerminalPlacement {
    pub(crate) fn fresh(self) -> bool {
        matches!(self, Self::Window | Self::Startup | Self::NewSplit(_))
    }
}

impl App {
    pub fn terminals(&self) -> &[LiveTerminal] {
        &self.terminals
    }

    pub fn terminal_revision(&self) -> u64 {
        self.terminal_revision
    }

    pub fn terminal(&self) -> Option<&LiveTerminal> {
        self.terminals.first().filter(|_| self.terminal_fullscreen)
    }

    /// The full-screen terminal, or the one in the focused window.
    pub fn focused_terminal(&self) -> Option<&LiveTerminal> {
        self.terminal()
            .or_else(|| self.window_terminal(self.panels.owner(self.panel())))
    }

    pub fn set_foreground(&mut self, resource: ResourceId, foreground: Foreground) {
        if let Some(live) = self.terminals.iter_mut().find(|t| t.resource == resource) {
            live.foreground = Some(foreground);
        }
    }

    pub fn window_terminal(&self, id: WindowId) -> Option<&LiveTerminal> {
        let ResourceId::Terminal(key) = self.panels.window(id)?.resource else {
            return None;
        };
        self.terminals
            .iter()
            .find(|t| t.resource == ResourceId::Terminal(key))
    }

    pub fn terminal_visible(&self, resource: ResourceId) -> bool {
        if let Some(fullscreen) = self.terminal() {
            return fullscreen.resource == resource;
        }
        self.windows.visible.iter().any(|&id| {
            self.panels
                .window(id)
                .is_some_and(|v| v.resource == resource)
        })
    }

    pub(crate) fn enter_terminal(&mut self, id: WindowId) {
        if self.windows.visible.contains(&id) && self.window_terminal(id).is_some() {
            self.remember_terminal(id);
            self.focus_panel(id);
            self.mode = Mode::Terminal;
        }
    }

    pub(crate) fn remember_terminal(&mut self, id: WindowId) {
        let Some(view) = self.panels.window(id) else {
            return;
        };
        let Some(index) = self
            .terminals
            .iter()
            .position(|t| t.resource == view.resource)
        else {
            return;
        };
        if index > 0 {
            self.terminals[..=index].rotate_right(1);
            self.terminal_revision += 1;
        }
    }

    /// Turn the legacy full-screen overlay into a group before adding a sibling.
    /// The existing process keeps its identity and remains one switch away.
    pub fn promote_fullscreen(
        &mut self,
        placement: TerminalPlacement,
        area: Bounds,
    ) -> TerminalPlacement {
        let Some(resource) = self
            .terminal()
            .map(|term| term.resource)
            .filter(|_| placement.fresh())
        else {
            return placement;
        };
        let key = self
            .resume_window(resource)
            .unwrap_or_else(|| self.open_terminal_window(resource, false));
        self.terminal_fullscreen = false;
        if let TerminalPlacement::NewSplit(mut split) = placement {
            let windows = self
                .mount_group(resource, key, "Terminal".into(), None, area)
                .unwrap()
                .windows;
            self.reconcile_focus(windows.into_iter().map(|(id, _)| id));
            split.target = self.panel();
            return TerminalPlacement::NewSplit(split);
        }
        placement
    }

    /// Resolve the placement before spawning so a stale or undersized split
    /// never launches a command. A running PTY can have only one visible size.
    pub fn show_terminal(
        &mut self,
        spec: TerminalSpec,
        placement: TerminalPlacement,
    ) -> Result<Option<Bounds>, &'static str> {
        use TerminalPlacement::*;
        let existing = match placement {
            Resume(id, _) => Some(
                self.terminals
                    .iter()
                    .position(|t| t.resource == id)
                    .ok_or("Terminal has exited")?,
            ),
            Window | Startup | NewSplit(_) => None,
            _ => self.terminals.iter().position(|t| t.spec == spec),
        };
        let resource = existing
            .map(|i| self.terminals[i].resource)
            .unwrap_or(ResourceId::Terminal(self.terminal_revision + 1));
        let split = match placement {
            Split(split) | NewSplit(split) => Some(split),
            Resume(_, split) => split,
            _ => None,
        };
        let mut fullscreen = false;
        let bounds = if let Some(split) = split {
            if (self.panels.owner(self.panel()) != split.target
                && !(placement.fresh()
                    && self.panels.transcript() == split.target
                    && self.panels.window(self.panel()).is_none()))
                || !self.windows.visible.contains(&split.target)
            {
                return Err("Focus a window to split");
            }
            let bounds = self.attach_terminal(split, resource)?;
            self.mode = Mode::Terminal;
            bounds
        } else if matches!(placement, Window | Startup) {
            self.open_terminal_window(resource, placement == Startup);
            None
        } else {
            fullscreen = self.resume_window(resource).is_none();
            None
        };
        self.close_float();
        self.terminal_revision += 1;
        let foreground = existing.and_then(|i| self.terminals.remove(i).foreground);
        self.terminals.insert(
            0,
            LiveTerminal {
                resource,
                spec,
                foreground,
            },
        );
        self.terminal_fullscreen = fullscreen;
        Ok(bounds)
    }

    pub fn terminal_exited(&mut self, resource: ResourceId) {
        let Some(index) = self.terminals.iter().position(|t| t.resource == resource) else {
            return;
        };
        if index == 0 {
            self.terminal_fullscreen = false;
        }
        let terminal = self.terminals.remove(index);
        self.terminal_revision += 1;
        self.detach_resource(terminal.resource);
    }
}
