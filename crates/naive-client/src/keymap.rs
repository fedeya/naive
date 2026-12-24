//! Character sequences and single Ctrl chords. Only complete mappings resolve to actions.
//! The frontend supplies the targets from its last presented frame.
use crate::Direction;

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
}

const DEFAULTS: &[(&str, &str, Binding)] = &[
    ("i", "prompt.insert", Binding::Insert),
    ("q", "quit", Binding::Quit),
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

pub const DEFAULT_LEADER: char = ' ';

#[derive(Clone, PartialEq)]
enum Keys {
    Text(String),
    Ctrl(char),
}

impl Keys {
    fn conflicts(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a.starts_with(b) || b.starts_with(a),
            _ => self == other,
        }
    }
}

#[derive(Clone)]
struct Mapping {
    keys: Keys,
    hint: String,
    action: Binding,
    description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertAction {
    Escape,
    Run(Binding),
}

#[derive(Clone)]
pub struct Keymap {
    pub insert_timeout: std::time::Duration,
    insert: Vec<(String, InsertAction)>,
    /// Control chord that substitutes for the leader in any input mode.
    pub prefix: Option<char>,
    leader: char,
    bindings: Vec<Mapping>,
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
            insert_timeout: std::time::Duration::from_millis(Self::DEFAULT_INSERT_TIMEOUT_MS),
            insert: Vec::new(),
            prefix: Some('a'),
            leader,
            bindings: Vec::new(),
        };
        for &(keys, _, action) in DEFAULTS {
            map.bind(keys, action);
        }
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
        Self::control_chord(keys).map_or_else(|| Keys::Text(self.expand(keys)), Keys::Ctrl)
    }

    fn bind(&mut self, keys: &str, action: Binding) {
        let label = keys.replace(' ', "<space>");
        let keys = self.keys(keys);
        let hint = match &keys {
            Keys::Ctrl(ch) => format!("Ctrl-{ch}"),
            Keys::Text(_) if self.leader.is_whitespace() => label,
            Keys::Text(_) => self.expand(&label),
        };
        // The last mapping wins, including conflicts between a single key
        // and a longer mapping. No delay to disambiguate a complete command.
        self.bindings.retain(|m| !m.keys.conflicts(&keys));
        self.bindings.push(Mapping {
            keys,
            hint,
            action,
            description: None,
        });
    }

    pub fn set(&mut self, keys: &str, command: Option<&str>) -> Result<(), String> {
        let action = match command {
            Some("projects.pick") => Some(Binding::Pick),
            Some("sessions.new") => Some(Binding::NewSession),
            Some(name) => Some(
                DEFAULTS
                    .iter()
                    .find(|(_, cmd, _)| *cmd == name)
                    .ok_or_else(|| format!("Unknown command · {name}"))?
                    .2,
            ),
            None => None,
        };
        self.set_binding(keys, action)
    }

    pub fn set_binding(&mut self, keys: &str, action: Option<Binding>) -> Result<(), String> {
        if keys.is_empty() || keys.chars().any(char::is_control) {
            return Err("Key sequences must contain printable characters".into());
        }
        if matches!(self.keys(keys), Keys::Ctrl('c' | 'i' | 'm')) {
            return Err("Ctrl-c, Tab and Enter are reserved".into());
        }
        if let Some(action) = action {
            self.bind(keys, action);
        } else {
            let expanded = self.keys(keys);
            self.bindings.retain(|m| m.keys != expanded);
        }
        Ok(())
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

    pub fn describe(&mut self, keys: &str, description: String) {
        let keys = self.keys(keys);
        if let Some(mapping) = self.bindings.iter_mut().find(|m| m.keys == keys) {
            mapping.description = Some(description.replace(char::is_control, " "));
        }
    }

    /// Matches after leader expansion, conflicts and deletions. The caller
    /// decides how to group the remaining keystrokes for presentation.
    pub fn continuations<'a>(
        &'a self,
        prefix: &'a str,
    ) -> impl Iterator<Item = (&'a str, Option<&'a str>)> {
        self.bindings.iter().filter_map(move |m| {
            let Keys::Text(keys) = &m.keys else {
                return None;
            };
            let rest = keys.strip_prefix(prefix)?;
            if rest.is_empty() {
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

    pub fn control(&self, ch: char) -> Option<Binding> {
        self.bindings
            .iter()
            .find(|m| m.keys == Keys::Ctrl(ch))
            .map(|m| m.action)
    }

    /// Callbacks still reachable from either input mode after remapping.
    pub fn callback_ids(&self) -> impl Iterator<Item = usize> + '_ {
        let normal = self.bindings.iter().map(|mapping| mapping.action);
        let insert = self.insert.iter().filter_map(|(_, action)| match action {
            InsertAction::Run(binding) => Some(*binding),
            InsertAction::Escape => None,
        });
        normal.chain(insert).filter_map(|binding| match binding {
            Binding::Callback(id) => Some(id),
            _ => None,
        })
    }

    pub fn hints(&self) -> impl Iterator<Item = (Binding, &str)> {
        self.bindings.iter().map(|m| (m.action, m.hint.as_str()))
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
            .find(|m| m.action == action)
            .map(|m| m.hint.as_str())
    }
}

/// Private to one input stream. A partial sequence produces no command.
#[derive(Default)]
pub struct PendingKeys(String);

impl PendingKeys {
    pub fn prefix(&self) -> &str {
        &self.0
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn push(&mut self, keymap: &Keymap, ch: char) -> Option<Binding> {
        self.0.push(ch);
        for mapping in &keymap.bindings {
            let Keys::Text(keys) = &mapping.keys else {
                continue;
            };
            if *keys == self.0 {
                self.clear();
                return Some(mapping.action);
            }
            if keys.starts_with(&self.0) {
                return None;
            }
        }
        self.clear();
        None
    }
}
