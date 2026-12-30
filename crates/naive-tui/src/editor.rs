//! Terminal-only cursor and line editing state. Session text lives in the workspace.
use std::collections::HashMap;
mod vim;
use vim::Vim;

use crossterm::event::Event;
use naive_client::{App, Command, Float, FloatId, InputBuffer, Mode, PanelId, SessionId};
use tui_input::{Input, backend::crossterm::to_input_request};

#[derive(Default)]
pub struct Editors {
    float: Option<(FloatId, Vim)>,
    drafts: HashMap<SessionId, Input>,
    modal: HashMap<SessionId, Vim>,
    fields: HashMap<PanelId, Input>,
}

fn sync<'a>(input: &'a mut Input, text: &str) -> &'a mut Input {
    if input.value() != text {
        *input = Input::from(text);
    }
    input
}

impl Editors {
    pub fn vim(&mut self, app: &App) -> Option<&mut Vim> {
        self.vim_for(app, app.panels.prompt())
    }

    pub fn vim_for(&mut self, app: &App, id: PanelId) -> Option<&mut Vim> {
        let session = match app.panels.get(id)?.input.as_ref() {
            Some(InputBuffer::Draft(bound)) => app.sessions().get(bound.index())?,
            _ => app.current()?,
        };
        let editor = self.modal.entry(session.id).or_default();
        let edits = app.take_draft_edits(session);
        if let Some((initial, rest)) = edits.split_first() {
            editor.sync(initial);
            for text in rest {
                editor.replace_draft(text);
            }
            editor.replace_draft(&session.draft);
        } else {
            editor.sync(&session.draft);
        }
        Some(editor)
    }

    /// The text field of a dialog. Each dialog starts with a new undo history.
    pub fn float_keys(&mut self, float: &Float, map: &naive_client::Keymap) -> &mut Vim {
        let editor = self.float(float);
        editor.set_grammar(map);
        editor
    }

    pub fn float(&mut self, float: &Float) -> &mut Vim {
        if self.float.as_ref().is_none_or(|(id, _)| *id != float.id()) {
            self.float = Some((float.id(), Vim::default()));
        }
        let (_, editor) = self.float.as_mut().unwrap();
        editor.sync(&float.text);
        editor
    }

    pub fn draft(&mut self, app: &App) -> Option<&mut Input> {
        let session = app.current()?;
        Some(sync(
            self.drafts.entry(session.id).or_default(),
            &session.draft,
        ))
    }

    pub fn cancel_unfocused(&mut self, app: &App, vim: Option<PanelId>) {
        let active = app
            .current()
            .filter(|_| {
                vim == Some(app.panel()) && app.float().is_none() && app.mode() == Mode::Normal
            })
            .map(|s| s.id);
        for (session, editor) in &mut self.modal {
            if Some(*session) != active {
                editor.reset_keys();
            }
        }
    }

    pub fn prune(&mut self, app: &App) {
        let live = |id: &SessionId| {
            app.sessions()
                .get(id.index())
                .is_some_and(|session| !session.deleted)
        };
        self.fields.retain(|id, _| app.panels.get(*id).is_some());
        self.drafts.retain(|id, _| live(id));
        self.modal.retain(|id, _| live(id));
    }

    pub fn field(&mut self, id: PanelId, text: &str) -> &mut Input {
        sync(self.fields.entry(id).or_default(), text)
    }

    pub fn input(&mut self, app: &App, id: PanelId) -> Option<&mut Input> {
        match app.panels.get(id)?.input.as_ref()? {
            InputBuffer::Local(value) => Some(self.field(id, value)),
            InputBuffer::Draft(bound) => Some(sync(
                self.drafts.entry(*bound).or_default(),
                &app.sessions().get(bound.index())?.draft,
            )),
        }
    }

    pub fn edit(&mut self, app: &App, event: &Event) -> Option<Edit> {
        if app.float().is_some() || app.mode() != Mode::Insert {
            return None;
        }
        let input = if app.field_focused() {
            self.input(app, app.panel())?
        } else {
            self.draft(app)?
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
        let command = match app.panels.get(app.panel())?.input.as_ref() {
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
        };
        Some(Edit::Changed(command))
    }
}

pub enum Edit {
    Cursor,
    Changed(Command),
}

fn paste(input: &mut Input, text: &str) {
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
        assert_eq!(editors.draft(&app).unwrap().value(), "");
        app.dispatch(Command::Alternate);
        let restored = editors.draft(&app).unwrap();
        assert_eq!(restored.value(), "ñ 🍊");
        assert_eq!(restored.cursor(), 2);
    }

    #[test]
    fn editing_the_picker_preserves_the_draft_cursor() {
        let mut app = App::default();
        app.open("/a".into());
        app.dispatch(Command::Insert);
        let mut editors = Editors::default();
        let Some(Edit::Changed(cmd)) = editors.edit(&app, &Event::Paste("abc".into())) else {
            panic!()
        };
        app.dispatch(cmd);
        editors.edit(&app, &Event::Key(KeyEvent::from(KeyCode::Left)));
        app.open_float(Float::new(Mode::Insert, String::new(), vec![]));
        let float = app.float().unwrap();
        let edit = editors
            .float(float)
            .field(float, &Event::Paste("one\ntwo".into()));
        let Some(Edit::Changed(cmd)) = edit else {
            panic!()
        };
        app.dispatch(cmd);
        assert_eq!(app.float().unwrap().text, "one two");
        assert!(editors.edit(&app, &Event::Paste("no".into())).is_none());
        assert_eq!(editors.draft(&app).unwrap().value(), "abc");
        app.close_float();
        assert_eq!(editors.draft(&app).unwrap().cursor(), 2);
    }

    #[test]
    fn prune_removes_draft_and_modal_state_for_deleted_sessions() {
        let mut app = App::default();
        let mut editors = Editors::default();
        app.open("/first".into());
        let first = app.current().unwrap().id;
        editors.draft(&app).unwrap();
        editors.vim(&app).unwrap();
        app.open("/second".into());
        let second = app.current().unwrap().id;
        editors.draft(&app).unwrap();
        editors.vim(&app).unwrap();
        assert!(editors.drafts.contains_key(&first));
        assert!(editors.modal.contains_key(&first));
        assert!(app.delete(first));
        editors.prune(&app);
        assert!(!editors.drafts.contains_key(&first));
        assert!(!editors.modal.contains_key(&first));
        assert!(editors.drafts.contains_key(&second));
        assert!(editors.modal.contains_key(&second));
    }
}
