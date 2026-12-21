//! Ratatui frontend. Terminal events and cursor state stay inside this crate.
mod editor;
mod input;
mod terminal;
mod transcript;
pub use terminal::TerminalOutput;
mod view;

use std::{
    collections::HashMap,
    io::{self, stdout},
};
use tokio::sync::mpsc;

use crossterm::{
    cursor::Show,
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyCode, KeyEventKind, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
};
use futures_util::StreamExt;
use naive_client::{App, Command, PendingKeys, TerminalSpec};
use ratatui::DefaultTerminal;

use editor::{Edit, Editors};
use input::Hits;

#[derive(Clone, Copy, Debug)]
pub struct Appearance {
    /// Blend inactive foregrounds toward the outline color, from 0 to 1.
    pub inactive_dim: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { inactive_dim: 0.4 }
    }
}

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
            editors: Editors::default(),
            transcripts: transcript::Transcripts::default(),
            restore,
        })
    }

    pub fn open_terminal(
        &mut self,
        app: &mut App,
        spec: TerminalSpec,
        tx: mpsc::Sender<TerminalOutput>,
    ) {
        if !self.children.contains_key(&spec) {
            let result = self
                .terminal
                .size()
                .and_then(|size| terminal::Terminal::spawn(&spec, size, tx));
            match result {
                Ok(child) => {
                    self.children.insert(spec.clone(), child);
                }
                Err(e) => {
                    app.notify(format!("Could not open terminal · {e}"));
                    return;
                }
            }
        }
        self.pending.clear();
        app.show_terminal(spec);
    }

    pub fn terminal_output(&mut self, app: &mut App, output: TerminalOutput) -> bool {
        let spec = output.spec.as_ref();
        let active = app.terminal() == Some(spec);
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

    pub fn draw(&mut self, app: &App) -> io::Result<()> {
        if let Some(spec) = app.terminal()
            && let Some(child) = self.children.get_mut(spec)
        {
            self.restore.terminal_keys(true)?;
            self.terminal.draw(|frame| child.draw(frame, spec))?;
            return Ok(());
        }
        self.restore.terminal_keys(false)?;
        let editor = self.editors.visible(app);
        self.terminal.draw(|frame| {
            self.hits = view::render(frame, app, editor, &mut self.transcripts, self.appearance);
        })?;
        Ok(())
    }

    /// None requests a redraw for a local change (resize or cursor movement).
    pub async fn next_command(&mut self, app: &App) -> io::Result<Option<Command>> {
        if app.terminal().is_none()
            && let Some(command) = self.hits.recover_focus(app)
        {
            return Ok(Some(command));
        }
        loop {
            let Some(event) = self.events.next().await.transpose()? else {
                return Ok(Some(Command::Quit));
            };
            if matches!(event, Event::Resize(..)) {
                return Ok(None);
            }
            if app.picker().is_none()
                && matches!(&event, Event::Key(key) if key.code == KeyCode::F(12)
                && key.modifiers.is_empty() && key.kind != KeyEventKind::Release)
            {
                self.pending.clear();
                if let Some(child) = app.terminal().and_then(|spec| self.children.get_mut(spec)) {
                    child.reset_prefix();
                }
                return Ok(Some(Command::ToggleTerminal));
            }
            if let Some(spec) = app.terminal() {
                let Some(child) = self.children.get_mut(spec) else {
                    return Ok(Some(Command::ToggleTerminal));
                };
                match child.input(&event) {
                    terminal::Action::Hide => return Ok(Some(Command::ToggleTerminal)),
                    terminal::Action::Redraw => return Ok(None),
                    _ => continue,
                }
            }
            if let Some(cmd) = input::command(app, &self.hits, &mut self.pending, &event) {
                return Ok(Some(cmd));
            }
            match self.editors.edit(app, &event) {
                Some(Edit::Changed(cmd)) => return Ok(Some(cmd)),
                Some(Edit::Cursor) => return Ok(None),
                None => continue,
            }
        }
    }
}
