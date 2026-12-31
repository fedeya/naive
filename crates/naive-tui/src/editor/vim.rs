//! Thin TUI adapter translating crossterm events and ratatui frames to `naive_ui::vim::buffer::Vim`.
use std::ops::{Deref, DerefMut};

use super::Edit;
use crate::{input::Hits, palette::Palette};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use naive_client::{App, Binding, Command, Float, FloatAction, InputBuffer, Mode};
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
            && ((!insert
                && k.code == KeyCode::Tab
                && k.modifiers.is_empty()
                && !self.busy()
                && app.keymap.has_control('i'))
                || crate::input::control_char(*k).is_some_and(|c| {
                    (insert
                        && hits
                            .controls
                            .contains(&(app.panel(), naive_client::InputAction::Control(c))))
                        || (!insert && app.keymap.has_control(c))
                        || (insert
                            && app
                                .keymap
                                .control(c)
                                .is_some_and(|action| matches!(action, Binding::Panel(_))))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input;
    use crossterm::event::KeyEvent;
    use naive_client::{Msg, PendingKeys, modal::Op};

    struct Editor {
        app: App,
        vim: Vim,
        hits: Hits,
        pending: PendingKeys,
    }

    impl Editor {
        fn new() -> Self {
            let mut app = App::default();
            app.keymap = naive_runtime::config::Source::Bundled
                .load()
                .unwrap()
                .keymap;
            app.open("/work".into());
            let session = app.current().unwrap().id;
            let id = app.panels.draft("test", "Prompt".into(), session);
            app.panels.retain_views(Some(session), |_| true);
            app.dispatch(Command::EditField(id));
            let mut hits = Hits {
                vim: vec![id],
                ..Default::default()
            };
            hits.panels.push((id, Rect::new(0, 10, 50, 4)));
            hits.panels
                .push((app.panels.transcript(), Rect::new(0, 0, 50, 10)));
            hits.report(&mut app);
            Self {
                app,
                vim: Vim::default(),
                hits,
                pending: PendingKeys::default(),
            }
        }

        fn event(&mut self, event: Event) {
            self.vim.sync(&self.app.current().unwrap().draft);
            let cursor = self.vim.draft_cursor(Some(self.app.mode()));
            let layout = cursor.layout(self.vim.text(), &[], self.hits.panels[0].1.width);
            self.vim.set_layout(Some(std::rc::Rc::new(layout)));
            let command = match self.vim.handle(&mut self.app, &self.hits, &event) {
                Some(Edit::Changed(c)) => Some(c),
                Some(Edit::Cursor) => None,
                None => input::command(&self.app, &self.hits, &mut self.pending, &event),
            };
            if let Some(cmd) = command {
                let update = self.app.update(Msg::Command(cmd));
                let yank = matches!(
                    &update.effect,
                    naive_client::Effect::Ui(naive_client::UiEvent::Modal(cmd, Some(_)))
                        if cmd.action == Op::Yank
                );
                assert!(
                    yank || update.effect == naive_client::Effect::None,
                    "{:?}",
                    update.effect
                );
            }
        }

        fn keys(&mut self, text: &str) {
            for ch in text.chars() {
                let code = if ch == '\x1b' {
                    KeyCode::Esc
                } else {
                    KeyCode::Char(ch)
                };
                self.event(Event::Key(KeyEvent::from(code)));
            }
        }

        fn control(&mut self, ch: char) {
            self.event(Event::Key(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::CONTROL,
            )));
        }

        fn text(&self) -> &str {
            &self.app.current().unwrap().draft
        }
    }

    #[test]
    fn blank_line_is_a_character_until_eof() {
        for (source, keys, expected, register) in [
            ("a\n\nb", "ggjvd", "a\nb", "\n"),
            ("a\n\nb", "ggjvy", "a\n\nb", "\n"),
            ("abc\n\ndef", "ggvjd", "def", "abc\n\n"),
            ("a\n", "Gvy", "a\n", ""),
        ] {
            let mut editor = Editor::new();
            editor.event(Event::Paste(source.into()));
            editor.keys("\x1b");
            editor.keys(keys);
            assert_eq!(editor.text(), expected);
            assert_eq!(editor.vim.register(), register);
            assert!(!editor.vim.visual());
        }
    }

    #[test]
    fn draft_display_row_motions_share_operator_ranges_and_repeat() {
        let mut editor = Editor::new();
        editor.keys("界abcde123\x1b0");
        editor.hits.panels[0].1.width = 5;
        editor.keys("ygj");
        assert_eq!(editor.vim.register(), "界ab");
        editor.keys("gjgkdgj");
        assert_eq!(editor.text(), "cde123");
        editor.keys(".");
        assert_eq!(editor.text(), "23");
        editor.keys("u");
        assert_eq!(editor.text(), "cde123");
    }

    #[test]
    fn repeating_a_visual_change_takes_every_display_row_step() {
        let mut editor = Editor::new();
        editor.keys("aaaabbbbccccddddeeeeffffgggghhhh\x1b0");
        editor.hits.panels[0].1.width = 5;
        editor.keys("vjjd");
        assert_eq!(editor.text(), "cccddddeeeeffffgggghhhh");
        editor.keys(".");
        assert_eq!(editor.text(), "eeffffgggghhhh");
    }

    #[test]
    fn scroll_binding_preserves_insert_mode_line_deletion() {
        let mut editor = Editor::new();
        editor.keys("keep");
        editor.control('n');
        editor.keys("discard");
        editor.control('u');
        assert_eq!(editor.text(), "keep\n");
    }

    #[test]
    fn escape_keeps_focus_and_change_is_one_undo_step() {
        let mut editor = Editor::new();
        editor.keys("write new tests\x1b0wciwbetter\x1b");
        assert_eq!(editor.text(), "write better tests");
        assert_eq!(editor.app.panel(), editor.app.panels.prompt());
        assert_eq!(editor.app.mode(), Mode::Normal);
        editor.keys("u");
        assert_eq!(editor.text(), "write new tests");
        editor.control('r');
        assert_eq!(editor.text(), "write better tests");
        editor.keys("02dw");
        assert_eq!(editor.text(), "tests");
        editor.keys("P");
        assert_eq!(editor.text(), "write better tests");
        editor.keys("0ve");
        assert!(editor.vim.visual());
        editor.keys("cadd\x1b");
        assert_eq!(editor.text(), "add better tests");
        editor.control('k');
        assert_eq!(editor.app.panel(), editor.app.panels.transcript());
    }

    #[test]
    fn workspace_keys_work_from_an_empty_prompt_and_yank_text_otherwise() {
        let mut editor = Editor::new();
        for (key, id) in [("y", 7), ("n", 8)] {
            editor
                .app
                .keymap
                .set_binding(key, Some(naive_client::Binding::Callback(id)))
                .unwrap();
        }
        let press = |editor: &mut Editor, ch| {
            editor.vim.sync(&editor.app.current().unwrap().draft);
            let event = Event::Key(KeyEvent::from(KeyCode::Char(ch)));
            match editor.vim.handle(&mut editor.app, &editor.hits, &event) {
                None => input::command(&editor.app, &editor.hits, &mut editor.pending, &event),
                Some(_) => None,
            }
        };
        editor.keys("\x1b");
        assert_eq!(press(&mut editor, 'y'), Some(Command::Callback(7)));
        assert_eq!(press(&mut editor, 'n'), Some(Command::Callback(8)));
        editor.keys("iword\x1b0");
        assert_eq!(press(&mut editor, 'y'), None);
        assert_eq!(press(&mut editor, 'w'), None);
        assert_eq!(editor.text(), "word");
    }

    #[test]
    fn dialog_fields_preserve_line_breaks_only_when_requested() {
        for (multiline, expected) in [(false, "a b"), (true, "a\nb")] {
            let mut editor = Editor::new();
            let mut float = Float::new(Mode::Insert, String::new(), vec![]);
            float.multiline = multiline;
            let event = Event::Paste("a\nb".into());
            let Some(Edit::Changed(Command::Float(_, FloatAction::Edit { text, .. }))) =
                editor.vim.field(&float, &event)
            else {
                panic!("missing field edit")
            };
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn multiline_unicode_paste_and_local_operators_preserve_graphemes() {
        let mut editor = Editor::new();
        editor.event(Event::Paste("hello\r\ne\u{301}🍊x\x1b".into()));
        assert_eq!(editor.text(), "hello\ne\u{301}🍊x ");
        editor.control('n');
        editor.keys("last\x1bk02x");
        assert_eq!(editor.text(), "hello\nx \nlast");
        editor.keys("ggyyGp");
        assert_eq!(editor.text(), "hello\nx \nlast\nhello");
        editor.keys("gg2dd");
        assert_eq!(editor.text(), "last\nhello");
        editor.keys("Goagain\x1b");
        assert_eq!(editor.text(), "last\nhello\nagain");
        editor.keys("dd");
        assert_eq!(editor.text(), "last\nhello");
    }

    #[test]
    fn rectangular_change_and_insert_share_one_undo_step() {
        let mut editor = Editor::new();
        editor.event(Event::Paste("a12z\nb34z\nc56z".into()));
        editor.keys("\x1bggl");
        editor.control('v');
        editor.keys("ljjc🍊\x1b");
        assert_eq!(editor.text(), "a🍊z\nb🍊z\nc🍊z");
        editor.keys("u");
        assert_eq!(editor.text(), "a12z\nb34z\nc56z");
        editor.keys("gg");
        editor.control('v');
        editor.keys("jjI> \x1b");
        assert_eq!(editor.text(), "> a12z\n> b34z\n> c56z");
        editor.keys("u");
        assert_eq!(editor.text(), "a12z\nb34z\nc56z");
    }

    #[test]
    fn block_insertion_keeps_splices_exact_while_the_caret_follows_joined_emoji() {
        for (source, start, command) in [
            ("👩💻", "l", "jI"),
            ("👩💻", "", "jA"),
            ("👩x💻", "l", "jc"),
        ] {
            let mut editor = Editor::new();
            let original = format!("{source}\n{source}");
            editor.event(Event::Paste(original.clone()));
            editor.keys("\x1bgg0");
            editor.keys(start);
            editor.control('v');
            editor.keys(command);
            editor.keys("\u{200d}");
            assert_eq!(editor.text(), "👩‍💻\n👩‍💻");
            assert_eq!(editor.vim.cursor(), "👩‍💻".len());
            editor.event(Event::Key(KeyEvent::from(KeyCode::Backspace)));
            assert_eq!(editor.text(), "👩💻\n👩💻");
            assert_eq!(editor.vim.cursor(), "👩".len());
            editor.keys("\u{200d}\x1b");
            assert_eq!(editor.vim.cursor(), 0);
            editor.keys("u");
            assert_eq!(editor.text(), original);
            editor.control('r');
            editor.keys("vy");
            assert_eq!(editor.vim.register(), "👩‍💻");
        }
    }

    #[test]
    fn block_delete_and_visual_replace_land_on_whole_graphemes() {
        for (source, keys, joined) in [
            ("🇦x🇷", "jd", "🇦🇷"),
            ("👩x💻", "jr\u{200d}", "👩‍💻"),
            ("(x", "jr\u{301}", "(\u{301}"),
        ] {
            let mut editor = Editor::new();
            editor.event(Event::Paste(format!("{source}\n{source}")));
            editor.keys("\x1bgg0l");
            editor.control('v');
            editor.keys(keys);
            assert_eq!(editor.text(), format!("{joined}\n{joined}"));
            assert_eq!(editor.vim.cursor(), 0);
            editor.keys("vy");
            assert_eq!(editor.vim.register(), joined);
        }
    }

    #[test]
    fn rectangular_cut_and_paste_preserve_wide_graphemes() {
        let mut editor = Editor::new();
        editor.event(Event::Paste("a12z\nb🍊z\nc56z".into()));
        editor.keys("\x1bggl");
        editor.control('v');
        editor.keys("2jlx");
        assert_eq!(editor.text(), "az\nbz\ncz");
        editor.keys("P");
        assert_eq!(editor.text(), "a12z\nb🍊z\nc56z");
        editor.keys("G0p");
        assert_eq!(editor.text(), "a12z\nb🍊z\nc1256z\n 🍊\n 56");
    }

    #[test]
    fn counted_put_is_one_edit_and_preserves_the_original_register() {
        let mut editor = Editor::new();
        editor.keys("ab\x1b0yl2p");
        assert_eq!(editor.text(), "aaab");
        editor.keys("up");
        assert_eq!(editor.text(), "aab");
        editor.keys("uyy2P");
        assert_eq!(editor.text(), "ab\nab\nab");
        editor.keys("u");
        assert_eq!(editor.text(), "ab");
    }

    #[test]
    fn repeated_delete_updates_the_original_shared_register() {
        for keys in ["abc\x1b0x.p", "abc\x1b0\"ax.\"ap"] {
            let mut editor = Editor::new();
            editor.keys(keys);
            assert_eq!(editor.text(), "cb");
        }
    }

    #[test]
    fn dot_replays_local_edits_and_undo_reverts_only_one_change() {
        let mut editor = Editor::new();
        editor.keys("red green blue\x1b0ciwnew\x1bw.");
        assert_eq!(editor.text(), "new new blue");
        editor.keys("u");
        assert_eq!(editor.text(), "new green blue");
        editor.keys("0fgrG;w.");
        assert_eq!(editor.text(), "new Green Glue");
        editor.keys("0Rabc\x1b");
        assert_eq!(editor.text(), "abc Green Glue");
        editor.keys("0w.");
        assert_eq!(editor.text(), "abc abcen Glue");
    }

    #[test]
    fn find_till_counts_and_big_words_work_with_operators() {
        let mut editor = Editor::new();
        editor.keys("foo.bar,one,two,three\x1b0f,;dt,");
        assert_eq!(editor.text(), "foo.bar,one,three");
        editor.keys("0dF,");
        assert_eq!(editor.text(), "foo.bar,one,three");
        editor.keys("0ciWnew\x1b");
        assert_eq!(editor.text(), "new");
        editor.keys("A a b c d e f\x1b02d3w");
        assert_eq!(editor.text(), "f");
    }

    #[test]
    fn linewise_highlight_includes_empty_rows() {
        let mut editor = Editor::new();
        editor.event(Event::Paste("first\n\nthird".into()));
        editor.keys("\x1bVk");
        let mut theme = naive_ui::Theme::default();
        theme.styles.entry("text.selected".into()).or_default().bg = Some([1, 2, 3]);
        let palette = Palette(theme.into());
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(10, 3)).unwrap();
        term.draw(|frame| {
            editor
                .vim
                .draw(frame, frame.area(), "", Some(Mode::Normal), &[], &palette);
        })
        .unwrap();
        let buffer = term.backend().buffer();
        assert_ne!(buffer[(8, 0)].bg, palette.bg("text.selected"));
        assert_eq!(buffer[(8, 1)].bg, palette.bg("text.selected"));
        assert_eq!(buffer[(8, 2)].bg, palette.bg("text.selected"));
    }

    #[test]
    fn visual_lines_swap_ends_and_share_the_line_register() {
        let mut editor = Editor::new();
        editor.event(Event::Paste("one\ntwo\nthree".into()));
        editor.keys("\x1bVko");
        assert_eq!(
            editor.vim.selection(editor.vim.cursor()),
            Some((4, 13, true))
        );
        editor.keys("d");
        assert_eq!(editor.text(), "one");
        editor.keys("p");
        assert_eq!(editor.text(), "one\ntwo\nthree");
        editor.keys("dgg");
        assert_eq!(editor.text(), "three");
        editor.keys("uggdj");
        assert_eq!(editor.text(), "three");
    }

    #[test]
    fn visual_and_pending_operators_share_text_objects() {
        let mut editor = Editor::new();
        editor.keys("try (one (🍊) two) now\x1b0wvi(cnew\x1b");
        assert_eq!(editor.text(), "try (new) now");
        editor.keys("da)");
        assert_eq!(editor.text(), "try  now");
        editor.keys("0viwy$viwp");
        assert_eq!(editor.text(), "try  try");
        editor.keys("0daw");
        assert_eq!(editor.text(), "try");
        editor.keys("A \"a\\\"b\"\x1bci\"c\x1b");
        assert_eq!(editor.text(), "try \"c\"");
        editor.keys("viw\x1b");
        assert!(!editor.vim.busy());
    }

    #[test]
    fn editing_does_not_cross_an_external_draft_replacement() {
        let mut editor = Editor::new();
        editor.keys("old prompt\x1bd");
        let session = editor.app.current().unwrap().id;
        editor.app.dispatch(Command::SetDraft {
            session,
            text: "new draft".into(),
        });
        editor.keys("wu");
        assert_eq!(editor.text(), "new draft");
        editor.keys("Ax");
        assert_eq!(editor.text(), "new draftx");
    }

    #[test]
    fn control_chord_sequences_work_from_normal_draft_and_leave_insert_ctrl_w_intact() {
        let mut editor = Editor::new();
        editor.app.keymap.set("<C-w>v", Some("quit")).unwrap();
        let dispatch = |editor: &mut Editor, event: Event| {
            editor.vim.sync(&editor.app.current().unwrap().draft);
            if editor.pending.prefix().is_empty()
                && let Some(edit) = editor.vim.handle(&mut editor.app, &editor.hits, &event)
            {
                if let Edit::Changed(cmd) = edit {
                    editor.app.dispatch(cmd);
                }
                return None;
            }
            input::command(&editor.app, &editor.hits, &mut editor.pending, &event)
        };
        editor.keys("one two");
        let cw = Event::Key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(dispatch(&mut editor, cw.clone()), None);
        assert!(editor.pending.prefix().is_empty());
        assert_eq!(editor.text(), "one ");

        editor.keys("\x1b");
        assert_eq!(dispatch(&mut editor, cw.clone()), None);
        assert_eq!(editor.pending.prefix(), "<C-w>");
        assert_eq!(
            dispatch(&mut editor, Event::Key(KeyEvent::from(KeyCode::Esc))),
            None
        );
        assert!(editor.pending.prefix().is_empty());
        assert_eq!(editor.text(), "one ");

        assert_eq!(dispatch(&mut editor, cw.clone()), None);
        assert_eq!(
            dispatch(&mut editor, Event::Key(KeyEvent::from(KeyCode::Char('v')))),
            Some(Command::Quit)
        );
        assert_eq!(editor.text(), "one ");

        editor.keys("dd");
        assert_eq!(editor.text(), "");
        assert_eq!(dispatch(&mut editor, cw), None);
        assert_eq!(
            dispatch(&mut editor, Event::Key(KeyEvent::from(KeyCode::Char('v')))),
            Some(Command::Quit)
        );
    }
}
