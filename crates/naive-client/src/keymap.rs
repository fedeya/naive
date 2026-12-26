//! Character sequences and single Ctrl chords. Only complete mappings resolve to actions.
//! The frontend supplies the targets from its last presented frame.
use crate::{App, Command, Direction};
use std::rc::Rc;

use crate::modal::{self, Modal, Mode, Op, Surface};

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

const DEFAULTS: &[(&str, &str, Binding)] = &[
    ("i", "prompt.insert", Binding::Insert),
    ("x", "turn.interrupt", Binding::Interrupt),
    ("k", "transcript.up", Binding::Up),
    ("j", "transcript.down", Binding::Down),
    ("<C-u>", "transcript.scroll_up", Binding::ScrollUp),
    ("<C-d>", "transcript.scroll_down", Binding::ScrollDown),
    ("<C-b>", "transcript.page_up", Binding::PageUp),
    ("<C-f>", "transcript.page_down", Binding::PageDown),
    ("gg", "transcript.first", Binding::FirstBlock),
    ("G", "transcript.follow", Binding::Follow),
    ("<C-h>", "panels.left", Binding::Panel(Direction::Left)),
    ("<C-j>", "panels.down", Binding::Panel(Direction::Down)),
    ("<C-k>", "panels.up", Binding::Panel(Direction::Up)),
    ("<C-l>", "panels.right", Binding::Panel(Direction::Right)),
    ("[s", "sessions.previous", Binding::Previous),
    ("]s", "sessions.next", Binding::Next),
    ("za", "transcript.toggle_fold", Binding::ToggleFold),
    ("[i", "transcript.previous_tool", Binding::PreviousTool),
    ("]i", "transcript.next_tool", Binding::NextTool),
    ("<leader><leader>", "sessions.alternate", Binding::Alternate),
];

impl Binding {
    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "quit" => Ok(Self::Quit),
            "projects.pick" => Ok(Self::Pick),
            "sessions.new" => Ok(Self::NewSession),
            _ => DEFAULTS
                .iter()
                .find(|(_, cmd, _)| *cmd == name)
                .map(|entry| entry.2)
                .ok_or_else(|| format!("Unknown command · {name}")),
        }
    }
}

pub const DEFAULT_LEADER: char = ' ';

#[derive(Clone, PartialEq)]
enum Keys {
    Enter,
    Text(String),
    Global(String),
    Ctrl(char),
}

impl Keys {
    fn sequence(&self, global: bool) -> Option<&str> {
        match (self, global) {
            (Self::Text(keys), false) | (Self::Global(keys), true) => Some(keys),
            _ => None,
        }
    }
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
        for &(keys, _, action) in DEFAULTS {
            map.bind(keys, action, false);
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

    pub fn control_chord(keys: &str) -> Option<char> {
        if let [b'<', b'C' | b'c', b'-', letter, b'>'] = keys.as_bytes()
            && letter.is_ascii_alphabetic()
        {
            return Some(letter.to_ascii_lowercase() as char);
        }
        None
    }

    fn keys(&self, keys: &str) -> Keys {
        if keys == "<CR>" {
            return Keys::Enter;
        }
        if let Some(rest) = keys.strip_prefix("<prefix>") {
            // Keep the preview API's normalized first character in both maps.
            return Keys::Global(format!("{}{}", self.leader, self.expand(rest)));
        }
        Self::control_chord(keys).map_or_else(|| Keys::Text(self.expand(keys)), Keys::Ctrl)
    }

    fn bind(&mut self, keys: &str, action: Binding, explicit: bool) {
        let label = keys.replace(' ', "<space>");
        let keys = self.keys(keys);
        let hint = match &keys {
            Keys::Enter => "Enter".into(),
            Keys::Ctrl(ch) => format!("Ctrl-{ch}"),
            Keys::Global(sequence) => {
                let Some(ch) = self.prefix else { return };
                let rest = sequence[self.leader.len_utf8()..].replace(' ', "<space>");
                format!("Ctrl-{ch} {rest}")
            }
            Keys::Text(_) if self.leader.is_whitespace() => label,
            Keys::Text(_) => self.expand(&label),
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
    }

    pub fn set(&mut self, keys: &str, command: Option<&str>) -> Result<(), String> {
        let action = command.map(Binding::named).transpose()?;
        self.set_binding(keys, action)
    }

    pub fn set_binding(&mut self, keys: &str, action: Option<Binding>) -> Result<(), String> {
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
        if matches!(self.keys(keys), Keys::Ctrl('i' | 'm')) {
            return Err("Tab and Enter are reserved".into());
        }
        if let Some(action) = action {
            self.bind(keys, action, true);
        } else {
            let expanded = self.keys(keys);
            self.bindings.retain(|m| m.keys != expanded);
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
        let expanded = self.keys(keys);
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
        let keys = self.keys(keys);
        if let Some(mapping) = self.bindings.iter_mut().find(|m| m.keys == keys) {
            mapping.description = description.map(|s| s.replace(char::is_control, " "));
            mapping.repeat_ms = repeat_ms;
        }
    }

    pub fn repeatable(&self, ch: char) -> Option<(Binding, u16)> {
        self.bindings.iter().find_map(|m| {
            let ms = m.repeat_ms?;
            let suffix = m.keys.sequence(true)?.strip_prefix(self.leader)?;
            suffix.chars().eq([ch]).then_some((m.action, ms))
        })
    }

    fn visible(&self, mapping: &Mapping) -> bool {
        !self.bindings.iter().any(|m| {
            if mapping.explicit && !m.explicit {
                return false;
            }
            match (&m.keys, &mapping.keys) {
                (Keys::Text(a), Keys::Text(b)) | (Keys::Global(a), Keys::Global(b)) => {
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
    ) -> impl Iterator<Item = (&'a str, Option<&'a str>)> {
        self.bindings.iter().filter_map(move |m| {
            let rest = m.keys.sequence(global)?.strip_prefix(prefix)?;
            if rest.is_empty() || !self.visible(m) {
                return None;
            }
            let desc = m.description.as_deref().or_else(|| match m.action {
                Binding::Pick => Some("projects.pick"),
                Binding::NewSession => Some("sessions.new"),
                action => DEFAULTS
                    .iter()
                    .find(|entry| entry.2 == action)
                    .map(|entry| entry.1),
            });
            Some((rest, desc))
        })
    }

    pub fn enter(&self) -> Option<Binding> {
        self.bindings
            .iter()
            .find(|m| m.keys == Keys::Enter)
            .map(|m| m.action)
    }

    pub fn control(&self, ch: char) -> Option<Binding> {
        self.bindings
            .iter()
            .find(|m| m.keys == Keys::Ctrl(ch))
            .map(|m| m.action)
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
        DEFAULTS
            .iter()
            .filter_map(|&(_, name, action)| self.hint(action).map(|hint| (name, hint)))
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
    sequence: String,
    global: bool,
    modal: bool,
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
        self.sequence.push(keymap.leader());
    }

    pub fn clear(&mut self) {
        self.global = false;
        self.modal = false;
        self.stream = None;
        self.list = None;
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
        // Local sequences can share a prefix with workspace mappings. A
        // prefix started on one list must never run on a different panel.
        let panel = app.panel();
        let current = (panel, app.focused_list().and_then(|list| list.document));
        if self.sequence.is_empty() && self.stream.as_ref().is_some_and(|s| !s.pending()) {
            self.clear();
        }
        if let Some(origin) = self.list
            && origin != current
            && !(origin.0 == panel && current.1.is_some() && self.queued().is_some())
        {
            // Drain just the unfinished operator's grammar after a refresh.
            // Never dispatch its suffix (e.g. the w of yiw) on the new frame.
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
        // Only explicitly visual shortcuts may consume keys during selection.
        if !self.global
            && (self.sequence.is_empty() || self.list.is_some())
            && let Some(list) = app.panels.get(panel).and_then(|p| p.list.as_ref())
            && let shortcuts = if selecting {
                &list.visual_keys
            } else {
                &list.shortcuts
            }
            && !shortcuts.is_empty()
        {
            self.sequence.push(ch);
            if shortcuts.contains(&self.sequence) {
                let keys = std::mem::take(&mut self.sequence);
                self.clear();
                return Some(Command::ListKey(panel, keys, list.document));
            }
            if shortcuts.iter().any(|k| k.starts_with(&self.sequence)) {
                self.list = Some(current);
                return None;
            }
            self.sequence.pop();
            if self.list.is_some() && current.1.is_none() {
                return binding(self.push(map, ch)?);
            }
        }
        if ch == '\t' {
            return None;
        }
        if self.sequence.is_empty() {
            let explicit = map.bindings.iter().any(|m| {
                m.keys
                    .sequence(false)
                    .is_some_and(|keys| keys.starts_with(ch))
            });
            self.modal = current.1.is_none()
                && (selecting || (!explicit && ch != map.leader()))
                && map.modal.is_some();
        }
        if self.modal {
            let engine = map.modal.as_ref()?;
            let surface = if app.focused_list().is_some() {
                Surface::List
            } else {
                Surface::Workspace
            };
            let result = modal::feed(&mut self.sequence, ch, |keys| {
                engine.parse(surface, keys, Mode::indexed(selecting))
            });
            match result {
                Ok(Some(cmd)) if matches!(cmd.action, Op::Pending(_)) => return None,
                Ok(Some(cmd)) => {
                    self.clear();
                    if cmd.action == Op::Cancel {
                        return Some(Command::Normal);
                    }
                    return Some(Command::Modal(cmd, None));
                }
                Err(error) => {
                    self.clear();
                    return Some(Command::ModalError(error));
                }
                Ok(None) => self.clear(),
            }
        }
        binding(self.push(map, ch)?)
    }

    pub fn push(&mut self, keymap: &Keymap, ch: char) -> Option<Binding> {
        self.sequence.push(ch);
        for explicit in [true, false] {
            let mut partial = false;
            for mapping in keymap.bindings.iter().filter(|m| m.explicit == explicit) {
                let Some(keys) = mapping.keys.sequence(self.global) else {
                    continue;
                };
                if keys == self.sequence {
                    self.clear();
                    return Some(mapping.action);
                }
                partial |= keys.starts_with(&self.sequence);
            }
            if partial {
                return None;
            }
        }
        self.clear();
        None
    }
}
