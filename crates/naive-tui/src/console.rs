//! The user's terminal, as seen by a client. It forwards input and prints the
//! bytes it receives. Everything else happens where the workspace runs.
use std::io::{self, Write, stdout};

use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, EventStream, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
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
    /// Read capabilities on the attaching machine, never from the daemon's environment.
    pub fn kitty_cell() -> Option<(u16, u16)> {
        use std::env::{var, var_os};
        let enabled = match var("NAIVE_GRAPHICS").as_deref() {
            Ok("kitty") => true,
            Ok("text") => false,
            _ => {
                var_os("TMUX").is_none()
                    && var_os("STY").is_none()
                    && (matches!(var("TERM").as_deref(), Ok("xterm-kitty" | "xterm-ghostty"))
                        || matches!(var("TERM_PROGRAM").as_deref(), Ok("ghostty" | "WezTerm")))
            }
        };
        if !enabled {
            return None;
        }
        if let Ok(size) = crossterm::terminal::window_size() {
            let w = size.width.checked_div(size.columns).unwrap_or(0);
            let h = size.height.checked_div(size.rows).unwrap_or(0);
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
        Some((1, 2))
    }

    pub fn size() -> io::Result<Size> {
        crossterm::terminal::size().map(Size::from)
    }

    pub fn open() -> io::Result<(Self, Events)> {
        // Build the guard first, so a partial setup is undone too.
        let console = Self {
            enhanced_keys: false,
        };
        ratatui::try_init()?;
        execute!(
            stdout(),
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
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

/// Ask a terminal to replace its clipboard (OSC 52). It cannot report whether it did.
pub fn copy(text: &str) -> Vec<u8> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    format!("\x1b]52;c;{}\x07", STANDARD.encode(text)).into_bytes()
}

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.terminal_keys(false);
        let _ = execute!(
            stdout(),
            DisableFocusChange,
            DisableBracketedPaste,
            DisableMouseCapture,
            SetCursorStyle::DefaultUserShape,
            Show
        );
        ratatui::restore();
    }
}
