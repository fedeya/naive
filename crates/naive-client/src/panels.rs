//! Panel identity belongs to one client. A frame supplies geometry separately.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PanelId(u64);

impl PanelId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Lua distinguishes the number 1 from the string "1".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ItemId {
    Integer(i64),
    Text(String),
}

pub struct Panel {
    pub title: String,
    pub lines: Option<Vec<String>>,
    pub offset: usize,
    pub list: Option<ListState>,
}

pub struct ListState {
    pub key: String,
    pub cursor: Option<ItemId>,
    active: Option<ItemId>,
    follow_active: bool,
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
                list: None,
            },
        );
        id
    }
}

/// The client keeps handles to its two editing surfaces. Additional instances
/// share the same registry, regardless of their title or renderer.
pub struct Panels {
    registry: Registry,
    transcript: PanelId,
    prompt: PanelId,
    focused: PanelId,
}

impl Default for Panels {
    fn default() -> Self {
        let mut registry = Registry::default();
        let transcript = registry.insert("Transcript".into(), None);
        let prompt = registry.insert("Prompt".into(), None);
        Self {
            registry,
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

    pub fn list(
        &mut self,
        key: &str,
        title: String,
        active: Option<ItemId>,
        follow_active: bool,
    ) -> PanelId {
        let existing = self
            .iter()
            .find(|(_, p)| p.list.as_ref().is_some_and(|l| l.key == key))
            .map(|(id, _)| id);
        let id = existing.unwrap_or_else(|| self.register(String::new()));
        let panel = self.registry.entries.get_mut(&id).unwrap();
        panel.title = title;
        let cursor = panel
            .list
            .take()
            .filter(|old| !follow_active || old.active == active)
            .and_then(|old| old.cursor);
        panel.list = Some(ListState {
            key: key.into(),
            cursor,
            active,
            follow_active,
        });
        id
    }

    pub fn retain_lists(&mut self, keep: impl Fn(PanelId) -> bool) {
        let removed: Vec<_> = self
            .iter()
            .filter(|(id, p)| p.list.is_some() && !keep(*id))
            .map(|(id, _)| id)
            .collect();
        for id in removed {
            self.remove(id);
        }
    }

    pub fn select(&mut self, id: PanelId, key: Option<ItemId>) {
        if let Some(panel) = self.registry.entries.get_mut(&id)
            && let Some(list) = &mut panel.list
        {
            list.cursor = key;
        }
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
        if [self.transcript, self.prompt].contains(&id) {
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
        if let Some(list) = self
            .registry
            .entries
            .get_mut(&self.focused)
            .and_then(|p| p.list.as_mut())
            && list.follow_active
        {
            list.cursor = list.active.clone();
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
