//! Processes live independently of their full-screen or split presentation.
use crate::{App, Bounds, Mode, ResourceId, WindowId};
use std::path::PathBuf;

/// A live, client-local terminal. Its process never enters the saved agent workspace.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalSpec {
    pub cwd: PathBuf,
    /// Empty launches the user's interactive shell.
    pub argv: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct LiveTerminal {
    pub resource: ResourceId,
    pub spec: TerminalSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSplit {
    pub target: WindowId,
    pub side_by_side: bool,
}

impl App {
    pub fn terminals(&self) -> &[LiveTerminal] {
        &self.terminals
    }

    pub fn terminal_revision(&self) -> u64 {
        self.terminal_revision
    }

    pub fn terminal(&self) -> Option<&TerminalSpec> {
        self.terminals
            .first()
            .filter(|_| self.terminal_fullscreen)
            .map(|t| &t.spec)
    }

    pub fn window_terminal(&self, id: WindowId) -> Option<&TerminalSpec> {
        let ResourceId::Terminal(key) = self.panels.window(id)?.resource else {
            return None;
        };
        self.terminals
            .iter()
            .find(|t| t.resource == ResourceId::Terminal(key))
            .map(|t| &t.spec)
    }

    pub fn terminal_visible(&self, spec: &TerminalSpec) -> bool {
        if let Some(fullscreen) = self.terminal() {
            return fullscreen == spec;
        }
        self.picker().is_none()
            && self
                .windows
                .visible
                .iter()
                .any(|&id| self.window_terminal(id) == Some(spec))
    }

    pub(crate) fn enter_terminal(&mut self, id: WindowId) {
        if !self.windows.visible.contains(&id) {
            return;
        }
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
        self.focus_panel(id);
        self.mode = Mode::Terminal;
    }

    /// Resolve the placement before spawning so a stale or undersized split
    /// never launches a command. A running PTY can have only one visible size.
    pub fn show_terminal(
        &mut self,
        spec: TerminalSpec,
        split: Option<TerminalSplit>,
    ) -> Result<Option<Bounds>, &'static str> {
        let existing = self.terminals.iter().position(|t| t.spec == spec);
        let resource = existing
            .map(|i| self.terminals[i].resource)
            .unwrap_or(ResourceId::Terminal(self.terminal_revision + 1));
        let bounds = if let Some(split) = split {
            if self.panel() != split.target || !self.windows.visible.contains(&split.target) {
                return Err("Focus a window to split");
            }
            let bounds = self.attach_terminal(split, resource)?;
            self.mode = Mode::Terminal;
            bounds
        } else {
            None
        };
        self.close_picker();
        self.terminal_revision += 1;
        if let Some(i) = existing {
            self.terminals.remove(i);
        }
        self.terminals.insert(0, LiveTerminal { resource, spec });
        self.terminal_fullscreen = split.is_none();
        Ok(bounds)
    }

    pub fn terminal_exited(&mut self, spec: &TerminalSpec) {
        let Some(index) = self.terminals.iter().position(|t| &t.spec == spec) else {
            return;
        };
        if index == 0 {
            self.terminal_fullscreen = false;
        }
        let terminal = self.terminals.remove(index);
        self.terminal_revision += 1;
        self.detach_terminal(terminal.resource);
    }
}
