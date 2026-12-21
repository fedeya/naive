//! Ratatui frontend. Terminal events and cursor state stay inside this crate.
mod editor;
mod input;
mod list;
mod terminal;
mod transcript;
pub use terminal::TerminalOutput;
mod view;

use std::{
    collections::HashMap,
    io::{self, stdout},
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crossterm::{
    cursor::Show,
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyCode, KeyEventKind, KeyboardEnhancementFlags, MouseEventKind,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
};
use futures_util::StreamExt;
use naive_client::{
    App, Command, Direction, Mode, PendingKeys, ResourceId, TerminalSpec, TerminalSplit,
};
use ratatui::DefaultTerminal;

use editor::{Edit, Editors};
use input::Hits;

pub use naive_ui::Appearance;

#[derive(Default)]
struct RestoreTerminal {
    enhanced_keys: bool,
}

impl RestoreTerminal {
    // Request unambiguous input only while a PTY has focus. Each child
    // negotiates its own keyboard protocol with Ghostty independently.
    fn terminal_keys(&mut self, active: bool) -> io::Result<()> {
        if self.enhanced_keys != active {
            if active {
                execute!(
                    stdout(),
                    PushKeyboardEnhancementFlags(
                        KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    )
                )?;
            } else {
                execute!(stdout(), PopKeyboardEnhancementFlags)?;
            }
            self.enhanced_keys = active;
        }
        Ok(())
    }
}

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        let _ = self.terminal_keys(false);
        let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture, Show);
        ratatui::restore();
    }
}

pub struct Tui {
    pub appearance: Appearance,
    terminal: DefaultTerminal,
    events: EventStream,
    hits: Hits,
    children: HashMap<TerminalSpec, terminal::Terminal>,
    pending: PendingKeys,
    preview_at: Option<Instant>,
    editors: Editors,
    transcripts: transcript::Transcripts,
    restore: RestoreTerminal,
}

impl Tui {
    pub fn new() -> io::Result<Self> {
        let restore = RestoreTerminal::default();
        let terminal = ratatui::try_init()?;
        execute!(stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        Ok(Self {
            appearance: Appearance::default(),
            terminal,
            events: EventStream::new(),
            hits: Hits::default(),
            children: HashMap::new(),
            pending: PendingKeys::default(),
            preview_at: None,
            editors: Editors::default(),
            transcripts: transcript::Transcripts::default(),
            restore,
        })
    }

    pub fn open_terminal(
        &mut self,
        app: &mut App,
        spec: TerminalSpec,
        split: Option<TerminalSplit>,
        socket: Option<&std::path::Path>,
        tx: mpsc::Sender<TerminalOutput>,
    ) {
        let bounds = match app.show_terminal(spec.clone(), split) {
            Ok(bounds) => bounds,
            Err(message) => {
                app.notify(message.into());
                return;
            }
        };
        if !self.children.contains_key(&spec) {
            let ResourceId::Terminal(id) = app.terminals()[0].resource else {
                unreachable!()
            };
            let result = bounds
                .map_or_else(
                    || self.terminal.size(),
                    |area| Ok(ratatui::layout::Size::new(area.width, area.height)),
                )
                .and_then(|size| {
                    terminal::Terminal::spawn(&spec, size, tx, socket.map(|path| (path, id)))
                });
            match result {
                Ok(child) => {
                    self.children.insert(spec.clone(), child);
                }
                Err(e) => {
                    app.terminal_exited(&spec);
                    app.notify(format!("Could not open terminal · {e}"));
                    return;
                }
            }
        }
        self.cancel_prefix();
    }

    pub fn terminal_output(&mut self, app: &mut App, output: TerminalOutput) -> bool {
        let spec = output.spec.as_ref();
        let active = app.terminal_visible(spec);
        if output.bytes.is_empty() {
            self.children.remove(spec);
            app.terminal_exited(spec);
            if active {
                app.notify("Terminal closed".into());
            }
            return true;
        }
        if let Some(child) = self.children.get_mut(spec) {
            child.process(&output.bytes);
        }
        active
    }

    fn cancel_prefix(&mut self) {
        self.pending.clear();
        self.preview_at = None;
    }

    pub fn draw(
        &mut self,
        app: &mut App,
        workspace: &mut impl naive_ui::Workspace,
    ) -> io::Result<()> {
        if app.mode() != Mode::Normal || app.picker().is_some() || app.terminal().is_some() {
            self.cancel_prefix();
            self.hits.overlay = None;
        }
        if let Some(spec) = app.terminal()
            && let Some(child) = self.children.get_mut(spec)
        {
            self.restore.terminal_keys(true)?;
            self.terminal.draw(|frame| {
                child.draw(
                    frame,
                    frame.area(),
                    spec,
                    terminal::Presentation::Fullscreen,
                )
            })?;
            return Ok(());
        }
        self.terminal.draw(|frame| {
            self.hits = view::render(
                frame,
                app,
                &mut self.editors,
                &mut self.transcripts,
                self.appearance,
                workspace,
                &mut self.children,
            );
            if self.preview_at.is_none() && !self.pending.prefix().is_empty() {
                self.hits.overlay = view::key_preview(frame, app, workspace, self.pending.prefix());
            }
        })?;
        let captured = app.mode() == Mode::Terminal && app.picker().is_none();
        self.restore.terminal_keys(captured)?;
        for (spec, child) in &mut self.children {
            if !captured || app.window_terminal(app.panel()) != Some(spec) {
                child.reset_prefix();
            }
        }
        Ok(())
    }

    pub fn controls_window(&self, app: &App, source: u64) -> bool {
        self.hits.controls_window(app, source)
    }

    pub fn navigate(&self, app: &App, direction: Direction) -> Option<Command> {
        self.hits.navigate(app, direction)
    }

    /// None requests a redraw for a local change (resize or cursor movement).
    pub async fn next_command(&mut self, app: &App) -> io::Result<Option<Command>> {
        loop {
            // Keep the deadline across iterations of the host's select loop.
            // Streaming messages must neither postpone nor reveal a preview.
            if self.hits.overlay.is_some() && self.pending.prefix().is_empty() {
                return Ok(None);
            }
            let event = if let Some(deadline) = self.preview_at {
                tokio::select! {
                    biased;
                    event = self.events.next() => event,
                    _ = sleep_until(deadline) => {
                        self.preview_at = None;
                        return Ok(None);
                    }
                }
            } else {
                self.events.next().await
            };
            let Some(mut event) = event.transpose()? else {
                return Ok(Some(Command::Quit));
            };
            if matches!(event, Event::Resize(..)) {
                return Ok(None);
            }
            if app.picker().is_none()
                && matches!(&event, Event::Key(key) if key.code == KeyCode::F(12)
                && key.modifiers.is_empty() && key.kind != KeyEventKind::Release)
            {
                self.cancel_prefix();
                for child in self.children.values_mut() {
                    child.reset_prefix();
                }
                return Ok(Some(Command::ToggleTerminal));
            }
            // Dismiss a preview without activating a hidden control or PTY.
            if self.hits.over_overlay(&event) {
                if !matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Moved) {
                    self.cancel_prefix();
                    return Ok(None);
                }
                continue;
            }
            let target = if let Some(spec) = app.terminal() {
                Some((spec, Command::ToggleTerminal))
            } else {
                self.hits
                    .terminal_event(app, &mut event)
                    .and_then(|id| app.window_terminal(id))
                    .map(|spec| (spec, Command::Normal))
            };
            if let Some((spec, leave)) = target {
                self.cancel_prefix();
                let Some(child) = self.children.get_mut(spec) else {
                    return Ok(Some(leave));
                };
                match child.input(&event) {
                    terminal::Action::Hide => return Ok(Some(leave)),
                    terminal::Action::Redraw => return Ok(None),
                    _ => continue,
                }
            }
            let previous = self.pending.prefix().len();
            let cmd = input::command(app, &self.hits, &mut self.pending, &event);
            let current = self.pending.prefix().len();
            if current == 0 {
                self.preview_at = None;
            } else if previous == 0 && !self.appearance.key_preview_delay.is_zero() {
                self.preview_at = Some(Instant::now() + self.appearance.key_preview_delay);
            }
            if cmd.is_some() || (current != 0 && current != previous && self.preview_at.is_none()) {
                return Ok(cmd);
            }
            match self.editors.edit(app, &event) {
                Some(Edit::Changed(cmd)) => return Ok(Some(cmd)),
                Some(Edit::Cursor) => return Ok(None),
                None => continue,
            }
        }
    }
}
