//! Printable mappings belong to one modal draft and one input stream.
use super::*;
use crossterm::event::KeyEvent;
use naive_client::InsertAction;

pub(super) struct Pending {
    session: SessionId,
    panel: WindowId,
    keys: String,
    pub deadline: Instant,
}

impl Tui {
    fn insert_target(&self, app: &App) -> Option<SessionId> {
        if app.mode() == Mode::Insert
            && self.hits.vim == Some(app.panel())
            && app.float().is_none()
            && app.terminal().is_none()
            && !self.pending.is_global()
        {
            Some(app.current()?.id)
        } else {
            None
        }
    }

    pub(super) fn flush_insert(&mut self, app: &App) -> Option<Command> {
        let pending = self.insert.take()?;
        let editor = self.editors.vim(app)?;
        match editor.handle(app, &self.hits, &Event::Paste(pending.keys))? {
            Edit::Changed(cmd) => Some(cmd),
            Edit::Cursor => None,
        }
    }

    pub(super) fn insert_deadline(&mut self, app: &App) -> Option<Instant> {
        let pending = self.insert.as_ref()?;
        if pending.panel != app.panel() || self.insert_target(app) != Some(pending.session) {
            self.insert = None;
            return None;
        }
        Some(pending.deadline)
    }

    pub(super) fn insert_input(&mut self, app: &App, event: &mut Event) -> PrefixInput {
        use PrefixInput::*;
        let Some(session) = self.insert_target(app) else {
            return Forward;
        };
        match event {
            Event::Key(k) if k.kind == KeyEventKind::Release => return Forward,
            Event::Mouse(m) if m.kind == MouseEventKind::Moved => return Forward,
            Event::Key(k)
                if (k.modifiers - KeyModifiers::SHIFT).is_empty()
                    && let KeyCode::Char(ch) = k.code =>
            {
                let mut keys = self.insert.take().map(|p| p.keys).unwrap_or_default();
                if keys.is_empty()
                    && app
                        .keymap
                        .insert_mapping(ch.encode_utf8(&mut [0; 4]))
                        .is_none()
                {
                    return Forward;
                }
                keys.push(ch);
                match app.keymap.insert_mapping(&keys) {
                    Some(("", InsertAction::Escape)) => {
                        *event = Event::Key(KeyEvent::from(KeyCode::Esc));
                        return Forward;
                    }
                    Some(("", InsertAction::Run(binding))) => return Run(binding),
                    Some(_) => {
                        self.insert = Some(Pending {
                            session,
                            panel: app.panel(),
                            keys,
                            deadline: Instant::now() + app.keymap.insert_timeout,
                        });
                        return Consumed;
                    }
                    None => {
                        // Commit only the first character. The rest can start
                        // another mapping, as in "jjk" with "jk" bound.
                        let mut chars = keys.chars();
                        *event = Event::Paste(chars.next().unwrap().to_string());
                        for c in chars.rev() {
                            self.deferred
                                .push_front(Event::Key(KeyEvent::from(KeyCode::Char(c))));
                        }
                    }
                }
            }
            _ => {
                if let Some(pending) = self.insert.take() {
                    self.deferred
                        .push_front(std::mem::replace(event, Event::Paste(pending.keys)));
                }
            }
        }
        Forward
    }
}
