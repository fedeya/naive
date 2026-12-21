//! The user's terminal, as seen by a client. It forwards input and prints the
//! bytes it receives. Everything else happens where the workspace runs.
use std::io::{self, Write, stdout};

use crossterm::{
    cursor::Show,
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
};
use futures_util::StreamExt;
use ratatui::layout::Size;

/// Restores the terminal when dropped.
pub struct Console {
    enhanced_keys: bool,
}

pub struct Events(EventStream);

impl Events {
    /// Return None when the terminal is gone.
    pub async fn next(&mut self) -> io::Result<Option<Event>> {
        self.0.next().await.transpose()
    }
}

impl Console {
    pub fn size() -> io::Result<Size> {
        crossterm::terminal::size().map(Size::from)
    }

    pub fn open() -> io::Result<(Self, Events)> {
        // Build the guard first, so a partial setup is undone too.
        let console = Self {
            enhanced_keys: false,
        };
        ratatui::try_init()?;
        execute!(stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        Ok((console, Events(EventStream::new())))
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut out = stdout().lock();
        out.write_all(bytes)?;
        out.flush()
    }

    // Request unambiguous input only while a PTY has focus. Each child
    // negotiates its own keyboard protocol with Ghostty independently.
    pub fn terminal_keys(&mut self, active: bool) -> io::Result<()> {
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

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.terminal_keys(false);
        let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture, Show);
        ratatui::restore();
    }
}
