//! Terminal-only cursor and line editing state. Session text lives in the workspace.
use std::collections::HashMap;
mod vim;
pub use vim::Vim;

use crossterm::event::Event;
use naive_client::{App, Command, Float, FloatId, InputBuffer, Mode, PanelId, SessionId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Draft(SessionId),
    Local(PanelId),
}

impl Target {
    pub fn for_panel(app: &App, id: PanelId) -> Option<Self> {
        match app.panels.get(id)?.input() {
            Some(InputBuffer::Draft(session)) => Some(Self::Draft(*session)),
            Some(InputBuffer::Local(_)) => Some(Self::Local(id)),

            None => None,
        }
    }
}

#[derive(Default)]
pub struct Editors {
    float: Option<(FloatId, Vim)>,
    buffers: HashMap<Target, Vim>,
}

impl Editors {
    pub fn vim(&mut self, app: &App) -> Option<&mut Vim> {
        self.vim_for(app, app.panel())
    }

    pub fn vim_for(&mut self, app: &App, id: PanelId) -> Option<&mut Vim> {
        let target = Target::for_panel(app, id)?;
        let editor = self.buffers.entry(target).or_default();
        match target {
            Target::Local(id) => {
                let InputBuffer::Local(text) = app.panels.get(id)?.input()? else {
                    return None;
                };
                editor.sync(text);
            }
            Target::Draft(bound) => {
                let session = app.sessions().get(bound.index())?;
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
            }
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
        self.float.take_if(|(id, _)| *id != float.id());
        let (_, editor) = self
            .float
            .get_or_insert_with(|| (float.id(), Vim::default()));
        editor.sync(&float.text);
        editor
    }

    #[cfg(test)]
    pub fn draft(&mut self, app: &App) -> Option<&mut Vim> {
        self.vim_for(app, app.panels.prompt())
    }

    pub fn cancel_unfocused(&mut self, app: &App, vim: &[PanelId]) {
        let active = Target::for_panel(app, app.panel()).filter(|_| {
            vim.contains(&app.panel()) && app.float().is_none() && app.mode() == Mode::Normal
        });
        for (target, editor) in &mut self.buffers {
            if Some(*target) != active {
                editor.reset_keys();
            }
        }
    }

    pub fn prune(&mut self, app: &App) {
        self.buffers.retain(|target, _| match target {
            Target::Draft(id) => app.sessions().get(id.index()).is_some_and(|s| !s.deleted),
            Target::Local(id) => app.panels.get(*id).is_some(),
        });
        self.float
            .take_if(|(id, _)| app.float().is_none_or(|f| f.id() != *id));
    }

    pub fn edit(&mut self, app: &App, event: &Event) -> Option<Edit> {
        if app.float().is_some() || app.mode() != Mode::Insert {
            return None;
        }
        let target = Target::for_panel(app, app.panel())?;
        let editor = self.vim(app)?;
        editor.insert_only(&vim::plain_event(event)?)?;
        let text = editor.text();
        let command = match target {
            Target::Local(id) => {
                let InputBuffer::Local(value) = app.panels.get(id)?.input()? else {
                    return None;
                };
                if value == text {
                    return Some(Edit::Cursor);
                }
                Command::SetField(id, text.into())
            }
            Target::Draft(session) => {
                if app.sessions().get(session.index())?.draft == text {
                    return Some(Edit::Cursor);
                }
                Command::SetDraft {
                    session,
                    text: text.into(),
                }
            }
        };
        Some(Edit::Changed(command))
    }
}

pub enum Edit {
    Cursor,
    Changed(Command),
}

#[cfg(test)]
pub(crate) fn mount_draft(app: &mut App) {
    let session = app.current().unwrap().id;
    app.panels.draft(
        format!("draft-{}", session.index()),
        "Draft".into(),
        session,
    );
    app.panels.select_draft(session);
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
        mount_draft(&mut app);
        app.dispatch(Command::Insert);
        let Some(Edit::Changed(cmd)) = editors.edit(&app, &Event::Paste("ñ\r\n🍊".into()))
        else {
            panic!("expected draft update");
        };
        app.dispatch(cmd);
        let left = Event::Key(KeyEvent::from(KeyCode::Left));
        assert!(matches!(editors.edit(&app, &left), Some(Edit::Cursor)));
        app.open("/b".into());
        mount_draft(&mut app);
        assert_eq!(editors.draft(&app).unwrap().text(), "");
        app.dispatch(Command::Alternate);
        let restored = editors.draft(&app).unwrap();
        assert_eq!(restored.text(), "ñ 🍊");
        assert_eq!(restored.cursor(), "ñ ".len());
    }

    #[test]
    fn plain_fields_keep_altgr_input_and_distinguish_control_delete() {
        use crossterm::event::KeyModifiers as Mods;
        let mut app = App::default();
        app.open("/a".into());
        mount_draft(&mut app);
        app.dispatch(Command::Insert);
        let mut editors = Editors::default();
        let key = |code, mods| Event::Key(KeyEvent::new(code, mods));
        let ctrl = Mods::CONTROL;
        for event in [
            Event::Paste("two words".into()),
            key(KeyCode::Home, Mods::NONE),
            key(KeyCode::Delete, ctrl),
            key(KeyCode::Char('@'), ctrl | Mods::ALT),
        ] {
            if let Some(Edit::Changed(cmd)) = editors.edit(&app, &event) {
                app.dispatch(cmd);
            }
        }
        assert!(editors.edit(&app, &key(KeyCode::Char('d'), ctrl)).is_none());
        assert_eq!(app.current().unwrap().draft, "@words");
    }

    #[test]
    fn editing_the_picker_preserves_the_draft_cursor() {
        let mut app = App::default();
        app.open("/a".into());
        mount_draft(&mut app);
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
        assert_eq!(editors.draft(&app).unwrap().text(), "abc");
        app.close_float();
        assert_eq!(editors.draft(&app).unwrap().cursor(), 2);
    }

    #[test]
    fn plain_and_modal_edits_share_one_buffer_until_the_session_is_deleted() {
        let mut app = App::default();
        let mut editors = Editors::default();
        app.open("/first".into());
        let first = app.current().unwrap().id;
        let id = app.panels.draft("review", "Review".into(), first);
        app.dispatch(Command::SetDraft {
            session: first,
            text: "界x".into(),
        });
        app.dispatch(Command::EditField(id));
        assert!(matches!(
            editors.edit(&app, &Event::Key(KeyEvent::from(KeyCode::Left))),
            Some(Edit::Cursor)
        ));
        assert_eq!(editors.vim_for(&app, id).unwrap().cursor(), "界".len());
        app.open("/second".into());
        mount_draft(&mut app);
        let second = app.current().unwrap().id;
        editors.draft(&app).unwrap();

        assert!(editors.buffers.contains_key(&Target::Draft(first)));

        assert!(app.delete(first));
        editors.prune(&app);
        assert!(!editors.buffers.contains_key(&Target::Draft(first)));

        assert!(editors.buffers.contains_key(&Target::Draft(second)));
    }
}
