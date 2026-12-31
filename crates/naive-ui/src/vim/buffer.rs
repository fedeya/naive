//! Frontend-independent modal text buffer. Cursor offsets are UTF-8 grapheme boundaries.
mod block;
mod replay;

use super::{
    self as vim, Source, class, end, next, prev, repeat, resolve_object, start, word_end,
    word_motion,
};
use crate::{Conceal, DraftCursor, DraftLayout, EffectiveMode};
use naive_client::modal::{self, Op, Shape as Kind, Surface, Target};
use naive_client::{Binding, Command, Mode};
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Esc,
    Tab,
    Enter,
    LineBreak,
    Left,
    Right,
    PrevWord,
    NextWord,
    DeleteNextWord,
    Up,
    Down,
    Home,
    End,
    Backspace,
    Delete,
    Char(char),
    Ctrl(char),
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Key(Key),
    Paste(String),
    Cancel,
}

#[derive(Clone, Copy)]
pub enum PanelBuffer {
    Local,
    Draft { session: usize, revision: u64 },
}

pub struct PanelContext {
    pub modal: Option<Rc<dyn naive_client::Modal>>,
    pub buffer: PanelBuffer,
    pub insert: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PanelOutcome {
    Binding(Binding),
    Command(Command),
    Applied { inserting: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewportRow {
    pub range: Range<usize>,
    pub selected: Option<Range<usize>>,
}

pub struct Viewport {
    pub layout: Rc<DraftLayout>,
    pub rows: Vec<ViewportRow>,
    pub cursor: Option<(usize, usize)>,
    pub visual: bool,
    pub insert: bool,
}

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
    grammar: Option<Rc<dyn naive_client::Modal>>,
    panel: Option<PanelBuffer>,
    local_revision: u64,
    replaying: bool,
    command: Option<Command>,
    copied: Option<(usize, usize)>,
    copy_register: Option<char>,
    find: Option<(char, char)>,
    goal: Option<(bool, usize)>,
    layout: Option<Rc<DraftLayout>>,
    replacing: bool,
    changes: replay::Changes,
    visual: Option<(usize, Kind)>,
    block_insert: Option<block::Insert>,
    register: String,
    register_kind: Kind,
    top: usize,
}

fn field_word_starts(s: &str) -> impl DoubleEndedIterator<Item = usize> + '_ {
    s.split_word_bound_indices().filter_map(|(i, word)| {
        word.chars()
            .any(|c| !c.is_whitespace() && !c.is_ascii_punctuation())
            .then_some(i)
    })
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
    pub fn text(&self) -> &str {
        &self.state.text
    }

    pub fn cursor(&self) -> usize {
        self.state.at
    }

    pub fn register(&self) -> &str {
        &self.register
    }

    pub fn set_layout(&mut self, layout: Option<Rc<DraftLayout>>) {
        self.layout = layout;
    }

    pub fn replace_draft(&mut self, text: &str) {
        self.cancel();
        self.inserting = false;
        self.block_insert = None;
        self.replacing = false;
        self.replace(0, self.state.text.len(), text, false);
    }

    pub fn visual(&self) -> bool {
        self.visual.is_some()
    }

    pub fn effective_mode(&self, mode: EffectiveMode) -> EffectiveMode {
        use EffectiveMode::*;
        match mode {
            Insert | Normal if self.replacing => Replace,
            Normal => self.visual.map_or(Normal, |(_, kind)| Visual(kind)),
            _ => mode,
        }
    }

    pub fn cancel(&mut self) {
        self.pending.clear();
        self.stream = None;
        self.visual = None;
    }

    pub fn sync(&mut self, text: &str) {
        if text == self.state.text
            && let Some(cmd) = self.stream.as_mut().and_then(|s| s.take_motion())
        {
            if self.execute(&cmd, true).is_none() {
                self.reset_keys();
            } else if self.visual() {
                self.changes.recording.push(replay::Recorded::Local(cmd));
            }
        }
        if self.state.text != text {
            self.cancel();
            self.block_insert = None;
            self.inserting = false;
            self.replacing = false;
            self.goal = None;
            self.layout = None;
            self.top = 0;
            self.changes.recording.clear();
            self.changes.edited = false;
            self.undo.clear();
            self.redo.clear();
            self.local_revision = self.local_revision.wrapping_add(1);
            self.state.text = text.into();
            self.state.at = text.len();
        }
    }

    fn replace(&mut self, from: usize, to: usize, text: &str, insert: bool) {
        self.layout = None;
        if &self.state.text[from..to] != text {
            self.changes.edited = true;
            self.local_revision = self.local_revision.wrapping_add(1);
        }
        if !self.inserting {
            if self.undo.len() == naive_client::UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.undo.push(self.state.clone());
            self.redo.clear();
        }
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

    pub fn set_grammar(&mut self, map: &naive_client::Keymap) {
        self.grammar = map.modal.clone();
    }

    pub fn set_modal(&mut self, modal: Option<Rc<dyn naive_client::Modal>>) {
        self.grammar = modal;
    }

    /// Edit a modal input panel through the workspace key mappings. Returns `None` when the input is not claimed.
    pub fn handle_panel(&mut self, ctx: PanelContext, input: &Input) -> Option<PanelOutcome> {
        self.grammar = ctx.modal;
        self.panel = Some(ctx.buffer);
        let mut editing = self.press(ctx.insert, true, input)?;
        while editing && let Some(ch) = self.stream.as_mut().and_then(|s| s.pop_literal()) {
            let key = match ch {
                '\x1b' => Key::Esc,
                '\r' | '\n' => Key::Ctrl('n'),
                _ => Key::Char(ch),
            };
            editing = self.press(true, true, &Input::Key(key))?;
        }
        if let Some(action) = self.binding.take() {
            return Some(PanelOutcome::Binding(action));
        }
        if let Some(cmd) = self.command.take() {
            return Some(PanelOutcome::Command(cmd));
        }
        Some(PanelOutcome::Applied { inserting: editing })
    }

    /// Apply single-line input without starting modal key sequences or dot recording.
    pub fn insert_only(&mut self, input: &Input) -> Option<()> {
        let at = self.state.at;
        let s = self.state.text.as_str();
        let previous = || field_word_starts(s).rfind(|&i| i < at).unwrap_or(0);
        let following = || field_word_starts(s).find(|&i| i > at).unwrap_or(s.len());
        match input {
            Input::Key(Key::Esc | Key::Up | Key::Down | Key::Tab | Key::Other) => return None,
            Input::Key(Key::Ctrl('b')) => self.state.at = prev(s, at),
            Input::Key(Key::Ctrl('f')) => self.state.at = next(s, at),
            Input::Key(Key::Ctrl('h')) => self.replace(prev(s, at), at, "", true),
            Input::Key(Key::Ctrl('u' | 'k' | 'w') | Key::DeleteNextWord) => {
                let range = match input {
                    Input::Key(Key::Ctrl('u')) => 0..s.len(),
                    Input::Key(Key::Ctrl('k')) => at..s.len(),
                    Input::Key(Key::Ctrl('w')) => previous()..at,
                    _ => at..following(),
                };
                self.register = s[range.clone()].into();
                self.register_kind = Kind::Character;
                self.replace(range.start, range.end, "", true);
            }
            Input::Key(Key::Ctrl('y')) => {
                let text = std::mem::take(&mut self.register);
                self.replace(at, at, &text, true);
                self.register = text;
            }
            Input::Key(Key::Ctrl(c)) if !matches!(c, 'a' | 'e') => return None,
            Input::Key(Key::PrevWord) => self.state.at = previous(),
            Input::Key(Key::NextWord) => self.state.at = following(),
            _ => {
                self.apply_key(true, false, input)?;
            }
        }
        Some(())
    }

    /// Return the first visible byte and the caret column in a single-line field.
    pub fn field_window(&self, width: usize) -> (usize, usize) {
        let before = &self.text()[..self.cursor()];
        let mut start = 0;
        let mut column = before.width();
        for (byte, glyph) in before.grapheme_indices(true) {
            if column < width {
                break;
            }
            column = column.saturating_sub(glyph.width());
            start = byte + glyph.len();
        }
        (start, column)
    }

    /// Edit a standalone field. Returns whether the buffer is in insert mode afterwards.
    pub fn handle_field(&mut self, insert: bool, multiline: bool, input: &Input) -> Option<bool> {
        let editing = self.press(insert, multiline, input)?;
        if !multiline && self.state.text.contains('\n') {
            let removed = self.state.text[..self.state.at].matches('\n').count();
            self.state.text.retain(|c| c != '\n');
            let at = boundary_at_or_after(&self.state.text, self.state.at - removed);
            self.state.at = self.state.text.normal(at);
        }
        Some(editing)
    }

    /// Apply one input event. Returns whether the editor is inserting afterwards, or
    /// `None` for an event it does not use.
    fn apply_key(&mut self, insert: bool, multiline: bool, input: &Input) -> Option<bool> {
        if insert && self.block_insert.is_some() && self.block_input(input) {
            return Some(true);
        }
        let s = &self.state.text;
        let i = if insert {
            self.state.at
        } else {
            s.normal(self.state.at)
        };
        match input {
            Input::Paste(value) if insert => {
                let clean = value
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .replace(|c: char| c.is_control() && !(multiline && c == '\n'), " ");
                self.replace(i, i, &clean, true);
                Some(true)
            }
            Input::Key(k) => {
                if insert {
                    match *k {
                        Key::Esc => {
                            self.state.at = if i > start(s, i) { prev(s, i) } else { i };
                            self.block_insert = None;
                            self.replacing = false;
                            self.inserting = false;
                            return Some(false);
                        }
                        Key::LineBreak if multiline => self.replace(i, i, "\n", true),
                        Key::Ctrl('n') if multiline => self.replace(i, i, "\n", true),
                        Key::Enter | Key::LineBreak => {
                            self.inserting = false;
                            return None;
                        }
                        Key::Left => self.state.at = prev(s, i),
                        Key::Right => self.state.at = next(s, i),
                        Key::Up | Key::Down => self.state.at = vertical(s, i, *k == Key::Down),
                        Key::Home => self.state.at = start(s, i),
                        Key::End => self.state.at = end(s, i),
                        Key::Backspace if i > 0 => self.replace(prev(s, i), i, "", true),
                        Key::Delete if i < s.len() => self.replace(i, next(s, i), "", true),
                        Key::Ctrl('w') => {
                            self.replace(vim::word(s.as_str(), i, 'b'), i, "", true);
                        }
                        Key::Ctrl('u') => self.replace(start(s, i), i, "", true),
                        Key::Ctrl('a') => self.state.at = start(s, i),
                        Key::Ctrl('e') => self.state.at = end(s, i),
                        Key::Char(c) if !c.is_control() => {
                            let to = if self.replacing {
                                next(s, i).min(end(s, i))
                            } else {
                                i
                            };
                            self.replace(i, to, &c.to_string(), true);
                        }
                        _ => {}
                    }
                    return Some(true);
                }
                self.inserting = false;
                let ch = match *k {
                    Key::Esc if self.busy() => '\x1b',
                    Key::Tab if multiline && self.busy() => '\t',
                    Key::Ctrl('v') if multiline => '\x16',
                    Key::Ctrl('r') => '\u{12}',
                    Key::Char('o' | 'O') if !multiline && !self.busy() => return None,
                    Key::Char(c) => c,
                    Key::Up => 'k',
                    Key::Down => 'j',
                    Key::Left => 'h',
                    Key::Right => 'l',
                    Key::Home => '0',
                    Key::End => '$',
                    _ => {
                        self.cancel();
                        return None;
                    }
                };
                self.state.at = i;
                let editing = self.action(ch, multiline)?;
                if !editing {
                    self.state.at = self.state.text.normal(self.state.at);
                }
                Some(editing)
            }
            Input::Cancel => {
                self.cancel();
                None
            }
            Input::Paste(_) => None,
        }
    }

    pub fn selection(&self, at: usize) -> Option<(usize, usize, bool)> {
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

    fn action(&mut self, ch: char, multiline: bool) -> Option<bool> {
        let grammar = self.grammar.clone()?;
        let surface = if self.panel.is_none() {
            Surface::Field
        } else {
            Surface::Draft {
                empty: self.state.text.is_empty(),
            }
        };
        let mode = self
            .visual
            .map_or(modal::Mode::Normal, |(_, shape)| modal::Mode::Visual(shape));
        let mapped = self.panel.filter(|_| !self.replaying);
        let cmd = if let Some(panel) = mapped {
            let stream = self.stream.get_or_insert_with(|| grammar.clone().stream());
            let view = modal::TextView::Draft {
                revision: match panel {
                    PanelBuffer::Local => self.local_revision,
                    PanelBuffer::Draft { revision, .. } => revision,
                },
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
        if let Some(panel) = mapped {
            if matches!(panel, PanelBuffer::Draft { .. })
                && matches!(cmd.action, Op::Put | Op::Before)
            {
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
            let Some(editing) = self.execute(&cmd, multiline) else {
                self.reset_keys();
                self.changes.recording.pop();
                return Some(false);
            };
            let callback = matches!(cmd.action, Op::Operator | Op::Callback);
            if self.copied.is_some() && (callback || matches!(panel, PanelBuffer::Draft { .. })) {
                let kind = match self.register_kind {
                    Kind::Character => "character",
                    Kind::Line => "line",
                    Kind::Block => "block",
                };
                let value = naive_client::TextSelection {
                    text: self.register.clone(),
                    kind: kind.into(),
                };
                if callback {
                    let mut cmd = cmd;
                    cmd.span = self.copied;
                    self.command = Some(Command::Modal(cmd, Some(value)));
                } else if let PanelBuffer::Draft { session, .. } = panel {
                    if let Err(error) = grammar.write(self.copy_register, value.clone(), session) {
                        self.reset_keys();
                        self.command = Some(Command::ModalError(error));
                    } else if cmd.action == Op::Yank {
                        self.command = Some(Command::Modal(cmd, Some(value)));
                    }
                }
            }
            Some(editing)
        } else {
            let result = self.execute(&cmd, multiline);
            if self.replaying {
                result
            } else {
                Some(result.unwrap_or(false))
            }
        }
    }

    fn execute(&mut self, cmd: &naive_client::ModalAction, multiline: bool) -> Option<bool> {
        if cmd.action == Op::Repeat {
            if self.replaying {
                return None;
            }
            self.repeat_change(multiline)?;
            return Some(false);
        }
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
            self.layout = Some(Rc::new(layout));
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
                if matches!(cmd.target, Target::Object(_)) {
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
                _ => target,
            },
            count,
        )
    }

    fn text_object(&mut self, cmd: &naive_client::ModalAction) -> Option<(usize, usize)> {
        let count = cmd.count.max(1);
        let s = &self.state.text;
        if matches!(cmd.target, Target::Object(_)) {
            let boundary = |index| s.floor_boundary(index) == index;
            match self
                .grammar
                .as_ref()?
                .range(cmd, s, self.state.at, self.visual.map(|(a, _)| a))
            {
                Ok(Some((a, b))) if boundary(a) && boundary(b) => return Some((a, b)),
                Ok(None) => return None,
                Ok(Some(_)) => {
                    self.command =
                        Some(Command::ModalError("Text object splits a grapheme".into()));
                }
                Err(error) => self.command = Some(Command::ModalError(error)),
            }
            return None;
        }
        resolve_object(s.as_str(), self.state.at, cmd.target.primitive(), count)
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
                self.local_revision = self.local_revision.wrapping_add(1);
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

    /// Measure wrapped rows, viewport scroll offset, visual highlights, and cursor
    /// cell coordinates for a frontend of size `width` by `height`.
    pub fn viewport(
        &mut self,
        width: u16,
        height: u16,
        mode: Option<Mode>,
        conceal: &[Conceal],
    ) -> Option<Viewport> {
        if width == 0 || height == 0 {
            return None;
        }
        let focused = mode.is_some();
        let insert = mode == Some(Mode::Insert);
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
        let layout = Rc::new(cursor.layout(&self.state.text, conceal, width));
        self.layout = Some(layout.clone());
        let s = layout.text(&self.state.text);
        let at = layout.at;
        let columns = usize::from(width);
        let lines = &layout.rows;
        let row = lines
            .partition_point(|range| range.start <= at)
            .saturating_sub(1);
        let caret = (row, s[lines[row].start..at].width());
        let visible_rows = usize::from(height);
        self.top = self
            .top
            .min(caret.0)
            .min(lines.len().saturating_sub(visible_rows))
            .max((caret.0 + 1).saturating_sub(visible_rows));
        let selection = self.selection(at);
        let block = self
            .visual
            .and_then(|(origin, kind)| (kind == Kind::Block).then(|| block::ranges(s, origin, at)));
        let rows = lines
            .iter()
            .skip(self.top)
            .take(visible_rows)
            .map(|range| {
                let begin = range.start;
                let line = &s[range.clone()];
                let selected = if let Some(ranges) = &block {
                    let index = ranges.partition_point(|r| r.end < begin);
                    ranges.get(index).map(|r| (r.start, r.end, false))
                } else {
                    selection
                }
                .and_then(|(from, to, linewise)| {
                    let a = from.max(begin);
                    let b = to.min(begin + line.len());
                    if linewise && (from..=to).contains(&begin) {
                        Some(0..columns)
                    } else if a < b {
                        let left = s[begin..a].width().min(columns);
                        Some(left..(left + s[a..b].width()).min(columns))
                    } else {
                        None
                    }
                });
                ViewportRow {
                    range: range.clone(),
                    selected,
                }
            })
            .collect();
        let cursor = focused.then_some((caret.1.min(columns - 1), caret.0 - self.top));
        Some(Viewport {
            layout,
            rows,
            cursor,
            visual: self.visual(),
            insert,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::TextSelection;
    use naive_client::modal::{Modal, ModalAction, Mode as ModalMode, Step, TextStream, TextView};
    use std::cell::RefCell;

    #[derive(Default)]
    struct TestModal {
        register: RefCell<Option<TextSelection>>,
        custom_range: RefCell<Option<(usize, usize)>>,
    }

    impl TestModal {
        fn parse_keys(&self, keys: &str, mode: ModalMode) -> Option<ModalAction> {
            let mut cmd = ModalAction::default();
            match keys {
                "i" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("insert".into());
                }
                "a" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("append".into());
                }
                "o" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("below".into());
                }
                "R" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("replace".into());
                }
                "u" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("undo".into());
                }
                "\u{12}" => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("redo".into());
                }
                "." => cmd.action = Op::Repeat,
                "p" => cmd.action = Op::Put,
                "P" => cmd.action = Op::Before,
                "h" | "j" | "k" | "l" | "0" | "$" | "w" | "b" | "e" => {
                    cmd.action = Op::Move;
                    cmd.target = Target::Primitive(
                        match keys {
                            "h" => "left",
                            "j" => "down",
                            "k" => "up",
                            "l" => "right",
                            "0" => "start",
                            "$" => "end",
                            "w" => "word",
                            "b" => "back",
                            _ => "end_word",
                        }
                        .into(),
                    );
                }
                "v" => cmd.action = mode.toggle(Kind::Character),
                "V" => cmd.action = mode.toggle(Kind::Line),
                "\x16" => cmd.action = mode.toggle(Kind::Block),
                "\x1b" if matches!(mode, ModalMode::Visual(_)) => cmd.action = Op::End,
                "I" if mode == ModalMode::Visual(Kind::Block) => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("block_insert".into());
                }
                "A" if mode == ModalMode::Visual(Kind::Block) => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("block_append".into());
                }
                "d" if matches!(mode, ModalMode::Visual(_)) => cmd.action = Op::Delete,
                "c" if matches!(mode, ModalMode::Visual(_)) => cmd.action = Op::Change,
                "y" if matches!(mode, ModalMode::Visual(_)) => cmd.action = Op::Yank,
                "d" | "c" | "y" | "di" | "ci" | "yi" | "da" | "ca" | "ya" | "r" => {
                    cmd.action = Op::Pending(ModalMode::OperatorPending);
                }
                "dd" => {
                    cmd.action = Op::Delete;
                    cmd.target = Target::Unit;
                }
                "dw" => {
                    cmd.action = Op::Delete;
                    cmd.target = Target::Primitive("word".into());
                }
                "ciw" => {
                    cmd.action = Op::Change;
                    cmd.target = Target::Primitive("inner:w".into());
                }
                "yi(" => {
                    cmd.action = Op::Yank;
                    cmd.target = Target::Primitive("inner:(".into());
                }
                "da)" => {
                    cmd.action = Op::Delete;
                    cmd.target = Target::Primitive("around:)".into());
                }
                "dz" => {
                    cmd.action = Op::Delete;
                    cmd.target = Target::Object("custom".into());
                }
                s if s.starts_with('r') && s.chars().count() == 2 => {
                    cmd.action = Op::Edit;
                    cmd.target = Target::Primitive("replace_char".into());
                    cmd.argument = s.chars().nth(1);
                }
                _ => return None,
            }
            Some(cmd)
        }
    }

    struct TestStream {
        modal: Rc<TestModal>,
        pending: String,
    }

    impl TextStream for TestStream {
        fn key(&mut self, _view: TextView, mode: ModalMode, ch: char) -> Result<Step, String> {
            match modal::feed(&mut self.pending, ch, |keys| {
                self.modal
                    .parse(Surface::Draft { empty: false }, keys, mode)
            })? {
                Some(cmd) if matches!(cmd.action, Op::Pending(_)) => {
                    Ok(Step::Pending(ModalMode::OperatorPending))
                }
                Some(cmd) => Ok(Step::Action(cmd)),
                None => Ok(Step::Pass),
            }
        }
        fn hint(&self) -> Option<(String, bool)> {
            (!self.pending.is_empty()).then(|| (self.pending.clone(), true))
        }
        fn discard(&mut self, _generation: i64, _ch: char) -> Option<bool> {
            None
        }
        fn queued(&self) -> Option<char> {
            None
        }
        fn pop_literal(&mut self) -> Option<char> {
            None
        }
        fn pending(&self) -> bool {
            !self.pending.is_empty()
        }
        fn take_motion(&mut self) -> Option<ModalAction> {
            None
        }
    }

    impl Modal for TestModal {
        fn refresh(
            self: Rc<Self>,
            cmd: &ModalAction,
            _text: &str,
            _cursor: usize,
            _visual: Option<(usize, Kind)>,
        ) -> Option<ModalAction> {
            Some(cmd.clone())
        }
        fn stream(self: Rc<Self>) -> Box<dyn TextStream> {
            Box::new(TestStream {
                modal: self,
                pending: String::new(),
            })
        }
        fn parse(
            &self,
            _surface: Surface,
            keys: &str,
            mode: ModalMode,
        ) -> Result<Option<ModalAction>, String> {
            Ok(self.parse_keys(keys, mode))
        }
        fn range(
            &self,
            _cmd: &ModalAction,
            _text: &str,
            _cursor: usize,
            _anchor: Option<usize>,
        ) -> Result<Option<(usize, usize)>, String> {
            Ok(*self.custom_range.borrow())
        }
        fn read(&self, _name: Option<char>) -> Result<Option<TextSelection>, String> {
            Ok(self.register.borrow().clone())
        }
        fn write(
            &self,
            _name: Option<char>,
            value: TextSelection,
            _session: usize,
        ) -> Result<(), String> {
            *self.register.borrow_mut() = Some(value);
            Ok(())
        }
    }

    struct Harness {
        vim: Vim,
        modal: Rc<TestModal>,
        insert: bool,
        last_command: Option<Command>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                vim: Vim::default(),
                modal: Rc::new(TestModal::default()),
                insert: true,
                last_command: None,
            }
        }

        fn send(&mut self, input: Input) {
            self.last_command = None;
            let outcome = self.vim.handle_panel(
                PanelContext {
                    modal: Some(self.modal.clone()),
                    buffer: PanelBuffer::Draft {
                        session: 1,
                        revision: 0,
                    },
                    insert: self.insert,
                },
                &input,
            );
            match outcome {
                Some(PanelOutcome::Applied { inserting }) => self.insert = inserting,
                Some(PanelOutcome::Command(cmd)) => self.last_command = Some(cmd),
                Some(PanelOutcome::Binding(_)) | None => {}
            }
        }

        fn type_keys(&mut self, keys: &str) {
            for ch in keys.chars() {
                let key = match ch {
                    '\x1b' => Key::Esc,
                    '\x16' => Key::Ctrl('v'),
                    '\u{12}' => Key::Ctrl('r'),
                    _ => Key::Char(ch),
                };
                self.send(Input::Key(key));
            }
        }
    }

    #[test]
    fn modal_edits_undo_redo_and_dot_replay_work_without_tui() {
        let mut h = Harness::new();
        h.type_keys("red green blue\x1b0ciwnew\x1bw.");
        assert_eq!(h.vim.text(), "new new blue");
        assert!(!h.insert);

        h.type_keys("u");
        assert_eq!(h.vim.text(), "new green blue");
        h.type_keys("\u{12}");
        assert_eq!(h.vim.text(), "new new blue");

        h.type_keys("0dw");
        assert_eq!(h.vim.text(), "new blue");
        h.type_keys("P");
        assert_eq!(h.vim.text(), "new new blue");

        h.type_keys("0Rabc\x1b");
        assert_eq!(h.vim.text(), "abc new blue");
    }

    #[test]
    fn block_visual_editing_and_viewport_selection_work_without_tui() {
        let mut h = Harness::new();
        h.send(Input::Paste("a12z\nb🍊z\nc56z".into()));
        h.type_keys("\x1bkk0l\x16ljjc*\x1b");
        assert_eq!(h.vim.text(), "a*z\nb*z\nc*z");

        h.type_keys("u");
        assert_eq!(h.vim.text(), "a12z\nb🍊z\nc56z");

        h.type_keys("kk0\x16jjI> \x1b");
        assert_eq!(h.vim.text(), "> a12z\n> b🍊z\n> c56z");

        h.type_keys("jjVk");
        let view = h.vim.viewport(10, 3, Some(Mode::Normal), &[]).unwrap();
        assert!(view.visual);
        assert_eq!(view.rows.len(), 3);
        assert_eq!(view.rows[0].selected, None);
        assert_eq!(view.rows[1].selected, Some(0..10));
        assert_eq!(view.rows[2].selected, Some(0..10));
    }

    #[test]
    fn single_line_field_strips_line_breaks_and_preserves_cursor() {
        let mut vim = Vim::default();
        assert_eq!(
            vim.handle_field(true, false, &Input::Paste("one\r\ntwo".into())),
            Some(true)
        );
        assert_eq!(vim.text(), "one two");
        assert_eq!(
            vim.handle_field(true, true, &Input::Paste("a\nb".into())),
            Some(true)
        );
        assert_eq!(vim.text(), "one twoa\nb");
        assert_eq!(
            vim.handle_field(true, false, &Input::Key(Key::Left)),
            Some(true)
        );
        assert_eq!(vim.text(), "one twoab");
    }

    #[test]
    fn custom_text_object_rejects_grapheme_splits() {
        let mut h = Harness::new();
        h.send(Input::Paste("a🍊b".into()));
        h.type_keys("\x1b0");
        *h.modal.custom_range.borrow_mut() = Some((1, 2));
        h.type_keys("dz");
        assert_eq!(h.vim.text(), "a🍊b");
        assert_eq!(
            h.last_command,
            Some(Command::ModalError("Text object splits a grapheme".into()))
        );

        *h.modal.custom_range.borrow_mut() = Some((1, 5));
        h.type_keys("dz");
        assert_eq!(h.vim.text(), "ab");
    }

    #[test]
    fn plain_fields_move_and_cut_at_unicode_word_boundaries() {
        let mut vim = Vim::default();
        vim.sync("src/foo.rs");
        vim.insert_only(&Input::Key(Key::Ctrl('w'))).unwrap();
        assert_eq!(vim.text(), "src/");
        vim.sync("é/界/foo.rs");
        for (key, at) in [
            (Key::Home, 0),
            (Key::NextWord, 3),
            (Key::NextWord, 7),
            (Key::PrevWord, 3),
        ] {
            vim.insert_only(&Input::Key(key)).unwrap();
            assert_eq!(vim.cursor(), at);
        }
        vim.insert_only(&Input::Key(Key::DeleteNextWord)).unwrap();
        assert_eq!(vim.text(), "é/foo.rs");
    }

    #[test]
    fn plain_fields_scroll_and_delete_at_grapheme_boundaries() {
        let mut vim = Vim::default();
        vim.insert_only(&Input::Paste("a界e\u{301}b".into()))
            .unwrap();
        assert_eq!(vim.field_window(4), ("a界".len(), 2));
        vim.insert_only(&Input::Key(Key::Left)).unwrap();
        vim.insert_only(&Input::Key(Key::Backspace)).unwrap();
        assert_eq!(vim.text(), "a界b");
        assert_eq!(vim.cursor(), "a界".len());
        assert!(vim.insert_only(&Input::Key(Key::Esc)).is_none());
        assert!(vim.changes.recording.is_empty());
    }

    #[test]
    fn sync_preserves_grammar_register_and_find() {
        let mut h = Harness::new();
        h.type_keys("x\x1b0vy");
        h.vim.find = Some(('f', 'x'));
        assert_eq!(h.vim.register(), "x");
        h.vim.sync("new");
        assert!(h.vim.grammar.is_some());
        assert_eq!(h.vim.register(), "x");
        assert_eq!(h.vim.find, Some(('f', 'x')));
        assert_eq!(h.vim.cursor(), 3);
    }

    #[test]
    fn replace_draft_keeps_undo_while_sync_resets_history() {
        let mut h = Harness::new();
        h.type_keys("first\x1b");
        h.vim.replace_draft("second");
        assert_eq!(h.vim.text(), "second");
        h.type_keys("u");
        assert_eq!(h.vim.text(), "first");

        h.vim.sync("external");
        assert_eq!(h.vim.text(), "external");
        h.type_keys("u");
        assert_eq!(h.vim.text(), "external");
    }
}
