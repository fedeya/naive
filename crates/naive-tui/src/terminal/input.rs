use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers as Mods, MouseButton, MouseEvent,
    MouseEventKind,
};
use ghostty_vt::{
    Terminal,
    error::Result,
    key, mouse, paste,
    screen::Screen,
    terminal::{Mode, ScrollViewport},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Ignore,
    Write(Vec<u8>),
    Redraw,
    Hide,
}

pub(super) struct Input {
    keys: key::Encoder,
    mouse: mouse::Encoder,
    prefix: Option<KeyEvent>,
}

impl Input {
    pub fn new() -> Result<Self> {
        Ok(Self {
            keys: key::Encoder::new()?,
            mouse: mouse::Encoder::new()?,
            prefix: None,
        })
    }

    pub fn reset_prefix(&mut self) {
        self.prefix = None;
    }

    pub fn handle(&mut self, term: &mut Terminal, event: &Event) -> Result<Action> {
        if let Event::Mouse(mouse) = event {
            return self.mouse_event(term, mouse);
        }
        let mut bytes = Vec::with_capacity(32);
        self.keys
            .set_options_from_terminal(term)
            .set_macos_option_as_alt(key::OptionAsAlt::True);
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                // Crossterm decodes a legacy Ctrl-backslash (0x1c) as Ctrl-4.
                if let Some(prefix) = self.prefix.take() {
                    if k.code == KeyCode::Char('n') && k.modifiers == Mods::CONTROL {
                        return Ok(Action::Hide);
                    }
                    self.encode_key(&prefix, &mut bytes)?;
                } else if matches!(k.code, KeyCode::Char('\\' | '4'))
                    && k.modifiers == Mods::CONTROL
                {
                    self.prefix = Some(*k);
                    return Ok(Action::Ignore);
                }
                self.encode_key(k, &mut bytes)?;
            }
            Event::Paste(text) => {
                if let Some(prefix) = self.prefix.take() {
                    self.encode_key(&prefix, &mut bytes)?;
                }
                let start = bytes.len();
                bytes.resize(start + text.len() + 12, 0);
                let len = paste::encode(
                    &mut text.as_bytes().to_vec(),
                    term.mode(Mode::BRACKETED_PASTE)?,
                    &mut bytes[start..],
                )?;
                bytes.truncate(start + len);
            }
            _ => return Ok(Action::Ignore),
        }
        if bytes.is_empty() {
            return Ok(Action::Ignore);
        }
        term.scroll_viewport(ScrollViewport::Bottom);
        Ok(Action::Write(bytes))
    }

    fn encode_key(&mut self, k: &KeyEvent, bytes: &mut Vec<u8>) -> Result<()> {
        use KeyCode::*;
        use key::Key;
        let mut event = key::Event::new()?;
        let mut mods = modifiers(k.modifiers);
        let physical = match k.code {
            Char(ch) => {
                let base = ch.to_ascii_lowercase();
                event.set_unshifted_codepoint(base).set_utf8(Some(ch));
                if mods.contains(key::Mods::SHIFT) {
                    event.set_consumed_mods(key::Mods::SHIFT);
                }
                match base {
                    'a'..='z' => Key::try_from(Key::A as i32 + (base as i32 - 'a' as i32))
                        .unwrap_or(Key::Unidentified),
                    '0'..='9' => Key::try_from(Key::Digit0 as i32 + (base as i32 - '0' as i32))
                        .unwrap_or(Key::Unidentified),
                    ' ' => Key::Space,
                    '\\' => Key::Backslash,
                    '[' => Key::BracketLeft,
                    ']' => Key::BracketRight,
                    '-' => Key::Minus,
                    '=' => Key::Equal,
                    ';' => Key::Semicolon,
                    '\'' => Key::Quote,
                    ',' => Key::Comma,
                    '.' => Key::Period,
                    '/' => Key::Slash,
                    '`' => Key::Backquote,
                    _ => Key::Unidentified,
                }
            }
            Null => {
                mods.insert(key::Mods::CTRL);
                Key::Space
            }
            BackTab => {
                mods.insert(key::Mods::SHIFT);
                Key::Tab
            }
            Tab => Key::Tab,
            Enter => Key::Enter,
            Backspace => Key::Backspace,
            Esc => Key::Escape,
            Left => Key::ArrowLeft,
            Right => Key::ArrowRight,
            Up => Key::ArrowUp,
            Down => Key::ArrowDown,
            Home => Key::Home,
            End => Key::End,
            PageUp => Key::PageUp,
            PageDown => Key::PageDown,
            Insert => Key::Insert,
            Delete => Key::Delete,
            F(n @ 1..=25) => {
                Key::try_from(Key::F1 as i32 + i32::from(n) - 1).unwrap_or(Key::Unidentified)
            }
            _ => return Ok(()),
        };
        let action = if k.kind == KeyEventKind::Repeat {
            key::Action::Repeat
        } else {
            key::Action::Press
        };
        event.set_action(action).set_key(physical).set_mods(mods);
        self.keys.encode_to_vec(&event, bytes)
    }

    fn wheel_keys(&mut self, term: &Terminal, wheel: MouseEventKind) -> Result<Action> {
        if !term.mode(Mode::ALT_SCROLL)? {
            return Ok(Action::Ignore);
        }
        let code = if wheel == MouseEventKind::ScrollUp {
            KeyCode::Up
        } else {
            KeyCode::Down
        };
        self.keys.set_options_from_terminal(term);
        let mut bytes = Vec::new();
        for _ in 0..crate::input::WHEEL {
            self.encode_key(&KeyEvent::new(code, Mods::NONE), &mut bytes)?;
        }
        Ok(Action::Write(bytes))
    }

    fn mouse_event(&mut self, term: &mut Terminal, m: &MouseEvent) -> Result<Action> {
        use MouseEventKind::*;
        use mouse::{Action as Motion, Button};
        let rows = term.rows()?;
        // The bar below a full-screen program. A drag that ends there still
        // belongs to the program.
        if m.row >= rows && !matches!(m.kind, Drag(_) | Up(_)) {
            if matches!(m.kind, Down(MouseButton::Left)) {
                self.reset_prefix();
                return Ok(Action::Hide);
            }
            return Ok(Action::Ignore);
        }
        if !term.is_mouse_tracking()? {
            let delta = match m.kind {
                ScrollUp => -3,
                ScrollDown => 3,
                _ => return Ok(Action::Ignore),
            };
            // Full-screen programs have no history. Like other terminals, turn
            // the wheel into arrow keys for those that do not use the mouse.
            if term.active_screen()? == Screen::Alternate {
                return self.wheel_keys(term, m.kind);
            }
            term.scroll_viewport(ScrollViewport::Delta(delta));
            return Ok(Action::Redraw);
        }
        let button = |b| match b {
            MouseButton::Left => Button::Left,
            MouseButton::Middle => Button::Middle,
            MouseButton::Right => Button::Right,
        };
        let (action, button) = match m.kind {
            Down(b) => (Motion::Press, Some(button(b))),
            Up(b) => (Motion::Release, Some(button(b))),
            Drag(b) => (Motion::Motion, Some(button(b))),
            Moved => (Motion::Motion, None),
            ScrollUp => (Motion::Press, Some(Button::Four)),
            ScrollDown => (Motion::Press, Some(Button::Five)),
            ScrollLeft => (Motion::Press, Some(Button::Six)),
            ScrollRight => (Motion::Press, Some(Button::Seven)),
        };
        let mut event = mouse::Event::new()?;
        event
            .set_action(action)
            .set_button(button)
            .set_mods(modifiers(m.modifiers))
            .set_position(mouse::Position {
                x: m.column.into(),
                y: m.row.min(rows.saturating_sub(1)).into(),
            });
        let mut bytes = Vec::with_capacity(32);
        // Crossterm reports cell coordinates. Use one unit per cell throughout.
        self.mouse
            .set_options_from_terminal(term)
            .set_size(mouse::EncoderSize {
                screen_width: term.cols()?.into(),
                screen_height: rows.into(),
                cell_width: 1,
                cell_height: 1,
                padding_left: 0,
                padding_right: 0,
                padding_top: 0,
                padding_bottom: 0,
            })
            .set_any_button_pressed(matches!(m.kind, Down(_) | Drag(_)))
            .encode_to_vec(&event, &mut bytes)?;
        Ok(if bytes.is_empty() {
            Action::Ignore
        } else {
            Action::Write(bytes)
        })
    }
}

fn modifiers(mods: Mods) -> key::Mods {
    let mut flags = key::Mods::empty();
    flags.set(key::Mods::SHIFT, mods.contains(Mods::SHIFT));
    flags.set(key::Mods::ALT, mods.contains(Mods::ALT));
    flags.set(key::Mods::CTRL, mods.contains(Mods::CONTROL));
    flags.set(key::Mods::SUPER, mods.contains(Mods::SUPER));
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_owns_leader_escape_and_control_keys_except_the_escape_chord() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut input = Input::new().unwrap();
        let mut press = |code, modifiers| {
            input
                .handle(&mut term, &Event::Key(KeyEvent::new(code, modifiers)))
                .unwrap()
        };
        assert_eq!(
            press(KeyCode::Char(' '), Mods::NONE),
            Action::Write(vec![32])
        );
        assert_eq!(press(KeyCode::Esc, Mods::NONE), Action::Write(vec![27]));
        for ch in ['c', 'h', 'j', 'k', 'l'] {
            assert_eq!(
                press(KeyCode::Char(ch), Mods::CONTROL),
                Action::Write(vec![ch as u8 & 31])
            );
        }
        for ch in ['4', '\\'] {
            assert_eq!(press(KeyCode::Char(ch), Mods::CONTROL), Action::Ignore);
            assert_eq!(press(KeyCode::Char('n'), Mods::CONTROL), Action::Hide);
        }
        assert_eq!(press(KeyCode::Char('4'), Mods::CONTROL), Action::Ignore);
        assert_eq!(
            press(KeyCode::Char('5'), Mods::CONTROL),
            Action::Write(vec![28, 29])
        );
    }

    #[test]
    fn child_modes_control_paste_cursor_keys_and_mouse_coordinates() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut input = Input::new().unwrap();
        term.vt_write(b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[?1006h");
        let mut send = |event| input.handle(&mut term, &event).unwrap();
        assert_eq!(
            send(Event::Paste("a\nb".into())),
            Action::Write(b"\x1b[200~a\nb\x1b[201~".to_vec())
        );
        assert_eq!(
            send(Event::Key(KeyCode::Up.into())),
            Action::Write(b"\x1bOA".to_vec())
        );
        let mouse = |row, kind| {
            Event::Mouse(MouseEvent {
                row,
                column: 3,
                kind,
                modifiers: Mods::NONE,
            })
        };
        use MouseEventKind::*;
        let left = MouseButton::Left;
        for (kind, row, encoded) in [
            (Down(left), 2, "\x1b[<0;4;3M"),
            (Drag(left), 3, "\x1b[<32;4;4M"),
            (Up(left), 3, "\x1b[<0;4;4m"),
            (ScrollUp, 3, "\x1b[<64;4;4M"),
            (ScrollDown, 3, "\x1b[<65;4;4M"),
        ] {
            assert_eq!(
                send(mouse(row, kind)),
                Action::Write(encoded.as_bytes().to_vec()),
                "{kind:?}"
            );
        }
        // A drag that ends on the bar still reaches the program.
        assert_eq!(
            send(mouse(24, Up(left))),
            Action::Write(b"\x1b[<0;4;24m".to_vec())
        );
        assert_eq!(send(mouse(24, Down(left))), Action::Hide);
    }

    #[test]
    fn the_wheel_moves_through_full_screen_programs_without_mouse_support() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut input = Input::new().unwrap();
        let mut wheel = |modes: &str, kind| {
            term.vt_write(modes.as_bytes());
            let event = Event::Mouse(MouseEvent {
                row: 2,
                column: 4,
                kind,
                modifiers: Mods::NONE,
            });
            input.handle(&mut term, &event).unwrap()
        };
        use MouseEventKind::{ScrollDown, ScrollLeft, ScrollUp};
        let keys = |key: &str| Action::Write(key.repeat(3).into_bytes());
        assert_eq!(wheel("", ScrollUp), Action::Redraw);
        assert_eq!(wheel("\x1b[?1049h", ScrollUp), keys("\x1b[A"));
        assert_eq!(wheel("", ScrollDown), keys("\x1b[B"));
        assert_eq!(wheel("", ScrollLeft), Action::Ignore);
        assert_eq!(wheel("\x1b[?1h", ScrollDown), keys("\x1bOB"));
        assert_eq!(wheel("\x1b[?1007l", ScrollDown), Action::Ignore);
    }

    #[test]
    fn kitty_keyboard_modes_are_local_to_the_child() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut input = Input::new().unwrap();
        let enter = Event::Key(KeyEvent::new(KeyCode::Enter, Mods::SHIFT));
        let legacy = input.handle(&mut term, &enter).unwrap();
        term.vt_write(b"\x1b[>1u");
        assert_eq!(
            input.handle(&mut term, &enter).unwrap(),
            Action::Write(b"\x1b[13;2u".to_vec())
        );
        for (code, mods, expected) in [
            (KeyCode::Esc, Mods::NONE, "\x1b[27u"),
            (KeyCode::Char('i'), Mods::CONTROL, "\x1b[105;5u"),
            (KeyCode::Char('G'), Mods::SHIFT, "G"),
            (KeyCode::Char(':'), Mods::NONE, ":"),
            (KeyCode::Char('ñ'), Mods::NONE, "ñ"),
        ] {
            let event = Event::Key(KeyEvent::new(code, mods));
            assert_eq!(
                input.handle(&mut term, &event).unwrap(),
                Action::Write(expected.as_bytes().to_vec()),
                "{code:?}"
            );
        }
        term.vt_write(b"\x1b[<u");
        assert_eq!(input.handle(&mut term, &enter).unwrap(), legacy);
    }

    #[test]
    fn scrollback_returns_to_live_output_on_typing() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut input = Input::new().unwrap();
        term.vt_write(&b"line\r\n".repeat(50));
        let wheel = Event::Mouse(MouseEvent {
            row: 2,
            column: 4,
            kind: MouseEventKind::ScrollUp,
            modifiers: Mods::NONE,
        });
        assert_eq!(input.handle(&mut term, &wheel).unwrap(), Action::Redraw);
        assert!(!term.is_viewport_active().unwrap());
        let letter = Event::Key(KeyCode::Char('a').into());
        assert_eq!(
            input.handle(&mut term, &letter).unwrap(),
            Action::Write(vec![b'a'])
        );
        assert!(term.is_viewport_active().unwrap());
    }
}
