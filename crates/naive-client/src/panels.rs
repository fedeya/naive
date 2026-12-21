//! Panel identity belongs to one client. A frame supplies geometry separately.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PanelId(u64);

impl PanelId {
    pub fn get(self) -> u64 {
        self.0
    }
}

pub struct Panel {
    pub title: String,
    pub lines: Option<Vec<String>>,
    pub offset: usize,
}

#[derive(Default)]
struct Registry {
    next: u64,
    entries: BTreeMap<PanelId, Panel>,
}

impl Registry {
    fn insert(&mut self, title: String, lines: Option<Vec<String>>) -> PanelId {
        // Never recycle the ID of a closed panel. An event can outlive its frame.
        self.next = self.next.checked_add(1).expect("panel ID space exhausted");
        let id = PanelId(self.next);
        self.entries.insert(
            id,
            Panel {
                title,
                lines,
                offset: 0,
            },
        );
        id
    }
}

/// The stock layout keeps handles to its three surfaces. Additional instances
/// share the same registry, regardless of their title or renderer.
pub struct Panels {
    registry: Registry,
    sessions: PanelId,
    transcript: PanelId,
    prompt: PanelId,
    focused: PanelId,
}

impl Default for Panels {
    fn default() -> Self {
        let mut registry = Registry::default();
        let sessions = registry.insert("Sessions".into(), None);
        let transcript = registry.insert("Transcript".into(), None);
        let prompt = registry.insert("Prompt".into(), None);
        Self {
            registry,
            sessions,
            transcript,
            prompt,
            focused: transcript,
        }
    }
}

impl Panels {
    pub fn transcript(&self) -> PanelId {
        self.transcript
    }

    pub fn sessions(&self) -> PanelId {
        self.sessions
    }

    pub fn prompt(&self) -> PanelId {
        self.prompt
    }

    pub fn focused(&self) -> PanelId {
        self.focused
    }

    pub fn get(&self, id: PanelId) -> Option<&Panel> {
        self.registry.entries.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (PanelId, &Panel)> {
        self.registry.entries.iter().map(|(&id, panel)| (id, panel))
    }

    pub fn register(&mut self, title: impl Into<String>) -> PanelId {
        self.registry.insert(title.into(), None)
    }

    pub fn add_text(&mut self, title: impl Into<String>, text: impl AsRef<str>) -> PanelId {
        let lines = text
            .as_ref()
            .lines()
            .map(|line| line.replace(char::is_control, " "))
            .collect();
        self.registry.insert(title.into(), Some(lines))
    }

    pub fn remove(&mut self, id: PanelId) -> bool {
        if [self.sessions, self.transcript, self.prompt].contains(&id) {
            return false;
        }
        if self.registry.entries.remove(&id).is_none() {
            return false;
        }
        if self.focused == id {
            self.focused = self.transcript;
        }
        true
    }

    pub(crate) fn focus(&mut self, id: PanelId) -> bool {
        if id == self.focused || self.get(id).is_none() {
            return false;
        }
        self.focused = id;
        true
    }

    pub(crate) fn scroll(&mut self, id: PanelId, step: isize, height: usize) {
        if let Some(panel) = self.registry.entries.get_mut(&id)
            && let Some(lines) = &panel.lines
        {
            let last = lines.len().saturating_sub(height);
            panel.offset = panel.offset.min(last).saturating_add_signed(step).min(last);
        }
    }
}
