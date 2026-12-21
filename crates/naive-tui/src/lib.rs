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
        self.pending.clear();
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

    pub fn draw(
        &mut self,
        app: &mut App,
        workspace: &mut impl naive_ui::Workspace,
    ) -> io::Result<()> {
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
            let Some(mut event) = self.events.next().await.transpose()? else {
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
                for child in self.children.values_mut() {
                    child.reset_prefix();
                }
                return Ok(Some(Command::ToggleTerminal));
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
                self.pending.clear();
                let Some(child) = self.children.get_mut(spec) else {
                    return Ok(Some(leave));
                };
                match child.input(&event) {
                    terminal::Action::Hide => return Ok(Some(leave)),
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
