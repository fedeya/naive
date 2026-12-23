//! The buffer lives in the session. Cursor offsets below are UTF-8 grapheme boundaries.
use super::Edit;
use crate::{input::Hits, palette::Palette};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use naive_client::{App, Binding, Command, Float, FloatAction, Mode};
use ratatui::{Frame, layout::Rect, style::Stylize};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Default)]
struct State {
    text: String,
    at: usize,
}

#[derive(Default)]
pub struct Vim {
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
    inserting: bool,
    pending: String,
    count: usize,
    visual: Option<usize>,
    register: String,
    linewise: bool,
    top: usize,
    completion: usize,
}

fn prev(s: &str, i: usize) -> usize {
    s[..i]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(p, _)| p)
}

fn next(s: &str, i: usize) -> usize {
    i + s[i..].graphemes(true).next().map_or(0, str::len)
}

fn start(s: &str, i: usize) -> usize {
    s[..i].rfind('\n').map_or(0, |p| p + 1)
}

fn end(s: &str, i: usize) -> usize {
    s[i..].find('\n').map_or(s.len(), |p| i + p)
}

fn normal(s: &str, i: usize) -> usize {
    if i == end(s, i) && i > start(s, i) {
        prev(s, i)
    } else {
        i
    }
}

fn class(s: &str, i: usize) -> u8 {
    match s[i..].chars().next() {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

fn word_start(s: &str, mut i: usize) -> usize {
    let kind = class(s, i);
    while i > 0 && class(s, prev(s, i)) == kind {
        i = prev(s, i);
    }
    i
}

fn word_end(s: &str, mut i: usize) -> usize {
    let kind = class(s, i);
    while i < s.len() && class(s, i) == kind {
        i = next(s, i);
    }
    i
}

fn word(s: &str, i: usize, motion: char) -> usize {
    match motion {
        'b' => {
            let mut p = prev(s, i);
            while p > 0 && class(s, p) == 0 {
                p = prev(s, p);
            }
            word_start(s, p)
        }
        'e' => {
            let mut p = next(s, i);
            while p < s.len() && class(s, p) == 0 {
                p = next(s, p);
            }
            prev(s, word_end(s, p))
        }
        _ => {
            let mut p = word_end(s, i);
            while p < s.len() && class(s, p) == 0 {
                p = next(s, p);
            }
            p
        }
    }
}

fn vertical(s: &str, i: usize, down: bool) -> usize {
    let a = start(s, i);
    let b = end(s, i);
    let p = if down && b < s.len() {
        b + 1
    } else if !down && a > 0 {
        start(s, a - 1)
    } else {
        return i;
    };
    let count = s[a..i].graphemes(true).count();
    let last = end(s, p);
    s[p..last]
        .grapheme_indices(true)
        .nth(count)
        .map_or(last, |(j, _)| p + j)
}

fn repeat(mut i: usize, count: usize, motion: impl Fn(usize) -> usize) -> usize {
    for _ in 0..count {
        let next = motion(i);
        if i == next {
            break;
        }
        i = next;
    }
    i
}

impl Vim {
    pub fn completion_index(&self) -> Option<usize> {
        (self.state.at == self.state.text.len()).then_some(self.completion)
    }

    pub fn complete(&mut self, action: crate::completion::Action<'_>) -> Option<String> {
        match action {
            crate::completion::Action::Select(index) => self.completion = index,
            crate::completion::Action::Accept(text) if text != self.state.text => {
                // Undo should recover the prefix that opened the menu.
                self.inserting = false;
                self.replace(0, self.state.text.len(), text, false);
                return Some(self.state.text.clone());
            }
            _ => {}
        }
        None
    }

    pub fn visual(&self) -> bool {
        self.visual.is_some()
    }

    fn cancel(&mut self) {
        self.pending.clear();
        self.count = 0;
        self.visual = None;
    }

    pub fn sync(&mut self, text: &str) {
        if self.state.text != text {
            // Submission or an external edit starts a new undo history.
            *self = Self::default();
            self.state.text = text.into();
            self.state.at = text.len();
        }
    }

    fn replace(&mut self, from: usize, to: usize, text: &str, insert: bool) {
        if !self.inserting {
            if self.undo.len() == 100 {
                self.undo.remove(0);
            }
            self.undo.push(self.state.clone());
            self.redo.clear();
        }
        self.completion = 0;
        self.inserting = insert;
        let s = &mut self.state.text;
        s.replace_range(from..to, text);
        let after = from + text.len();
        // Splicing can join a combining mark or a ZWJ sequence across the edit.
        self.state.at = s
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|&i| i >= after)
            .unwrap_or(s.len());
    }

    /// Waiting for a motion or selecting, so the next key belongs to the editor.
    pub fn busy(&self) -> bool {
        self.visual() || self.count != 0 || !self.pending.is_empty()
    }

    /// Edit the active draft. Workspace keys pass through when Vim has no use for them.
    pub fn handle(&mut self, app: &App, hits: &Hits, event: &Event) -> Option<Edit> {
        use KeyCode::*;
        let draft = app.current()?;
        let insert = app.mode() == Mode::Insert;
        if let Event::Key(k) = event
            && k.kind != KeyEventKind::Release
            && let Char(c) = k.code
        {
            if k.modifiers == KeyModifiers::CONTROL
                && (hits.controls.contains(&(app.panel(), c))
                    || app
                        .keymap
                        .control(c)
                        .is_some_and(|action| !insert || matches!(action, Binding::Panel(_)))
                    || c == 'c')
            {
                self.cancel();
                return None;
            }
            if !insert && (k.modifiers - KeyModifiers::SHIFT).is_empty() && self.pending.is_empty()
            {
                if c == app.keymap.leader() {
                    self.inserting = false;
                    return None;
                }
                // Nothing to yank. Let the workspace use the key, for example to
                // approve a request right after sending a prompt.
                if c == 'y' && self.state.text.is_empty() {
                    self.cancel();
                    return None;
                }
            }
        }
        let editing = self.press(insert, true, event)?;
        let panel = app.panel();
        let entered = editing && !insert;
        Some(if draft.draft != self.state.text {
            let text = self.state.text.clone();
            let session = draft.id;
            Edit::Changed(if entered {
                Command::ChangeDraft {
                    panel,
                    session,
                    text,
                }
            } else {
                Command::SetDraft { session, text }
            })
        } else if entered {
            Edit::Changed(Command::EditField(panel))
        } else if insert && !editing {
            Edit::Changed(Command::Normal)
        } else {
            Edit::Cursor
        })
    }

    /// Edit the single line of a dialog.
    pub fn field(&mut self, float: &Float, event: &Event) -> Option<Edit> {
        let insert = float.mode == Mode::Insert;
        let editing = self.press(insert, false, event)?;
        if self.state.text.contains('\n') {
            // Put after dd adds a line in a draft. Here it stays on the only one.
            self.state.text.retain(|c| c != '\n');
            self.state.at = normal(&self.state.text, self.state.at.min(self.state.text.len()));
        }
        if editing == insert && self.state.text == float.text {
            return Some(Edit::Cursor);
        }
        Some(Edit::Changed(Command::Float(
            float.id(),
            FloatAction::Edit {
                text: self.state.text.clone(),
                mode: if editing { Mode::Insert } else { Mode::Normal },
            },
        )))
    }

    /// Apply one event. Returns whether the editor is inserting afterwards, or
    /// None for a key that it does not use.
    fn press(&mut self, insert: bool, multiline: bool, event: &Event) -> Option<bool> {
        use KeyCode::*;
        let s = &self.state.text;
        let i = if insert {
            self.state.at
        } else {
            normal(s, self.state.at)
        };
        match event {
            Event::Paste(value) if insert => {
                let clean = value
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .replace(|c: char| c.is_control() && !(multiline && c == '\n'), " ");
                self.replace(i, i, &clean, true);
                Some(true)
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let ctrl = k.modifiers == KeyModifiers::CONTROL;
                if insert {
                    match k.code {
                        Esc => {
                            self.state.at = if i > start(s, i) { prev(s, i) } else { i };
                            self.inserting = false;
                            return Some(false);
                        }
                        Enter
                            if multiline
                                && k.modifiers
                                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                        {
                            self.replace(i, i, "\n", true)
                        }
                        Char('n') if ctrl && multiline => self.replace(i, i, "\n", true),
                        Enter => {
                            self.inserting = false;
                            return None;
                        }
                        Left => self.state.at = prev(s, i),
                        Right => self.state.at = next(s, i),
                        Up | Down => self.state.at = vertical(s, i, k.code == Down),
                        Home => self.state.at = start(s, i),
                        End => self.state.at = end(s, i),
                        Backspace if i > 0 => self.replace(prev(s, i), i, "", true),
                        Delete if i < s.len() => self.replace(i, next(s, i), "", true),
                        Char('w') if ctrl => self.replace(word(s, i, 'b'), i, "", true),
                        Char('u') if ctrl => self.replace(start(s, i), i, "", true),
                        Char('a') if ctrl => self.state.at = start(s, i),
                        Char('e') if ctrl => self.state.at = end(s, i),
                        Char(c)
                            if !c.is_control()
                                && (k.modifiers - KeyModifiers::SHIFT).is_empty() =>
                        {
                            self.replace(i, i, &c.to_string(), true)
                        }
                        _ => {}
                    }
                    return Some(true);
                }
                self.inserting = false;
                let ch = match k.code {
                    Esc if self.busy() => {
                        self.cancel();
                        return Some(false);
                    }
                    Char('r') if ctrl => '\u{12}',
                    Char('o' | 'O') if !multiline => return None,
                    Char(c) if (k.modifiers - KeyModifiers::SHIFT).is_empty() => c,
                    Up => 'k',
                    Down => 'j',
                    Left => 'h',
                    Right => 'l',
                    Home => '0',
                    End => '$',
                    _ => {
                        self.cancel();
                        return None;
                    }
                };
                self.state.at = i;
                let editing = self.action(ch)?;
                if !editing {
                    self.state.at = normal(&self.state.text, self.state.at);
                }
                Some(editing)
            }
            Event::Mouse(_) | Event::FocusLost => {
                self.cancel();
                None
            }
            _ => None,
        }
    }

    // A local operator consumes its motion before the global keymap sees it.
    fn action(&mut self, ch: char) -> Option<bool> {
        if let Some(n) = ch.to_digit(10)
            && (self.count > 0 || n > 0)
        {
            self.count = (self.count * 10 + n as usize).min(9999);
            return Some(false);
        }
        let prefix = std::mem::take(&mut self.pending);
        let count = std::mem::take(&mut self.count).max(1);
        let s = &self.state.text;
        let i = self.state.at;
        let a = start(s, i);
        let b = end(s, i);
        let first = b - s[a..b].trim_start().len();
        if let Some(origin) = self.visual {
            match ch {
                'v' => {
                    self.visual = None;
                    return Some(false);
                }
                'd' | 'x' | 'c' | 'y' | 's' => {
                    self.visual = None;
                    let from = origin.min(i);
                    let to = next(s, origin.max(i));
                    self.register = s[from..to].into();
                    self.linewise = false;
                    if ch == 'y' {
                        self.state.at = from;
                        return Some(false);
                    }
                    let change = matches!(ch, 'c' | 's');
                    self.replace(from, to, "", change);
                    return Some(change);
                }
                'h' | 'j' | 'k' | 'l' | 'w' | 'b' | 'e' | '0' | '^' | '$' | 'g' | 'G' => {}
                _ => return Some(false),
            }
        }
        if prefix == "g" {
            if ch == 'g' {
                self.state.at = 0;
            }
            return Some(false);
        }
        if let Some(op) = prefix.chars().next() {
            if prefix.len() == 1 && ch == 'i' {
                self.count = count;
                self.pending = prefix;
                self.pending.push(ch);
                return Some(false);
            }
            let line = op == ch && prefix.len() == 1;
            let (mut from, mut to) = match ch {
                'w' if prefix.ends_with('i') => (word_start(s, i), word_end(s, i)),
                _ if prefix.ends_with('i') => return Some(false),
                _ if line => (a, repeat(b, count - 1, |p| end(s, next(s, p)))),
                'w' if op == 'c' && class(s, i) != 0 => {
                    let last = repeat(i, count - 1, |p| word(s, p, 'w'));
                    (i, word_end(s, last))
                }
                'w' => (i, repeat(i, count, |p| word(s, p, 'w'))),
                'b' => (repeat(i, count, |p| word(s, p, 'b')), i),
                'e' => (i, next(s, repeat(i, count, |p| word(s, p, 'e')))),
                '0' => (a, i),
                '$' => (i, b),
                'h' => (prev(s, i).max(a), i),
                'l' => (i, next(s, i).min(b)),
                _ => return Some(false),
            };
            self.register = s[from..to].into();
            self.linewise = line;
            if op == 'y' {
                return Some(false);
            }
            if line && op == 'd' {
                if to < s.len() {
                    to += 1;
                } else {
                    from = from.saturating_sub(1);
                }
            }
            self.replace(from, to, "", op == 'c');
            return Some(op == 'c');
        }
        match ch {
            'v' => self.visual = Some(i),
            'h' => self.state.at = repeat(i, count, |p| prev(s, p).max(a)),
            'l' => self.state.at = repeat(i, count, |p| next(s, p).min(b)),
            'j' | 'k' => self.state.at = repeat(i, count, |p| vertical(s, p, ch == 'j')),
            '0' => self.state.at = a,
            '^' => self.state.at = first,
            '$' => self.state.at = b,
            'G' => self.state.at = start(s, s.len()),
            'w' | 'b' | 'e' => self.state.at = repeat(i, count, |p| word(s, p, ch)),
            'g' | 'd' | 'c' | 'y' => {
                self.pending.push(ch);
                self.count = if count == 1 { 0 } else { count };
            }
            'i' | 'a' | 'I' | 'A' => {
                self.state.at = match ch {
                    'a' => next(s, i).min(b),
                    'A' => b,
                    'I' => first,
                    _ => i,
                };
                return Some(true);
            }
            'o' | 'O' => {
                let pos = if ch == 'o' { b } else { a };
                self.replace(pos, pos, "\n", true);
                if ch == 'O' {
                    self.state.at = a;
                }
                return Some(true);
            }
            'x' | 's' | 'D' | 'C' => {
                let to = if matches!(ch, 'D' | 'C') {
                    b
                } else {
                    repeat(i, count, |p| next(s, p).min(b))
                };
                let change = matches!(ch, 's' | 'C');
                if to > i {
                    self.register = s[i..to].into();
                    self.linewise = false;
                    self.replace(i, to, "", change);
                }
                return Some(change);
            }
            'p' | 'P' => {
                if self.linewise {
                    if ch == 'p' {
                        self.replace(b, b, &format!("\n{}", self.register), false);
                        self.state.at = b + 1;
                    } else {
                        self.replace(a, a, &format!("{}\n", self.register), false);
                        self.state.at = a;
                    }
                } else if !self.register.is_empty() {
                    let pos = if ch == 'p' { next(s, i).min(b) } else { i };
                    self.replace(pos, pos, &self.register.clone(), false);
                    self.state.at = prev(&self.state.text, self.state.at);
                }
            }
            'u' | '\u{12}' => {
                let (src, dst) = if ch == 'u' {
                    (&mut self.undo, &mut self.redo)
                } else {
                    (&mut self.redo, &mut self.undo)
                };
                if let Some(old) = src.pop() {
                    dst.push(std::mem::replace(&mut self.state, old));
                }
            }
            _ => return None,
        }
        Some(false)
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        hint: &str,
        focused: bool,
        insert: bool,
        palette: &Palette,
    ) {
        if area.is_empty() {
            return;
        }
        if !focused || !insert {
            self.completion = 0;
        }
        if !focused || insert {
            self.cancel();
        }
        if !focused {
            self.inserting = false;
        }
        let s = &self.state.text;
        let at = if insert {
            self.state.at
        } else {
            normal(s, self.state.at)
        };
        let width = usize::from(area.width);
        let lines: Vec<_> = naive_ui::draft_rows(s, area.width).collect();
        let row = lines
            .partition_point(|&(begin, _)| begin <= at)
            .saturating_sub(1);
        let cursor = (row, s[lines[row].0..at].width());
        let h = usize::from(area.height);
        self.top = self
            .top
            .min(cursor.0)
            .min(lines.len().saturating_sub(h))
            .max((cursor.0 + 1).saturating_sub(h));
        if s.is_empty() {
            frame.render_widget(hint.fg(palette.fg("muted")), area);
        }
        for ((begin, line), row) in lines.into_iter().skip(self.top).zip(area.rows()) {
            frame.render_widget(line.fg(palette.fg("text")), row);
            if let Some(origin) = self.visual {
                let a = origin.min(at).max(begin);
                let b = next(s, origin.max(at)).min(begin + line.len());
                if a < b {
                    let left = s[begin..a].width().min(width);
                    let right = left + s[a..b].width();
                    for col in left..right.min(width) {
                        frame.buffer_mut()[(row.x + col as u16, row.y)]
                            .set_bg(palette.bg("selected"));
                    }
                }
            }
        }
        if focused {
            let pos = (
                area.x + cursor.1.min(width - 1) as u16,
                area.y + (cursor.0 - self.top) as u16,
            );
            if insert {
                frame.set_cursor_position(pos);
            } else {
                frame.buffer_mut()[pos]
                    .set_bg(if self.visual() {
                        palette.fg("visual")
                    } else {
                        palette.fg("normal")
                    })
                    .set_fg(ratatui::style::Color::Black);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input;
    use crossterm::event::KeyEvent;
    use naive_client::{Msg, PendingKeys};

    struct Editor {
        app: App,
        vim: Vim,
        hits: Hits,
        pending: PendingKeys,
    }

    impl Editor {
        fn new() -> Self {
            let mut app = App::default();
            app.open("/work".into());
            let session = app.current().unwrap().id;
            let id = app.panels.draft("test", "Prompt".into(), session);
            app.panels.retain_views(|_| true);
            app.dispatch(Command::EditField(id));
            let mut hits = Hits {
                vim: Some(id),
                ..Default::default()
            };
            hits.panels.push((id, Rect::new(0, 10, 50, 4)));
            hits.panels
                .push((app.panels.transcript(), Rect::new(0, 0, 50, 10)));
            Self {
                app,
                vim: Vim::default(),
                hits,
                pending: PendingKeys::default(),
            }
        }

        fn event(&mut self, event: Event) {
            self.vim.sync(&self.app.current().unwrap().draft);
            let command = match self.vim.handle(&self.app, &self.hits, &event) {
                Some(Edit::Changed(c)) => Some(c),
                Some(Edit::Cursor) => None,
                None => input::command(&self.app, &self.hits, &mut self.pending, &event),
            };
            if let Some(cmd) = command {
                let update = self.app.update(Msg::Command(cmd));
                assert_eq!(update.effect, naive_client::Effect::None);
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
    fn approval_keys_work_from_an_empty_prompt_and_yank_text_otherwise() {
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
            match editor.vim.handle(&editor.app, &editor.hits, &event) {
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
}
