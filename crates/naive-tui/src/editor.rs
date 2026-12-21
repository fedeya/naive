//! Terminal-only cursor and line editing state. Session text lives in the workspace.
use std::collections::HashMap;

use crossterm::event::Event;
use naive_client::{App, Command, InputBuffer, Mode, PanelId, SessionId};
use tui_input::{Input, backend::crossterm::to_input_request};

#[derive(Default)]
pub struct Editors {
    query: Input,
    drafts: HashMap<SessionId, Input>,
    fields: HashMap<PanelId, Input>,
}

impl Editors {
    pub fn visible(&mut self, app: &App) -> &mut Input {
        let (input, text) = if let Some(picker) = app.picker() {
            (&mut self.query, &picker.query)
        } else if let Some(session) = app.current() {
            (self.drafts.entry(session.id).or_default(), &session.draft)
        } else {
            return &mut self.query;
        };
        // An update can also come from another command, independent of this editor.
        if input.value() != text {
            *input = Input::from(text.as_str());
        }
        input
    }

    pub fn prune(&mut self, app: &App) {
        self.fields.retain(|id, _| app.panels.get(*id).is_some());
    }

    pub fn field(&mut self, id: PanelId, text: &str) -> &mut Input {
        let field = self.fields.entry(id).or_default();
        if field.value() != text {
            *field = Input::from(text);
        }
        field
    }

    pub fn input(&mut self, app: &App, id: PanelId) -> Option<&mut Input> {
        match app.panels.get(id)?.input.as_ref()? {
            InputBuffer::Local(value) => Some(self.field(id, value)),
            InputBuffer::Draft(bound) if app.current()?.id == *bound => Some(self.visible(app)),
            InputBuffer::Draft(_) => None,
        }
    }

    pub fn edit(&mut self, app: &App, event: &Event) -> Option<Edit> {
        if app.picker().is_none() && app.mode() != Mode::Insert {
            return None;
        }
        let input = if app.picker().is_none() && app.field_focused() {
            self.input(app, app.panel())?
        } else {
            self.visible(app)
        };
        if let Event::Paste(text) = event {
            paste(input, text);
        } else {
            let change = input.handle(to_input_request(event)?)?;
            if !change.value {
                return Some(Edit::Cursor);
            }
        }
        let text = input.value().to_owned();
        let command = if app.picker().is_some() {
            Command::Filter(text)
        } else {
            match app.panels.get(app.panel())?.input.as_ref() {
                Some(InputBuffer::Local(_)) => Command::SetField(app.panel(), text),
                Some(InputBuffer::Draft(session)) => Command::SetDraft {
                    session: *session,
                    text,
                },
                None if app.panel() == app.panels.native_prompt() => Command::SetDraft {
                    session: app.current()?.id,
                    text,
                },
                None => return None,
            }
        };
        Some(Edit::Changed(command))
    }
}

pub enum Edit {
    Cursor,
    Changed(Command),
}

fn paste(input: &mut Input, text: &str) {
    // Pasted newlines are spaces in this single-line editor, never key bindings.
    let text = text.replace("\r\n", "\n").replace(char::is_control, " ");
    let cursor = input.cursor();
    let mut value = input.value().to_owned();
    let byte = value
        .char_indices()
        .nth(cursor)
        .map_or(value.len(), |(i, _)| i);
    value.insert_str(byte, &text);
    *input = Input::new(value).with_cursor(cursor + text.chars().count());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent};

    #[test]
    fn cursor_is_local_and_follows_a_session_across_switches() {
        let mut app = App::default();
        let mut editors = Editors::default();
        app.open("/a".into());
        app.dispatch(Command::Insert);
        let Some(Edit::Changed(cmd)) = editors.edit(&app, &Event::Paste("ñ\r\n🍊".into()))
        else {
            panic!("expected draft update");
        };
        app.dispatch(cmd);
        let left = Event::Key(KeyEvent::from(KeyCode::Left));
        assert!(matches!(editors.edit(&app, &left), Some(Edit::Cursor)));
        app.open("/b".into());
        assert_eq!(editors.visible(&app).value(), "");
        app.dispatch(Command::Alternate);
        let restored = editors.visible(&app);
        assert_eq!(restored.value(), "ñ 🍊");
        assert_eq!(restored.cursor(), 2);
    }
}
