//! Thin TUI adapter translating crossterm events and ratatui frames to `naive_ui::vim::buffer::Vim`.
use std::ops::{Deref, DerefMut};

use super::Edit;
use crate::{input::Hits, palette::Palette};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use naive_client::{App, Command, Float, FloatAction, InputBuffer, Mode};
use naive_ui::{Conceal, vim::buffer};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
};

#[derive(Default)]
pub struct Vim {
    inner: buffer::Vim,
}

impl Deref for Vim {
    type Target = buffer::Vim;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for Vim {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

fn translate_event(event: &Event) -> Option<buffer::Input> {
    use KeyCode::*;
    use buffer::{Input, Key};
    match event {
        Event::Paste(text) => Some(Input::Paste(text.clone())),
        Event::Mouse(_) | Event::FocusLost => Some(Input::Cancel),
        Event::Key(k) if k.kind != KeyEventKind::Release => {
            let ctrl = k.modifiers == KeyModifiers::CONTROL;
            let key = match k.code {
                Esc => Key::Esc,
                Tab if k.modifiers.is_empty() => Key::Tab,
                Enter
                    if k.modifiers
                        .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                {
                    Key::LineBreak
                }
                Enter => Key::Enter,
                Left => Key::Left,
                Right => Key::Right,
                Up => Key::Up,
                Down => Key::Down,
                Home => Key::Home,
                End => Key::End,
                Backspace => Key::Backspace,
                Delete => Key::Delete,
                Char(c) if ctrl => Key::Ctrl(c),
                Char(c) if (k.modifiers - KeyModifiers::SHIFT).is_empty() => Key::Char(c),
                _ => Key::Other,
            };
            Some(Input::Key(key))
        }
        _ => None,
    }
}

pub(super) fn plain_event(event: &Event) -> Option<buffer::Input> {
    use buffer::Key;
    if let Event::Key(k) = event
        && k.kind != KeyEventKind::Release
    {
        let key =
            match (k.code, k.modifiers) {
                (KeyCode::Left, KeyModifiers::CONTROL)
                | (KeyCode::Char('b'), KeyModifiers::META) => Key::PrevWord,
                (KeyCode::Right, KeyModifiers::CONTROL)
                | (KeyCode::Char('f'), KeyModifiers::META) => Key::NextWord,
                (KeyCode::Delete, KeyModifiers::CONTROL) => Key::DeleteNextWord,
                (KeyCode::Char(c), mods) if mods == KeyModifiers::CONTROL | KeyModifiers::ALT => {
                    Key::Char(c)
                }
                (KeyCode::Backspace, KeyModifiers::ALT | KeyModifiers::META)
                | (KeyCode::Char('d'), KeyModifiers::META) => Key::Ctrl('w'),
                _ => return translate_event(event),
            };
        return Some(buffer::Input::Key(key));
    }
    translate_event(event)
}

impl Vim {
    fn leave_insert(app: &mut App) -> Edit {
        let panel = app.panel();
        if panel == app.panels.prompt()
            || app.panels.window(app.panels.owner(panel)).is_some_and(|w| {
                matches!(
                    w.resource,
                    naive_client::ResourceId::Plugin(..) | naive_client::ResourceId::Terminal(_)
                )
            })
        {
            return Edit::Changed(Command::Normal);
        }
        app.dispatch(Command::Normal);
        Edit::Changed(Command::FocusPanel(panel))
    }

    /// Edit the focused input. Workspace keys pass through when Vim has no use for them.
    pub fn handle(&mut self, app: &mut App, hits: &Hits, event: &Event) -> Option<Edit> {
        let panel = app.panel();
        let insert = app.mode() == Mode::Insert;
        if app.mode() == Mode::Normal
            && !self.busy()
            && let Event::Key(key) = event
            && key.kind != KeyEventKind::Release
            && let Some(named) = crate::input::named_key(key)
            && app.keymap.starts_normal_mapping(&named)
        {
            return None;
        }
        if let Event::Key(k) = event
            && k.kind != KeyEventKind::Release
            && ((k.code == KeyCode::Tab
                && k.modifiers.is_empty()
                && ((!insert && !self.busy() && app.keymap.has_control('i'))
                    || (insert
                        && (hits
                            .controls
                            .contains(&(app.panel(), naive_client::InputAction::Control('\t')))
                            || app.keymap.insert_control('i').is_some()))))
                || crate::input::control_char(*k).is_some_and(|c| {
                    (insert
                        && hits
                            .controls
                            .contains(&(app.panel(), naive_client::InputAction::Control(c))))
                        || (!insert && app.keymap.has_control(c))
                        || (insert && app.keymap.insert_control(c).is_some())
                }))
        {
            self.cancel();
            return None;
        }
        let input = translate_event(event)?;
        let buffer = app.panels.get(panel)?.input()?;
        let (target, text) = match buffer {
            InputBuffer::Draft(id) => {
                let draft = app.sessions().get(id.index())?;
                (
                    buffer::PanelBuffer::Draft {
                        session: id.index() + 1,
                        revision: draft.draft_revision(),
                    },
                    draft.draft.as_str(),
                )
            }
            InputBuffer::Local(text) => (buffer::PanelBuffer::Local, text.as_str()),
        };
        let outcome = self.inner.handle_panel(
            buffer::PanelContext {
                modal: app.keymap.modal.clone(),
                buffer: target,
                insert,
            },
            &input,
        )?;
        match outcome {
            buffer::PanelOutcome::Binding(action) => Some(
                crate::input::binding_command(app, hits, action)
                    .map_or(Edit::Cursor, Edit::Changed),
            ),
            buffer::PanelOutcome::Command(cmd) => Some(Edit::Changed(cmd)),
            buffer::PanelOutcome::Applied { inserting: editing } => {
                let entered = editing && !insert;
                Some(if text != self.inner.text() {
                    let text = self.inner.text().to_owned();
                    let command = match buffer {
                        InputBuffer::Draft(id) if entered => Command::ChangeDraft {
                            panel,
                            session: *id,
                            text,
                        },
                        InputBuffer::Draft(id) => Command::SetDraft { session: *id, text },
                        InputBuffer::Local(_) if entered => {
                            app.dispatch(Command::SetField(panel, text));
                            Command::EditField(panel)
                        }
                        InputBuffer::Local(_) => Command::SetField(panel, text),
                    };
                    Edit::Changed(command)
                } else if entered {
                    Edit::Changed(Command::EditField(panel))
                } else if insert && !editing {
                    Self::leave_insert(app)
                } else {
                    Edit::Cursor
                })
            }
        }
    }

    /// Edit the single line of a dialog.
    pub fn field(&mut self, float: &Float, event: &Event) -> Option<Edit> {
        let insert = float.mode == Mode::Insert;
        let input = translate_event(event)?;
        let editing = self.inner.handle_field(insert, float.multiline, &input)?;
        if editing == insert && self.inner.text() == float.text {
            return Some(Edit::Cursor);
        }
        Some(Edit::Changed(Command::Float(
            float.id(),
            FloatAction::Edit {
                text: self.inner.text().to_owned(),
                mode: if editing { Mode::Insert } else { Mode::Normal },
            },
        )))
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        hint: &str,
        mode: Option<Mode>,
        conceal: &[Conceal],
        palette: &Palette,
    ) -> Option<Position> {
        let view = self
            .inner
            .viewport(area.width, area.height, mode, conceal)?;
        if self.inner.text().is_empty() {
            for ((_, line), row) in naive_ui::draft_rows(hint, area.width).zip(area.rows()) {
                frame.render_widget(line.fg(palette.fg("muted")), row);
            }
        }
        let s = view.layout.text(self.inner.text());
        for (item, row) in view.rows.iter().zip(area.rows()) {
            frame.render_widget(s[item.range.clone()].fg(palette.fg("text")), row);
            if let Some(columns) = &item.selected {
                for col in columns.clone() {
                    palette.select(&mut frame.buffer_mut()[(row.x + col as u16, row.y)]);
                }
            }
        }
        if let Some((col, row)) = view.cursor {
            let pos = (area.x + col as u16, area.y + row as u16);
            if view.insert {
                return Some(pos.into());
            }
            frame.buffer_mut()[pos]
                .set_bg(if view.visual {
                    palette.fg("visual")
                } else {
                    palette.fg("normal")
                })
                .set_fg(palette.bg("base"));
        }
        None
    }
}
