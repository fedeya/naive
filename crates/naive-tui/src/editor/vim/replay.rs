//! Dot repeats only local edits. No event can reach a submission handler,
//! workspace shortcut, plugin operator or terminal through replay.
use super::{Event, KeyCode, KeyEventKind, Vim};
use crossterm::event::KeyEvent;
use naive_ui::vim::Source;

pub(super) enum Recorded {
    Event(bool, Event),
    Local(naive_client::ModalAction),
}

#[derive(Default)]
pub(super) struct Changes {
    pub(super) recording: Vec<Recorded>,
    last: Vec<Recorded>,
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
            self.changes.recording.push(Recorded::Event(
                false,
                Event::Key(KeyEvent::from(KeyCode::Char('i'))),
            ));
        }
        if insert || self.session.is_none() {
            self.changes
                .recording
                .push(Recorded::Event(insert, event.clone()));
        }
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
        for step in &self.changes.last {
            match step {
                Recorded::Event(expected, event) if *expected == inserting => {
                    let Some(next) = trial.apply_key(inserting, multiline, event) else {
                        return;
                    };
                    inserting = next;
                }
                Recorded::Local(cmd) if !inserting => {
                    use naive_client::modal::{Op, Target};
                    if matches!(
                        cmd.action,
                        Op::Repeat | Op::Operator | Op::Callback | Op::Yank
                    ) {
                        return;
                    }
                    let mut cmd = cmd.clone();
                    if matches!(cmd.target, Target::Span { .. }) {
                        let Some(grammar) = trial.grammar.clone() else {
                            return;
                        };
                        let Some(new) = grammar.refresh(&cmd, &trial.state.text, trial.state.at)
                        else {
                            return;
                        };
                        cmd = new;
                    }
                    trial.copy_register = cmd.register;
                    let Some(next) = trial.execute(&cmd) else {
                        return;
                    };
                    inserting = next;
                    if !next {
                        trial.state.at = trial.state.text.normal(trial.state.at);
                    }
                }
                _ => return,
            }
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
