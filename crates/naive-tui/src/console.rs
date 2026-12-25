//! The user's terminal, as seen by a client. It forwards input and prints the
//! bytes it receives. Everything else happens where the workspace runs.
use std::{
    io::{self, Write, stdout},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, EventStream, KeyCode, KeyModifiers,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
};
use futures_util::StreamExt;
use ratatui::layout::Size;

/// Restores the terminal when dropped.
pub struct Console {
    enhanced_keys: Arc<AtomicBool>,
}

pub struct Events {
    stream: EventStream,
    enhanced_keys: Arc<AtomicBool>,
    /// Whether this terminal sends unambiguous keys when asked to.
    distinguishes: bool,
}

impl Events {
    /// Return None when the terminal is gone.
    pub async fn next(&mut self) -> io::Result<Option<Event>> {
        let mut event = self.stream.next().await.transpose()?;
        if let Some(event) = &mut event {
            let enhanced = self.enhanced_keys.load(Relaxed);
            control_backslash(event, enhanced, &mut self.distinguishes);
        }
        Ok(event)
    }
}

/// Crossterm decodes the byte that terminals traditionally send for
/// Ctrl-backslash as Ctrl-4. Undo that unless this must be a real Ctrl-4.
fn control_backslash(event: &mut Event, enhanced: bool, distinguishes: &mut bool) {
    let Event::Key(key) = event else {
        return;
    };
    if key.modifiers != KeyModifiers::CONTROL {
        return;
    }
    if key.code == KeyCode::Char('\\') {
        *distinguishes = true;
    } else if key.code == KeyCode::Char('4') && !(enhanced && *distinguishes) {
        key.code = KeyCode::Char('\\');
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
        let enhanced_keys = Arc::new(AtomicBool::new(false));
        let console = Self {
            enhanced_keys: enhanced_keys.clone(),
        };
        ratatui::try_init()?;
        execute!(
            stdout(),
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
        let events = Events {
            stream: EventStream::new(),
            enhanced_keys,
            distinguishes: std::env::var_os("TMUX").is_none()
                && matches!(
                    std::env::var("TERM").as_deref(),
                    Ok("xterm-kitty" | "xterm-ghostty")
                ),
        };
        Ok((console, events))
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut out = stdout().lock();
        out.write_all(bytes)?;
        out.flush()
    }

    // Request unambiguous input only while a PTY has focus. Each child
    // negotiates its own keyboard protocol with Ghostty independently.
    pub fn terminal_keys(&mut self, active: bool) -> io::Result<()> {
        if self.enhanced_keys.load(Relaxed) != active {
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
            self.enhanced_keys.store(active, Relaxed);
        }
        Ok(())
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;

    #[test]
    fn control_4_is_only_real_where_the_terminal_tells_it_apart() {
        let mut distinguishes = false;
        let mut press = |ch, enhanced| {
            let mut event = Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
            control_backslash(&mut event, enhanced, &mut distinguishes);
            let Event::Key(key) = event else { panic!() };
            key.code
        };
        assert_eq!(press('4', true), KeyCode::Char('\\'));
        assert_eq!(press('\\', true), KeyCode::Char('\\'));
        assert_eq!(press('4', true), KeyCode::Char('4'));
        assert_eq!(press('4', false), KeyCode::Char('\\'));
        assert_eq!(press('5', false), KeyCode::Char('5'));
    }
}
