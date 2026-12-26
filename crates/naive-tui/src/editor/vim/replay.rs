//! Dot repeats only local edits. No event can reach a submission handler,
//! workspace shortcut, plugin operator or terminal through replay.
use super::{Event, KeyCode, KeyEventKind, Vim};
use crossterm::event::KeyEvent;

#[derive(Default)]
pub(super) struct Changes {
    recording: Vec<(bool, Event)>,
    last: Vec<(bool, Event)>,
    pub(super) edited: bool,
}

impl Vim {
    pub(super) fn press(&mut self, insert: bool, multiline: bool, event: &Event) -> Option<bool> {
        if !matches!(event, Event::Key(k) if k.kind != KeyEventKind::Release)
            && !matches!(event, Event::Paste(_))
        {
            return self.apply_key(insert, multiline, event);
        }
        if !insert && !self.busy() {
            self.changes.recording.clear();
            self.changes.edited = false;
        }
        if insert && self.changes.recording.is_empty() {
            // Focus may have entered insert mode from outside this editor.
            self.changes.edited = false;
            self.changes
                .recording
                .push((false, Event::Key(KeyEvent::from(KeyCode::Char('i')))));
        }
        self.changes.recording.push((insert, event.clone()));
        let result = self.apply_key(insert, multiline, event);
        if result != Some(true) && !self.busy() {
            if result == Some(false) && self.changes.edited {
                self.changes.last = std::mem::take(&mut self.changes.recording);
            }
            self.changes.recording.clear();
        }
        result
    }

    pub(super) fn repeat_change(&mut self, multiline: bool) {
        if self.changes.last.is_empty() {
            return;
        }
        let mut trial = Vim {
            state: self.state.clone(),
            register: self.register.clone(),
            register_kind: self.register_kind,
            find: self.find,
            layout: self.layout.clone(),
            grammar: self.grammar.clone(),
            session: self.session,
            replaying: true,
            ..Vim::default()
        };
        let mut inserting = false;
        for (expected, event) in &self.changes.last {
            if *expected != inserting {
                return;
            }
            let Some(next) = trial.apply_key(inserting, multiline, event) else {
                return;
            };
            inserting = next;
        }
        if !inserting && !trial.busy() && self.state.text != trial.state.text {
            self.inserting = false;
            self.replace(0, self.state.text.len(), &trial.state.text, false);
            self.changes.edited = false;
            self.state.at = trial.state.at;
            self.copied = trial.copied;
            self.copy_register = trial.copy_register;
            self.register = trial.register;
            self.register_kind = trial.register_kind;
        }
    }
}
