//! Character and control-chord sequences. Only complete mappings resolve to actions.
//! The frontend supplies the targets from its last presented frame.
use crate::{App, Command, Direction};
use std::rc::Rc;

use crate::modal::{self, Modal, Mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Enter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    Pick,
    NewSession,
    Previous,
    Next,
    Alternate,
    Insert,
    Quit,
    Interrupt,
    Up,
    Down,
    ScrollUp,
    ScrollDown,
    PageUp,
    PageDown,
    FirstBlock,
    Follow,
    ToggleFold,
    PreviousTool,
    NextTool,
    Panel(Direction),
    Callback(usize),
    /// Chooses another binding when its key is pressed.
    Expression(usize),
}

/// Runs a mapping that chooses its action, before the key goes anywhere.
pub trait Expressions {
    /// None leaves the key to whoever would receive it without the mapping.
    fn resolve(&self, app: &mut App, id: usize) -> Result<Option<Binding>, String>;
}

const COMMANDS: &[(&str, Binding)] = &[
    ("quit", Binding::Quit),
    ("projects.pick", Binding::Pick),
    ("sessions.new", Binding::NewSession),
    ("prompt.insert", Binding::Insert),
    ("turn.interrupt", Binding::Interrupt),
    ("transcript.up", Binding::Up),
    ("transcript.down", Binding::Down),
    ("transcript.scroll_up", Binding::ScrollUp),
    ("transcript.scroll_down", Binding::ScrollDown),
    ("transcript.page_up", Binding::PageUp),
    ("transcript.page_down", Binding::PageDown),
    ("transcript.first", Binding::FirstBlock),
    ("transcript.follow", Binding::Follow),
    ("panels.left", Binding::Panel(Direction::Left)),
    ("panels.down", Binding::Panel(Direction::Down)),
    ("panels.up", Binding::Panel(Direction::Up)),
    ("panels.right", Binding::Panel(Direction::Right)),
    ("sessions.previous", Binding::Previous),
    ("sessions.next", Binding::Next),
    ("sessions.alternate", Binding::Alternate),
    ("transcript.toggle_fold", Binding::ToggleFold),
    ("transcript.previous_tool", Binding::PreviousTool),
    ("transcript.next_tool", Binding::NextTool),
];

const DEFAULTS: &[(&str, Binding)] = &[
    ("i", Binding::Insert),
    ("k", Binding::Up),
    ("j", Binding::Down),
    ("<C-u>", Binding::ScrollUp),
    ("<C-d>", Binding::ScrollDown),
    ("<C-b>", Binding::PageUp),
    ("<C-f>", Binding::PageDown),
    ("gg", Binding::FirstBlock),
    ("G", Binding::Follow),
    ("<C-h>", Binding::Panel(Direction::Left)),
    ("<C-j>", Binding::Panel(Direction::Down)),
    ("<C-k>", Binding::Panel(Direction::Up)),
    ("<C-l>", Binding::Panel(Direction::Right)),
    ("[s", Binding::Previous),
    ("]s", Binding::Next),
    ("za", Binding::ToggleFold),
    ("[i", Binding::PreviousTool),
    ("]i", Binding::NextTool),
];

impl Binding {
    pub fn named(name: &str) -> Result<Self, String> {
        COMMANDS
            .iter()
            .find(|(cmd, _)| *cmd == name)
            .map(|entry| entry.1)
            .ok_or_else(|| format!("Unknown command · {name}"))
    }
}

pub const DEFAULT_LEADER: char = ' ';

#[derive(Clone, PartialEq, Eq)]
enum Keys {
    Normal(Vec<Key>),
    Global(Vec<Key>),
}

impl Keys {
    fn slice(&self, global: bool) -> Option<&[Key]> {
        match (self, global) {
            (Self::Normal(keys), false) | (Self::Global(keys), true) => Some(keys),
            _ => None,
        }
    }
}

fn encode_key(key: Key, out: &mut String) {
    match key {
        Key::Char(ch) => out.push(ch),
        Key::Ctrl(ch) => {
            out.push_str("<C-");
            out.push(ch);
            out.push('>');
        }
        Key::Enter => out.push_str("<CR>"),
    }
}

fn encode_keys(keys: &[Key]) -> String {
    let mut out = String::new();
    for &key in keys {
        encode_key(key, &mut out);
    }
    out
}

fn parse_tokens(text: &str, allow_special: bool) -> Result<Vec<Key>, String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        if ch.is_control() {
            return Err("Key sequences must contain printable characters".into());
        }
        if allow_special
            && ch == '<'
            && let Some(end) = rest.find('>')
        {
            let token = &rest[..=end];
            if token == "<CR>" {
                out.push(Key::Enter);
                rest = &rest[end + 1..];
                continue;
            }
            if let Some(ctrl) = Keymap::control_chord(token) {
                if matches!(ctrl, 'i' | 'm') {
                    return Err("Tab and Enter are reserved".into());
                }
                out.push(Key::Ctrl(ctrl));
                rest = &rest[end + 1..];
                continue;
            }
        }
        out.push(Key::Char(ch));
        rest = &rest[ch.len_utf8()..];
    }
    Ok(out)
}

#[derive(Clone)]
struct Mapping {
    explicit: bool,
    keys: Keys,
    hint: String,
    action: Binding,
    description: Option<String>,
    repeat_ms: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertAction {
    Escape,
    Run(Binding),
}

#[derive(Clone)]
pub struct Keymap {
    pub modal: Option<Rc<dyn Modal>>,
    pub expressions: Option<Rc<dyn Expressions>>,
    pub insert_timeout: std::time::Duration,
    insert: Vec<(String, InsertAction)>,
    /// Control chord that starts a global sequence in any input mode.
    pub prefix: Option<char>,
    terminal: std::collections::HashMap<char, Binding>,
    leader: char,
    bindings: Vec<Mapping>,
    defaults: Vec<Mapping>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(DEFAULT_LEADER)
    }
}

impl Keymap {
    pub const DEFAULT_INSERT_TIMEOUT_MS: u64 = 300;

    pub fn new(leader: char) -> Self {
        let mut map = Self {
            modal: None,
            expressions: None,
            insert_timeout: std::time::Duration::from_millis(Self::DEFAULT_INSERT_TIMEOUT_MS),
            insert: Vec::new(),
            prefix: Some('a'),
            terminal: Default::default(),
            leader,
            bindings: Vec::new(),
            defaults: Vec::new(),
        };
        for &(keys, action) in DEFAULTS {
            let _ = map.bind(keys, action, false);
        }
        map.defaults = map.bindings.clone();
        map
    }

    pub fn leader(&self) -> char {
        self.leader
    }

    fn expand(&self, keys: &str) -> String {
        keys.replace("<leader>", &self.leader.to_string())
    }

    pub fn control_char(ch: char, shift: bool) -> Option<char> {
        if ch.is_ascii_alphabetic() && !shift {
            return Some(ch.to_ascii_lowercase());
        }
        if matches!(ch, '^' | '6') {
            return Some('^');
        }
        None
    }

    pub fn control_chord(keys: &str) -> Option<char> {
        if let [b'<', b'C' | b'c', b'-', byte, b'>'] = keys.as_bytes() {
            if byte.is_ascii_alphabetic() {
                return Some(byte.to_ascii_lowercase() as char);
            }
            if matches!(byte, b'^' | b'6') {
                return Some('^');
            }
        }
        None
    }

    fn parse_keys(&self, keys: &str) -> Result<Keys, String> {
        if keys.is_empty() || keys.chars().any(char::is_control) {
            return Err("Key sequences must contain printable characters".into());
        }
        if keys == "<prefix>"
            || keys
                .strip_prefix("<prefix>")
                .unwrap_or(keys)
                .contains("<prefix>")
        {
            return Err(
                "<prefix> must appear once at the start, followed by printable keys".into(),
            );
        }
        if let Some(rest) = keys.strip_prefix("<prefix>") {
            let mut seq = vec![Key::Char(self.leader)];
            seq.extend(parse_tokens(&self.expand(rest), false)?);
            return Ok(Keys::Global(seq));
        }
        let seq = parse_tokens(&self.expand(keys), true)?;
        if seq.len() > 1 && seq.contains(&Key::Enter) {
            return Err("Enter must be bound on its own".into());
        }
        if seq.first().is_some_and(|k| matches!(k, Key::Char(_)))
            && seq.iter().any(|k| matches!(k, Key::Ctrl(_)))
        {
            return Err("Control chords must start a normal-mode sequence".into());
        }
        Ok(Keys::Normal(seq))
    }

    fn format_hint(&self, raw: &str, keys: &Keys) -> Option<String> {
        match keys {
            Keys::Global(seq) => {
                let ch = self.prefix?;
                let mut rest = String::new();
                for key in &seq[1..] {
                    if let Key::Char(c) = key {
                        if *c == ' ' {
                            rest.push_str("<space>");
                        } else {
                            rest.push(*c);
                        }
                    }
                }
                Some(format!("Ctrl-{ch} {rest}"))
            }
            Keys::Normal(seq) => {
                if seq.as_slice() == [Key::Enter] {
                    return Some("Enter".into());
                }
                if let [Key::Ctrl(ch)] = seq.as_slice() {
                    return Some(format!("Ctrl-{ch}"));
                }
                if seq.iter().any(|k| !matches!(k, Key::Char(_))) {
                    let mut out = String::new();
                    let mut prev_special = false;
                    for (idx, key) in seq.iter().enumerate() {
                        match key {
                            Key::Ctrl(ch) => {
                                if idx > 0 {
                                    out.push(' ');
                                }
                                out.push_str("Ctrl-");
                                out.push(*ch);
                                prev_special = true;
                            }
                            Key::Enter => {
                                if idx > 0 {
                                    out.push(' ');
                                }
                                out.push_str("Enter");
                                prev_special = true;
                            }
                            Key::Char(ch) => {
                                if prev_special {
                                    out.push(' ');
                                    prev_special = false;
                                }
                                if *ch == ' ' {
                                    out.push_str("<space>");
                                } else {
                                    out.push(*ch);
                                }
                            }
                        }
                    }
                    return Some(out);
                }
                let label = raw.replace(' ', "<space>");
                Some(if self.leader.is_whitespace() {
                    label
                } else {
                    self.expand(&label)
                })
            }
        }
    }

    fn bind(&mut self, raw: &str, action: Binding, explicit: bool) -> Result<(), String> {
        let keys = self.parse_keys(raw)?;
        let Some(hint) = self.format_hint(raw, &keys) else {
            return Ok(());
        };
        self.bindings.retain(|m| m.keys != keys);
        self.bindings.push(Mapping {
            explicit,
            keys,
            hint,
            action,
            description: None,
            repeat_ms: None,
        });
        Ok(())
    }

    pub fn set(&mut self, keys: &str, command: Option<&str>) -> Result<(), String> {
        let action = command.map(Binding::named).transpose()?;
        self.set_binding(keys, action)
    }

    pub fn set_binding(&mut self, keys: &str, action: Option<Binding>) -> Result<(), String> {
        let parsed = self.parse_keys(keys)?;
        if let Some(action) = action {
            self.bind(keys, action, true)?;
        } else {
            self.bindings.retain(|m| m.keys != parsed);
        }
        Ok(())
    }

    pub fn set_layer(
        &mut self,
        keys: &str,
        action: Option<Binding>,
        default: bool,
        desc: Option<String>,
        repeat: Option<u16>,
    ) -> Result<(), String> {
        let expanded = self.parse_keys(keys)?;
        let prior = self
            .bindings
            .iter()
            .find(|m| m.keys == expanded && m.explicit)
            .cloned();
        self.set_binding(keys, action)?;
        self.configure(keys, desc, repeat);
        if default {
            self.defaults.retain(|m| m.keys != expanded);
            if let Some(m) = self.bindings.iter_mut().find(|m| m.keys == expanded) {
                m.explicit = false;
                self.defaults.push(m.clone());
            }
            if let Some(m) = prior {
                self.bindings.retain(|m| m.keys != expanded);
                self.bindings.push(m);
            }
        } else if action.is_none()
            && let Some(m) = self.defaults.iter().find(|m| m.keys == expanded)
        {
            self.bindings.push(m.clone());
        }
        Ok(())
    }

    pub fn set_terminal(&mut self, keys: &str, action: Option<Binding>) -> Result<(), String> {
        let ch =
            Self::control_chord(keys).ok_or("Terminal mappings require a single Ctrl chord")?;
        if let Some(action) = action {
            self.terminal.insert(ch, action);
        } else {
            self.terminal.remove(&ch);
        }
        Ok(())
    }

    pub fn terminal_control(&self, ch: char) -> Option<Binding> {
        self.terminal.get(&ch).copied()
    }

    /// Settle an expression into the binding it chooses.
    pub fn resolve(app: &mut App, binding: Binding) -> Result<Option<Binding>, String> {
        let Binding::Expression(id) = binding else {
            return Ok(Some(binding));
        };
        let Some(expressions) = app.keymap.expressions.clone() else {
            return Ok(None);
        };
        expressions.resolve(app, id)
    }

    pub fn set_insert(&mut self, keys: &str, action: Option<InsertAction>) -> Result<(), String> {
        let keys = crate::parse_keys(&self.expand(keys))?;
        if keys.iter().any(|k| k.chars().count() != 1) {
            return Err("Insert mappings require printable characters".into());
        }
        let keys = keys.concat();
        if let Some(action) = action {
            self.insert
                .retain(|(old, _)| !old.starts_with(&keys) && !keys.starts_with(old));
            self.insert.push((keys, action));
        } else {
            self.insert.retain(|(old, _)| *old != keys);
        }
        Ok(())
    }

    /// A matching prefix returns the remaining keys and the action. An empty
    /// remainder completes the mapping.
    pub fn insert_mapping(&self, prefix: &str) -> Option<(&str, InsertAction)> {
        self.insert
            .iter()
            .find_map(|(keys, action)| keys.strip_prefix(prefix).map(|rest| (rest, *action)))
    }

    pub fn configure(&mut self, keys: &str, description: Option<String>, repeat_ms: Option<u16>) {
        let Ok(keys) = self.parse_keys(keys) else {
            return;
        };
        if let Some(mapping) = self.bindings.iter_mut().find(|m| m.keys == keys) {
            mapping.description = description.map(|s| s.replace(char::is_control, " "));
            mapping.repeat_ms = repeat_ms;
        }
    }

    pub fn repeatable(&self, ch: char) -> Option<(Binding, u16)> {
        self.bindings.iter().find_map(|m| {
            let ms = m.repeat_ms?;
            let seq = m.keys.slice(true)?;
            (seq == [Key::Char(self.leader), Key::Char(ch)]).then_some((m.action, ms))
        })
    }

    fn visible(&self, mapping: &Mapping) -> bool {
        !self.bindings.iter().any(|m| {
            if mapping.explicit && !m.explicit {
                return false;
            }
            match (&m.keys, &mapping.keys) {
                (Keys::Normal(a), Keys::Normal(b)) | (Keys::Global(a), Keys::Global(b)) => {
                    a != b && b.starts_with(a)
                }
                _ => false,
            }
        })
    }

    /// Matches after leader expansion, conflicts and deletions. The caller
    /// decides how to group the remaining keystrokes for presentation.
    pub fn continuations<'a>(
        &'a self,
        prefix: &'a str,
        global: bool,
    ) -> impl Iterator<Item = (String, Option<&'a str>)> {
        let prefix_keys = parse_tokens(prefix, !global).unwrap_or_default();
        self.bindings.iter().filter_map(move |m| {
            let rest = m.keys.slice(global)?.strip_prefix(prefix_keys.as_slice())?;
            if rest.is_empty() || !self.visible(m) {
                return None;
            }
            let desc = m.description.as_deref().or_else(|| {
                COMMANDS
                    .iter()
                    .find(|entry| entry.1 == m.action)
                    .map(|entry| entry.0)
            });
            Some((encode_keys(rest), desc))
        })
    }

    pub fn enter(&self) -> Option<Binding> {
        self.bindings
            .iter()
            .find(|m| matches!(&m.keys, Keys::Normal(seq) if seq.as_slice() == [Key::Enter]))
            .map(|m| m.action)
    }

    pub fn control(&self, ch: char) -> Option<Binding> {
        let target = [Key::Ctrl(ch)];
        for explicit in [true, false] {
            if let Some(m) = self
                .bindings
                .iter()
                .find(|m| m.explicit == explicit && m.keys.slice(false) == Some(&target))
            {
                return Some(m.action);
            }
        }
        None
    }

    pub fn has_control(&self, ch: char) -> bool {
        self.bindings.iter().any(|m| {
            m.keys
                .slice(false)
                .is_some_and(|seq| seq.first() == Some(&Key::Ctrl(ch)))
        })
    }

    /// Callbacks still reachable from any input mode after remapping.
    pub fn callback_ids(&self) -> impl Iterator<Item = usize> + '_ {
        let normal = self
            .bindings
            .iter()
            .chain(&self.defaults)
            .map(|mapping| mapping.action);
        let insert = self.insert.iter().filter_map(|(_, action)| match action {
            InsertAction::Run(binding) => Some(*binding),
            InsertAction::Escape => None,
        });
        normal
            .chain(insert)
            .chain(self.terminal.values().copied())
            .filter_map(|binding| match binding {
                Binding::Callback(id) | Binding::Expression(id) => Some(id),
                _ => None,
            })
    }

    pub fn expression_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.terminal.values().filter_map(|binding| match binding {
            Binding::Expression(id) => Some(*id),
            _ => None,
        })
    }

    pub fn hints(&self) -> impl Iterator<Item = (Binding, &str)> {
        self.bindings
            .iter()
            .filter(|m| self.visible(m))
            .map(|m| (m.action, m.hint.as_str()))
    }

    pub fn command_hints(&self) -> impl Iterator<Item = (&'static str, &str)> {
        COMMANDS
            .iter()
            .filter_map(|&(name, action)| self.hint(action).map(|hint| (name, hint)))
    }

    pub fn hint(&self, action: Binding) -> Option<&str> {
        self.bindings
            .iter()
            .rev()
            .find(|m| m.action == action && self.visible(m))
            .map(|m| m.hint.as_str())
    }
}

/// Private to one input stream. A partial sequence produces no command.
#[derive(Default)]
pub struct PendingKeys {
    keys: Vec<Key>,
    sequence: String,
    global: bool,
    stream: Option<Box<dyn modal::TextStream>>,
    list: Option<(crate::PanelId, Option<i64>)>,
}

impl PendingKeys {
    pub fn hint(&self) -> Option<(String, bool)> {
        self.stream.as_ref()?.hint()
    }
    pub fn queued(&self) -> Option<char> {
        self.stream.as_ref()?.queued()
    }
    pub fn busy(&self) -> bool {
        !self.sequence.is_empty() || self.stream.as_ref().is_some_and(|s| s.pending())
    }

    pub fn keymap_prefix(&self) -> bool {
        !self.keys.is_empty() && !self.global && self.stream.is_none()
    }

    pub fn prefix(&self) -> &str {
        &self.sequence
    }

    pub fn is_global(&self) -> bool {
        self.global
    }

    pub fn cancel_unfocused(&mut self, panel: crate::PanelId) {
        if self.list.is_some_and(|(origin, _)| origin != panel) {
            self.clear();
        }
    }

    pub fn start_global(&mut self, keymap: &Keymap) {
        self.clear();
        self.global = true;
        self.keys.push(Key::Char(keymap.leader()));
        self.sequence.push(keymap.leader());
    }

    pub fn clear(&mut self) {
        self.global = false;
        self.stream = None;
        self.list = None;
        self.keys.clear();
        self.sequence.clear();
    }

    /// Choose a resolver once per prefix. A miss cannot fall through and
    /// accidentally run an unrelated binding on the final character.
    pub fn push_for(
        &mut self,
        app: &crate::App,
        ch: char,
        binding: impl FnOnce(Binding) -> Option<Command>,
    ) -> Option<Command> {
        let map = &app.keymap;
        if self.keymap_prefix() {
            return binding(self.push_key(map, Key::Char(ch))?);
        }
        let panel = app.panel();
        let current = (panel, app.focused_list().and_then(|list| list.document));
        if self.sequence.is_empty() && self.stream.as_ref().is_some_and(|s| !s.pending()) {
            self.clear();
        }
        if let Some(origin) = self.list
            && origin != current
            && !(origin.0 == panel && current.1.is_some() && self.queued().is_some())
        {
            if origin.0 == panel
                && let Some(generation) = current.1
                && let Some(stream) = self.stream.as_mut()
            {
                match stream.discard(generation, ch) {
                    Some(true) => return None,
                    Some(false) => {
                        self.clear();
                        return None;
                    }
                    None => self.clear(),
                }
            } else {
                self.clear();
                return None;
            }
        }
        let selecting = app.visual_selection();
        if !self.global
            && let Some(generation) = current.1
            && let Some(engine) = map.modal.clone()
        {
            let stream = self.stream.get_or_insert_with(|| engine.stream());
            let result = stream.key(
                modal::TextView::Reader(generation),
                Mode::indexed(selecting),
                ch,
            );
            self.sequence.push(ch);
            match result {
                Ok(modal::Step::Pending(_)) => {
                    self.list = Some(current);
                    return None;
                }
                Ok(modal::Step::Action(cmd)) => {
                    self.sequence.clear();
                    self.list = Some(current);
                    if let modal::Target::Deferred(ticket) = cmd.target {
                        return Some(Command::ReaderAction(panel, generation, ticket));
                    }
                    return None;
                }
                Ok(modal::Step::Binding(action)) => {
                    self.clear();
                    return binding(action);
                }
                Err(error) => {
                    self.clear();
                    return Some(Command::ModalError(error));
                }
                Ok(modal::Step::Pass) => {
                    self.clear();
                    return None;
                }
            }
        }
        if ch == '\t' {
            return None;
        }
        binding(self.push(map, ch)?)
    }

    pub fn push_control(&mut self, keymap: &Keymap, ch: char) -> Option<Binding> {
        if !self.keymap_prefix() {
            self.clear();
        }
        self.push_key(keymap, Key::Ctrl(ch))
    }

    pub fn push_key(&mut self, keymap: &Keymap, key: Key) -> Option<Binding> {
        self.keys.push(key);
        encode_key(key, &mut self.sequence);
        for explicit in [true, false] {
            let mut partial = false;
            for mapping in keymap.bindings.iter().filter(|m| m.explicit == explicit) {
                let Some(keys) = mapping.keys.slice(self.global) else {
                    continue;
                };
                if keys == self.keys.as_slice() {
                    self.clear();
                    return Some(mapping.action);
                }
                partial |= keys.starts_with(&self.keys);
            }
            if partial {
                return None;
            }
        }
        self.clear();
        None
    }

    pub fn push(&mut self, keymap: &Keymap, ch: char) -> Option<Binding> {
        self.push_key(keymap, Key::Char(ch))
    }
}
