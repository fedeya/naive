//! Processes live independently of their windows.
use crate::{App, Bounds, Mode, ResourceId, WindowId};
use std::{fmt, path::PathBuf, rc::Rc};

/// A live, client-local terminal. Its process never enters the saved agent workspace.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalSpec {
    pub host: Option<String>,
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

#[derive(Clone)]
struct ScreenText(Rc<dyn Fn() -> Option<String>>);

impl fmt::Debug for ScreenText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ScreenText")
    }
}

#[derive(Clone, Debug)]
pub struct LiveTerminal {
    pub resource: ResourceId,
    pub spec: TerminalSpec,
    foreground: Option<Foreground>,
    screen: Option<ScreenText>,
}

impl LiveTerminal {
    pub fn text(&self) -> Option<String> {
        (self.screen.as_ref()?.0)()
    }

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

pub use naive_core::TerminalAlert;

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
    /// Focus a matching view, or open a window for the process.
    Reuse,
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
    pub fn register_terminal(&mut self, id: u64, spec: TerminalSpec) {
        let resource = ResourceId::Terminal(id);
        if self.terminals.iter().all(|t| t.resource != resource) {
            self.terminals.push(LiveTerminal {
                resource,
                spec,
                foreground: None,
                screen: None,
            });
            self.terminal_revision = self.terminal_revision.max(id) + 1;
        }
    }
    pub fn terminals(&self) -> &[LiveTerminal] {
        &self.terminals
    }

    pub fn terminal_revision(&self) -> u64 {
        self.terminal_revision
    }

    pub fn focused_terminal(&self) -> Option<&LiveTerminal> {
        self.window_terminal(self.panels.owner(self.panel()))
    }

    pub fn set_terminal_text(
        &mut self,
        resource: ResourceId,
        read: impl Fn() -> Option<String> + 'static,
    ) {
        if let Some(live) = self.terminals.iter_mut().find(|t| t.resource == resource) {
            live.screen = Some(ScreenText(Rc::new(read)));
        }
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
        self.view.windows.visible.iter().any(|&id| {
            self.panels
                .window(id)
                .is_some_and(|v| v.resource == resource)
        })
    }

    pub(crate) fn enter_terminal(&mut self, id: WindowId) {
        if self.view.windows.visible.contains(&id) && self.window_terminal(id).is_some() {
            self.remember_terminal(id);
            self.focus_panel(id);
            self.view.mode = Mode::Terminal;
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

    /// Resolve the placement before spawning so a stale or undersized split
    /// never launches a command. A running PTY can have only one visible size.
    pub fn show_terminal(
        &mut self,
        spec: TerminalSpec,
        placement: TerminalPlacement,
    ) -> Result<Option<Bounds>, &'static str> {
        self.place_terminal(spec, placement, None)
    }

    pub fn show_new_terminal(
        &mut self,
        id: u64,
        spec: TerminalSpec,
        placement: TerminalPlacement,
    ) -> Result<Option<Bounds>, &'static str> {
        self.place_terminal(spec, placement, Some(id))
    }

    pub fn check_terminal_placement(
        &self,
        placement: TerminalPlacement,
    ) -> Result<(), &'static str> {
        if let TerminalPlacement::Split(split) | TerminalPlacement::NewSplit(split) = placement {
            self.check_terminal_target(split, placement)?;
            self.terminal_slot(split)?;
        }
        Ok(())
    }

    fn check_terminal_target(
        &self,
        split: TerminalSplit,
        placement: TerminalPlacement,
    ) -> Result<(), &'static str> {
        if (self.panels.owner(self.panel()) != split.target
            && !(placement.fresh()
                && self.panels.transcript() == split.target
                && self.panels.window(self.panel()).is_none()))
            || !self.view.windows.visible.contains(&split.target)
        {
            return Err("Focus a window to split");
        }
        Ok(())
    }

    fn terminal_slot(&self, split: TerminalSplit) -> Result<(&str, Bounds), &'static str> {
        let (key, area) = self
            .terminal_target(split.target)
            .ok_or("Focus a window first")?;
        if !self
            .handles_split
            .as_ref()
            .is_some_and(|handler| handler(key, None))
        {
            return Err("Layout does not accept terminal splits");
        }
        let (width, height) = if split.side_by_side { (25, 4) } else { (12, 9) };
        if area.width < width || area.height < height {
            return Err("Not enough space to split this window");
        }
        let length = if split.side_by_side {
            area.width
        } else {
            area.height
        };
        Ok((key, area.split(split.side_by_side, (length - 1) / 2)[2]))
    }

    fn split_terminal(
        &mut self,
        split: TerminalSplit,
        resource: ResourceId,
    ) -> Result<Option<Bounds>, &'static str> {
        let (target, _) = self
            .terminal_target(split.target)
            .ok_or("Focus a window first")?;
        let mut views = self.window_leaves();
        views.retain(|view| {
            self.panels
                .window(view.id)
                .is_some_and(|v| v.resource == resource)
        });
        if let Some(view) = views.iter().find(|view| view.visible) {
            self.focus_panel(view.id);
            return Ok(None);
        }
        if let Some(handler) = &self.handles_split
            && let Some(view) = views.iter().find(|view| handler(target, Some(view.group)))
        {
            self.resume_leaf(view.id, view.group.to_owned());
            return Ok(None);
        }
        let (key, bounds) = self.terminal_slot(split)?;
        let id = self.open_group(resource, false, Some((key.to_owned(), split.side_by_side)));
        self.focus_panel(id);
        Ok(Some(bounds))
    }

    fn place_terminal(
        &mut self,
        spec: TerminalSpec,
        placement: TerminalPlacement,
        assigned: Option<u64>,
    ) -> Result<Option<Bounds>, &'static str> {
        use TerminalPlacement::*;
        let existing = match placement {
            _ if assigned.is_some() => None,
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
            .unwrap_or_else(|| {
                ResourceId::Terminal(assigned.unwrap_or(self.terminal_revision + 1))
            });
        let split = match placement {
            Split(split) | NewSplit(split) => Some(split),
            Resume(_, split) => split,
            _ => None,
        };
        let bounds = if let Some(split) = split {
            self.check_terminal_target(split, placement)?;
            let bounds = self.split_terminal(split, resource)?;
            self.view.mode = Mode::Terminal;
            bounds
        } else {
            if existing.is_none() || !self.resume_window(resource) {
                self.open_group(resource, placement == Startup, None);
            }
            None
        };
        self.close_float();
        self.terminal_revision += 1;
        let live = existing
            .map(|i| self.terminals.remove(i))
            .unwrap_or(LiveTerminal {
                resource,
                spec,
                foreground: None,
                screen: None,
            });
        self.terminals.insert(0, live);
        Ok(bounds)
    }

    pub fn terminal_exited(&mut self, resource: ResourceId) {
        let Some(index) = self.terminals.iter().position(|t| t.resource == resource) else {
            return;
        };
        let terminal = self.terminals.remove(index);
        self.terminal_revision += 1;
        self.detach_resource(terminal.resource);
    }
}
