//! The buffer lives in the session. Cursor offsets below are UTF-8 grapheme boundaries.
mod block;
mod replay;

use naive_ui::vim::{
    self, Source, class, end, next, object, prev, repeat, start, word_end, word_motion,
};

use naive_client::modal::{self, Op, Shape as Kind, Surface, Target};

use super::Edit;
use crate::{input::Hits, palette::Palette};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use naive_client::{App, Binding, Command, Float, FloatAction, Mode};

use naive_ui::{Conceal, DraftCursor};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
};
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
    stream: Option<Box<dyn modal::TextStream>>,
    binding: Option<Binding>,
    grammar: Option<std::rc::Rc<dyn naive_client::Modal>>,
    session: Option<usize>,
    revision: u64,
    replaying: bool,
    command: Option<Command>,
    copied: Option<(usize, usize)>,
    copy_register: Option<char>,
    find: Option<(char, char)>,
    goal: Option<(bool, usize)>,
    layout: Option<std::rc::Rc<naive_ui::DraftLayout>>,
    replacing: bool,
    changes: replay::Changes,
    visual: Option<(usize, Kind)>,
    block_insert: Option<block::Insert>,
    register: String,
    register_kind: Kind,
    top: usize,
    completion: usize,
}

fn boundary_at_or_after(s: &str, offset: usize) -> usize {
    let start = s.floor_boundary(offset);
    if start < offset {
        next(s, start)
    } else {
        start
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

impl Vim {
    pub fn completion_index(&self) -> Option<usize> {
        (self.state.at == self.state.text.len()).then_some(self.completion)
    }

    pub fn complete(&mut self, action: crate::completion::Action<'_>) -> Option<String> {
        match action {
            crate::completion::Action::Select(index) => self.completion = index,
            crate::completion::Action::Accept(text) if text != self.state.text => {
                self.replace_draft(text);
                return Some(self.state.text.clone());
            }
            _ => {}
        }
        None
    }

    pub(super) fn replace_draft(&mut self, text: &str) {
        self.cancel();
        self.inserting = false;
        self.block_insert = None;
        self.replacing = false;
        self.replace(0, self.state.text.len(), text, false);
    }

    pub fn visual(&self) -> bool {
        self.visual.is_some()
    }

    pub fn effective_mode(&self, mode: naive_ui::EffectiveMode) -> naive_ui::EffectiveMode {
        use naive_ui::EffectiveMode::*;
        match mode {
            Insert | Normal if self.replacing => Replace,
            Normal => self.visual.map_or(Normal, |(_, kind)| Visual(kind)),
            _ => mode,
        }
    }

    fn cancel(&mut self) {
        self.pending.clear();
        self.stream = None;
        self.visual = None;
    }

    pub fn sync(&mut self, text: &str) {
        if text == self.state.text
            && let Some(cmd) = self.stream.as_mut().and_then(|s| s.take_motion())
        {
            if self.execute(&cmd).is_none() {
                self.reset_keys();
            } else if self.visual() {
                self.changes.recording.push(replay::Recorded::Local(cmd));
            }
        }
        if self.state.text != text {
            *self = Self::default();
            self.state.text = text.into();
            self.state.at = text.len();
        }
    }

    fn replace(&mut self, from: usize, to: usize, text: &str, insert: bool) {
        self.layout = None;
        self.changes.edited |= &self.state.text[from..to] != text;
        if !self.inserting {
            if self.undo.len() == naive_client::UNDO_LIMIT {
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
        self.state.at = boundary_at_or_after(s, after);
    }

    /// Waiting for a motion or selecting, so the next key belongs to the editor.
    pub fn hint(&self) -> Option<(String, bool)> {
        self.stream.as_ref()?.hint()
    }
    pub fn queued(&self) -> Option<char> {
        self.stream.as_ref()?.queued()
    }
    pub fn reset_keys(&mut self) {
        self.stream = None;
        self.pending.clear();
    }
    pub fn busy(&self) -> bool {
        self.visual()
            || !self.pending.is_empty()
            || self
                .stream
                .as_ref()
                .is_some_and(|s| s.pending() && s.queued().is_none())
    }

    /// Edit the active draft. Workspace keys pass through when Vim has no use for them.
    pub fn handle(&mut self, app: &App, hits: &Hits, event: &Event) -> Option<Edit> {
        use KeyCode::*;
        let draft = app.current()?;
        self.grammar = app.keymap.modal.clone();
        self.session = Some(draft.id.index() + 1);
        self.revision = draft.draft_revision();
        let insert = app.mode() == Mode::Insert;
        if let Event::Key(k) = event
            && k.kind != KeyEventKind::Release
            && ((!insert
                && k.code == Tab
                && k.modifiers.is_empty()
                && !self.busy()
                && app.keymap.has_control('i'))
                || crate::input::control_char(*k).is_some_and(|c| {
                    (insert && hits.controls.contains(&(app.panel(), c)))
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
        let mut editing = self.press(insert, true, event)?;
        while editing && let Some(ch) = self.stream.as_mut().and_then(|s| s.pop_literal()) {
            let key = match ch {
                '\x1b' => Esc.into(),
                '\r' | '\n' => crossterm::event::KeyEvent::new(Char('n'), KeyModifiers::CONTROL),
                _ => Char(ch).into(),
            };
            editing = self.press(true, true, &Event::Key(key))?;
        }
        if let Some(action) = self.binding.take() {
            return Some(
                crate::input::binding_command(app, hits, action)
                    .map_or(Edit::Cursor, Edit::Changed),
            );
        }
        if let Some(cmd) = self.command.take() {
            return Some(Edit::Changed(cmd));
        }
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
        let editing = self.press(insert, float.multiline, event)?;
        if !float.multiline && self.state.text.contains('\n') {
            let removed = self.state.text[..self.state.at].matches('\n').count();
            self.state.text.retain(|c| c != '\n');
            let at = boundary_at_or_after(&self.state.text, self.state.at - removed);
            self.state.at = self.state.text.normal(at);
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
    fn apply_key(&mut self, insert: bool, multiline: bool, event: &Event) -> Option<bool> {
        use KeyCode::*;
        if insert && self.block_insert.is_some() && self.block_input(event) {
            return Some(true);
        }
        let s = &self.state.text;
        let i = if insert {
            self.state.at
        } else {
            s.normal(self.state.at)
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
                            self.block_insert = None;
                            self.replacing = false;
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
                        Char('w') if ctrl => {
                            self.replace(vim::word(s.as_str(), i, 'b'), i, "", true)
                        }
                        Char('u') if ctrl => self.replace(start(s, i), i, "", true),
                        Char('a') if ctrl => self.state.at = start(s, i),
                        Char('e') if ctrl => self.state.at = end(s, i),
                        Char(c)
                            if !c.is_control()
                                && (k.modifiers - KeyModifiers::SHIFT).is_empty() =>
                        {
                            let to = if self.replacing {
                                next(s, i).min(end(s, i))
                            } else {
                                i
                            };
                            self.replace(i, to, &c.to_string(), true)
                        }
                        _ => {}
                    }
                    return Some(true);
                }
                self.inserting = false;
                let ch = match k.code {
                    Esc if self.busy() => '\x1b',
                    Tab if multiline && k.modifiers.is_empty() && self.busy() => '\t',
                    Char('v') if ctrl && multiline => '\x16',
                    Char('r') if ctrl => '\u{12}',
                    Char('o' | 'O') if !multiline && !self.busy() => return None,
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
                    self.state.at = self.state.text.normal(self.state.at);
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

    fn selection(&self, at: usize) -> Option<(usize, usize, bool)> {
        let (origin, line) = self.visual?;
        let s = &self.state.text;
        let range = s.visual(origin, at, line).span;
        Some((range.start, range.end, line == Kind::Line))
    }

    fn operate(&mut self, op: char, mut from: usize, mut to: usize, line: bool) -> bool {
        let s = &self.state.text;
        self.copied = Some((from, to));
        self.register = s[from..to].into();
        self.register_kind = if line { Kind::Line } else { Kind::Character };
        if op == 'y' {
            self.state.at = from;
            return false;
        }
        let change = matches!(op, 'c' | 's');
        if line && !change {
            if to < s.len() {
                to += 1;
            } else {
                from = from.saturating_sub(1);
            }
        }
        self.replace(from, to, "", change);
        change
    }

    pub fn set_grammar(&mut self, map: &naive_client::Keymap) {
        self.grammar = map.modal.clone();
    }

    fn action(&mut self, ch: char) -> Option<bool> {
        let grammar = self.grammar.clone()?;
        let surface = if self.session.is_none() {
            Surface::Field
        } else {
            Surface::Draft {
                empty: self.state.text.is_empty(),
            }
        };
        let mode = self
            .visual
            .map_or(modal::Mode::Normal, |(_, shape)| modal::Mode::Visual(shape));
        let cmd = if self.session.is_some() && !self.replaying {
            let stream = self.stream.get_or_insert_with(|| grammar.clone().stream());
            let view = modal::TextView::Draft {
                revision: self.revision,
                text: &self.state.text,
                cursor: self.state.at,
                anchor: self.visual.map(|v| v.0),
            };
            match stream.key(view, mode, ch) {
                Ok(modal::Step::Pending(_)) => return Some(false),
                Ok(modal::Step::Pass) => return None,
                Ok(modal::Step::Binding(action)) => {
                    self.binding = Some(action);
                    return Some(false);
                }
                Ok(modal::Step::Action(cmd)) if cmd.action == Op::Ignore => return Some(false),
                Ok(modal::Step::Action(cmd)) if matches!(cmd.target, Target::Deferred(_)) => {
                    self.command = Some(Command::Modal(cmd, None));
                    return Some(false);
                }
                Ok(modal::Step::Action(cmd)) => {
                    self.changes
                        .recording
                        .push(replay::Recorded::Local(cmd.clone()));
                    cmd
                }
                Err(error) => {
                    self.command = Some(Command::ModalError(error));
                    return Some(false);
                }
            }
        } else {
            match modal::feed(&mut self.pending, ch, |keys| {
                grammar.parse(surface, keys, mode)
            }) {
                Ok(Some(cmd)) if matches!(cmd.action, Op::Pending(_) | Op::Ignore) => {
                    return Some(false);
                }
                Ok(Some(cmd)) => cmd,
                Ok(None) => return None,
                Err(error) => {
                    self.command = Some(Command::ModalError(error));
                    return Some(false);
                }
            }
        };
        self.copied = None;
        self.copy_register = cmd.register;
        if let Some(session) = self.session
            && !self.replaying
        {
            if matches!(cmd.action, Op::Put | Op::Before) {
                match grammar.read(cmd.register) {
                    Ok(Some(value)) => {
                        self.register_kind = match value.kind.as_str() {
                            "character" => Kind::Character,
                            "line" => Kind::Line,
                            "block" => Kind::Block,
                            _ => {
                                self.command = Some(Command::Modal(cmd, None));
                                self.cancel();
                                return Some(false);
                            }
                        };
                        self.register = value.text;
                    }
                    Ok(None) => {
                        self.reset_keys();
                        return Some(false);
                    }
                    Err(error) => {
                        self.reset_keys();
                        self.command = Some(Command::ModalError(error));
                        return Some(false);
                    }
                }
            }
            let Some(editing) = self.execute(&cmd) else {
                self.reset_keys();
                self.changes.recording.pop();
                return Some(false);
            };
            if self.copied.is_some() {
                let kind = match self.register_kind {
                    Kind::Character => "character",
                    Kind::Line => "line",
                    Kind::Block => "block",
                };
                let value = naive_client::TextSelection {
                    text: self.register.clone(),
                    kind: kind.into(),
                };
                if matches!(cmd.action, Op::Operator | Op::Callback) {
                    let mut cmd = cmd;
                    cmd.span = self.copied;
                    self.command = Some(Command::Modal(cmd, Some(value)));
                } else if let Err(error) = grammar.write(self.copy_register, value.clone(), session)
                {
                    self.reset_keys();
                    self.command = Some(Command::ModalError(error));
                } else if cmd.action == Op::Yank {
                    self.command = Some(Command::Modal(cmd, Some(value)));
                }
            }
            Some(editing)
        } else {
            self.execute(&cmd)
        }
    }

    fn execute(&mut self, cmd: &naive_client::ModalAction) -> Option<bool> {
        let count = cmd.count.max(1);
        if count > 1 && matches!(cmd.action, Op::Put | Op::Before) {
            let text = match self.register_kind {
                Kind::Character => self.register.repeat(count),
                Kind::Line => vec![self.register.as_str(); count].join("\n"),
                Kind::Block => self
                    .register
                    .split('\n')
                    .map(|row| row.repeat(count))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let previous = std::mem::replace(&mut self.register, text);
            let result = self.apply_action(cmd, count);
            self.register = previous;
            return result;
        }
        self.apply_action(cmd, count)
    }

    fn apply_action(&mut self, cmd: &naive_client::ModalAction, count: usize) -> Option<bool> {
        let at = self.state.at;
        if self.visual()
            && let Some(layout) = &self.layout
            && let Some(layout) = layout.revealed(&self.state.text, at)
        {
            self.layout = Some(std::rc::Rc::new(layout));
        }
        let target = cmd.target.primitive();
        let action = cmd.action;
        if action != Op::Move {
            self.goal = None;
        }
        let operation = match action {
            Op::Yank | Op::Operator | Op::Callback => Some('y'),
            Op::Delete => Some('d'),
            Op::Change => Some('c'),
            _ => None,
        };
        if let Target::Span { first, last, .. } = cmd.target {
            let s = self.state.text.as_str();
            if [first, last].iter().any(|&p| s.floor_boundary(p) != p) {
                self.command = Some(Command::ModalError("Mapping splits a grapheme".into()));
                return None;
            }
            let mut cursor = vim::Cursor {
                at,
                ..Default::default()
            };
            let range = s.resolve(&mut cursor, cmd)?;
            if action == Op::Select || range.shape == Kind::Block && operation.is_some() {
                self.visual = Some((range.span.start, range.shape));
                self.state.at = if range.shape == Kind::Block && range.span.end > range.span.start {
                    if range.span.end == start(s, range.span.end) {
                        range.span.end
                    } else {
                        prev(s, range.span.end)
                    }
                } else {
                    cursor.at
                };
                if let Some(op) = operation {
                    self.visual = None;
                    return Some(self.block_action(op, range.span.start));
                }
                return Some(false);
            }
        }
        if let Some((origin, kind)) = self.visual {
            if action == Op::Swap {
                self.visual = Some((at, kind));
                self.state.at = origin;
                return Some(false);
            }
            if action == Op::Select {
                let (from, to) = self.text_object(cmd).filter(|(a, b)| a < b)?;
                self.visual = Some((from, Kind::Character));
                self.state.at = prev(&self.state.text, to);
                return Some(false);
            }
            let op = match action {
                Op::Put | Op::Before => Some('p'),
                Op::Edit if target == "block_insert" && kind == Kind::Block => Some('I'),
                Op::Edit if target == "block_append" && kind == Kind::Block => Some('A'),
                _ => operation,
            };
            if let Some(op) = op {
                let (from, to, line) = self.selection(at)?;
                self.visual = None;
                if kind == Kind::Block {
                    return Some(self.block_action(op, origin));
                }
                if op == 'p' {
                    if self.register_kind == Kind::Line || !self.register.is_empty() {
                        self.replace(from, to, &self.register.clone(), false);
                        self.state.at = prev(&self.state.text, self.state.at);
                    }
                    return Some(false);
                }
                return Some(self.operate(op, from, to, line));
            }
        }
        if matches!(action, Op::End | Op::Cancel) {
            self.visual = None;
            return Some(false);
        }
        if let Op::Begin(kind) = action {
            self.visual = Some((self.visual.map_or(at, |(origin, _)| origin), kind));
            return Some(false);
        }
        if target == "replace_char" {
            return self.replace_char(cmd.argument?, count);
        }
        if operation.is_some() || action == Op::Move {
            let s = self.state.text.as_str();
            if let Some(op) = operation {
                if matches!(cmd.target, Target::Object(_) | Target::Mapping(_)) {
                    let (a, b) = self.text_object(cmd)?;
                    return Some(self.operate(op, a, b, false));
                }
                if op == 'c' && matches!(target, "word" | "WORD") && class(s, at) != 0 {
                    let last = word_motion(s, at, target, count - 1)?;
                    return Some(self.operate(op, at, word_end(s, last, target == "WORD"), false));
                }
            }
            let mut cursor = vim::Cursor {
                at,
                display_row: None,
                goal: self.goal,
                find: self.find,
                layout: self.layout.as_deref(),
                page: None,
            };
            let range = s.resolve(&mut cursor, cmd);
            self.find = cursor.find;
            let range = range?;
            if let Some(op) = operation {
                if range.span.is_empty() && range.shape == Kind::Character {
                    return None;
                }
                return Some(self.operate(
                    op,
                    range.span.start,
                    range.span.end,
                    range.shape == Kind::Line,
                ));
            }
            self.goal = cursor.goal;
            self.state.at = cursor.at;
            return Some(false);
        }
        self.normal_action(
            match action {
                Op::Put => "put",
                Op::Before => "before",
                Op::Repeat => "repeat",
                _ => target,
            },
            count,
        )
    }

    fn text_object(&mut self, cmd: &naive_client::ModalAction) -> Option<(usize, usize)> {
        let count = cmd.count.max(1);
        let s = &self.state.text;
        if matches!(cmd.target, Target::Object(_) | Target::Mapping(_)) {
            let boundary = |index| s.floor_boundary(index) == index;
            match self
                .grammar
                .as_ref()?
                .range(cmd, s, self.state.at, self.visual.map(|(a, _)| a))
            {
                Ok(Some((a, b))) if boundary(a) && boundary(b) => return Some((a, b)),
                Ok(None) => return None,
                Ok(Some(_)) => {
                    self.command = Some(Command::ModalError("Text object splits a grapheme".into()))
                }
                Err(error) => self.command = Some(Command::ModalError(error)),
            }
            return None;
        }
        let (kind, key) = cmd.target.primitive().split_once(':')?;
        object(
            s.as_str(),
            self.state.at,
            kind == "around",
            key.chars().next()?,
            count,
        )
    }

    fn replace_char(&mut self, ch: char, count: usize) -> Option<bool> {
        let s = &self.state.text;
        let i = self.state.at;
        let b = end(s, i);
        if ch.is_control() {
            return None;
        }
        if let Some((origin, kind)) = self.visual {
            let ranges = if kind == Kind::Block {
                block::ranges(s, origin, i)
            } else {
                let (from, to, _) = self.selection(i)?;
                std::iter::once(from..to).collect()
            };
            self.visual = None;
            let from = ranges[0].start;
            let mut last = from;
            let mut text = String::new();
            for range in ranges {
                text.push_str(&s[last..range.start]);
                last = range.end;
                text.extend(
                    s[range]
                        .graphemes(true)
                        .map(|g| if g == "\n" { '\n' } else { ch }),
                );
            }
            self.replace(from, last, &text, false);
            self.state.at = self.state.text.floor_boundary(from);
        } else if let Some((pos, g)) = s[i..b].grapheme_indices(true).nth(count - 1) {
            self.replace(i, i + pos + g.len(), &ch.to_string().repeat(count), false);
            self.state.at = prev(&self.state.text, self.state.at);
        } else {
            return None;
        }
        Some(false)
    }

    fn normal_action(&mut self, ch: &str, count: usize) -> Option<bool> {
        let s = &self.state.text;
        let i = self.state.at;
        let a = start(s, i);
        let b = end(s, i);
        let first = b - s[a..b].trim_start().len();
        match ch {
            "repeat" => self.repeat_change(self.session.is_some())?,
            "insert" | "append" | "first_insert" | "end_insert" => {
                self.state.at = match ch {
                    "append" => next(s, i).min(b),
                    "end_insert" => b,
                    "first_insert" => s.floor_boundary(first),
                    _ => i,
                };
                return Some(true);
            }
            "below" | "above" => {
                let pos = if ch == "below" { b } else { a };
                self.replace(pos, pos, "\n", true);
                if ch == "above" {
                    self.state.at = a;
                }
                return Some(true);
            }
            "replace" => {
                self.replacing = true;
                return Some(true);
            }
            "backspace" => {
                let from = repeat(i, count, |p| prev(s, p).max(a));
                if from == i {
                    return None;
                }
                self.operate('d', from, i, false);
            }
            "join" if b < s.len() => {
                let to = end(s, b + 1);
                let trimmed = s[b + 1..to].trim_start();
                let space = if trimmed.is_empty() || b == a || s[..b].ends_with(char::is_whitespace)
                {
                    ""
                } else {
                    " "
                };
                self.replace(b, to - trimmed.len(), space, false);
                self.state.at = self.state.text.floor_boundary(b);
            }
            "case" => {
                let to = repeat(i, count, |p| next(s, p).min(b));
                let text: String = s[i..to]
                    .chars()
                    .map(|c| {
                        if c.is_lowercase() {
                            c.to_uppercase().to_string()
                        } else {
                            c.to_lowercase().to_string()
                        }
                    })
                    .collect();
                self.replace(i, to, &text, false);
            }
            "cut" | "substitute" | "cut_end" | "change_end" => {
                let to = if matches!(ch, "cut_end" | "change_end") {
                    b
                } else {
                    repeat(i, count, |p| next(s, p).min(b))
                };
                let change = matches!(ch, "substitute" | "change_end");
                if to > i {
                    self.copied = Some((i, to));
                    self.register = s[i..to].into();
                    self.register_kind = Kind::Character;
                    self.replace(i, to, "", change);
                } else if !change {
                    return None;
                }
                return Some(change);
            }
            "put" | "before" => {
                if self.register_kind == Kind::Block {
                    self.put_block(ch == "put");
                } else if self.register_kind == Kind::Line {
                    if ch == "put" {
                        self.replace(b, b, &format!("\n{}", self.register), false);
                        self.state.at = b + 1;
                    } else {
                        self.replace(a, a, &format!("{}\n", self.register), false);
                        self.state.at = a;
                    }
                } else if !self.register.is_empty() {
                    let pos = if ch == "put" { next(s, i).min(b) } else { i };
                    self.replace(pos, pos, &self.register.clone(), false);
                    self.state.at = prev(&self.state.text, self.state.at);
                }
            }
            "undo" | "redo" => {
                let (src, dst) = if ch == "undo" {
                    (&mut self.undo, &mut self.redo)
                } else {
                    (&mut self.redo, &mut self.undo)
                };
                dst.push(std::mem::replace(&mut self.state, src.pop()?));
            }
            _ => return None,
        }
        Some(false)
    }

    pub fn draft_cursor(&self, mode: Option<Mode>) -> DraftCursor {
        match mode {
            None => DraftCursor::Inactive,
            Some(Mode::Insert) => DraftCursor::At(self.state.at),
            Some(_) if self.visual() => {
                DraftCursor::Selecting(self.state.text.normal(self.state.at))
            }
            Some(_) => DraftCursor::At(self.state.text.normal(self.state.at)),
        }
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
        if area.is_empty() {
            return None;
        }
        let focused = mode.is_some();
        let insert = mode == Some(Mode::Insert);
        if !focused || !insert {
            self.completion = 0;
        }
        if !focused || insert {
            self.cancel();
        }
        if !focused || !insert {
            self.replacing = false;
            self.block_insert = None;
        }
        if !focused {
            self.inserting = false;
        }
        let cursor = self.draft_cursor(mode);
        let layout = std::rc::Rc::new(cursor.layout(&self.state.text, conceal, area.width));
        self.layout = Some(layout.clone());
        let s = layout.text(&self.state.text);
        let at = layout.at;
        let width = usize::from(area.width);
        let lines = &layout.rows;
        let row = lines
            .partition_point(|range| range.start <= at)
            .saturating_sub(1);
        let cursor = (row, s[lines[row].start..at].width());
        let h = usize::from(area.height);
        self.top = self
            .top
            .min(cursor.0)
            .min(lines.len().saturating_sub(h))
            .max((cursor.0 + 1).saturating_sub(h));
        if self.state.text.is_empty() {
            for ((_, line), row) in naive_ui::draft_rows(hint, area.width).zip(area.rows()) {
                frame.render_widget(line.fg(palette.fg("muted")), row);
            }
        }
        let selection = self.selection(at);
        let block = self
            .visual
            .and_then(|(origin, kind)| (kind == Kind::Block).then(|| block::ranges(s, origin, at)));
        for (range, row) in lines.iter().skip(self.top).zip(area.rows()) {
            let begin = range.start;
            let line = &s[range.clone()];
            frame.render_widget(line.fg(palette.fg("text")), row);
            let selected = if let Some(ranges) = &block {
                let index = ranges.partition_point(|r| r.end < begin);
                ranges.get(index).map(|r| (r.start, r.end, false))
            } else {
                selection
            };
            if let Some((from, to, linewise)) = selected {
                let a = from.max(begin);
                let b = to.min(begin + line.len());
                let columns = if linewise && (from..=to).contains(&begin) {
                    0..width
                } else if a < b {
                    let left = s[begin..a].width().min(width);
                    left..(left + s[a..b].width()).min(width)
                } else {
                    continue;
                };
                for col in columns {
                    palette.select(&mut frame.buffer_mut()[(row.x + col as u16, row.y)]);
                }
            }
        }
        if focused {
            let pos = (
                area.x + cursor.1.min(width - 1) as u16,
                area.y + (cursor.0 - self.top) as u16,
            );
            if insert {
                return Some(pos.into());
            }
            frame.buffer_mut()[pos]
                .set_bg(if self.visual() {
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
                vim: Some(id),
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
            self.vim.layout = Some(std::rc::Rc::new(cursor.layout(
                &self.vim.state.text,
                &[],
                self.hits.panels[0].1.width,
            )));
            let command = match self.vim.handle(&self.app, &self.hits, &event) {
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
            assert_eq!(editor.vim.register, register);
            assert!(!editor.vim.visual());
        }
    }

    #[test]
    fn draft_display_row_motions_share_operator_ranges_and_repeat() {
        let mut editor = Editor::new();
        editor.keys("界abcde123\x1b0");
        editor.hits.panels[0].1.width = 5;
        editor.keys("ygj");
        assert_eq!(editor.vim.register, "界ab");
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
            assert_eq!(editor.vim.state.at, "👩‍💻".len());
            editor.event(Event::Key(KeyEvent::from(KeyCode::Backspace)));
            assert_eq!(editor.text(), "👩💻\n👩💻");
            assert_eq!(editor.vim.state.at, "👩".len());
            editor.keys("\u{200d}\x1b");
            assert_eq!(editor.vim.state.at, 0);
            editor.keys("u");
            assert_eq!(editor.text(), original);
            editor.control('r');
            editor.keys("vy");
            assert_eq!(editor.vim.register, "👩‍💻");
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
            assert_eq!(editor.vim.state.at, 0);
            editor.keys("vy");
            assert_eq!(editor.vim.register, joined);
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
            editor.vim.selection(editor.vim.state.at),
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
        editor
            .app
            .keymap
            .set("<C-w>v", Some("projects.pick"))
            .unwrap();
        let dispatch = |editor: &mut Editor, event: Event| {
            editor.vim.sync(&editor.app.current().unwrap().draft);
            if editor.pending.prefix().is_empty()
                && let Some(edit) = editor.vim.handle(&editor.app, &editor.hits, &event)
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
            Some(Command::Pick)
        );
        assert_eq!(editor.text(), "one ");

        editor.keys("dd");
        assert_eq!(editor.text(), "");
        assert_eq!(dispatch(&mut editor, cw), None);
        assert_eq!(
            dispatch(&mut editor, Event::Key(KeyEvent::from(KeyCode::Char('v')))),
            Some(Command::Pick)
        );
    }
}
