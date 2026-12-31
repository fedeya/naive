//! Panel identity belongs to one client. A frame supplies geometry separately.
use crate::{SessionId, ViewState};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(u64);

/// Existing panel APIs share the window identity space.
pub type PanelId = WindowId;

impl WindowId {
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

/// A local field owns its text. A draft view borrows the session's existing buffer.
pub enum InputBuffer {
    Local(String),
    Draft(SessionId),
}

/// Typed panel key distinguishing global keys from window-scoped keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PanelKey {
    window: Option<WindowId>,
    local: String,
}

impl PanelKey {
    pub fn global(local: impl Into<String>) -> Self {
        Self {
            window: None,
            local: local.into(),
        }
    }

    pub fn window(window: WindowId, local: impl Into<String>) -> Self {
        Self {
            window: Some(window),
            local: local.into(),
        }
    }

    pub fn parse(raw: &str) -> Self {
        if let Some((window, local)) = raw
            .strip_prefix("@window:")
            .and_then(|rest| rest.split_once(':'))
            && let Ok(id) = window.parse::<u64>()
        {
            return Self {
                window: Some(WindowId(id)),
                local: local.into(),
            };
        }
        Self::global(raw)
    }

    pub fn window_id(&self) -> Option<WindowId> {
        self.window
    }

    pub fn local(&self) -> &str {
        &self.local
    }
}

impl From<&str> for PanelKey {
    fn from(value: &str) -> Self {
        Self::global(value)
    }
}

impl From<String> for PanelKey {
    fn from(value: String) -> Self {
        Self::global(value)
    }
}

impl std::fmt::Display for PanelKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.window {
            Some(id) => write!(f, "@window:{}:{}", id.get(), self.local),
            None => f.write_str(&self.local),
        }
    }
}

pub struct Panel {
    pub title: String,
    pub key: Option<PanelKey>,
    pub input: Option<InputBuffer>,
    pub view: Option<ViewState>,
    /// A plugin window may contain several independently focusable widgets.
    pub owner: Option<WindowId>,
    pub passive: bool,
    pub scrollable: bool,
    pub lines: Option<Vec<String>>,
    pub offset: usize,
    pub list: Option<ListState>,
}

impl Panel {
    pub fn local_key(&self) -> Option<&str> {
        self.key.as_ref().map(PanelKey::local)
    }
}

#[derive(Default)]
pub struct ListState {
    pub document: Option<i64>,
    pub cursor: Option<ItemId>,
    /// The other end of a visual selection.
    pub anchor: Option<ItemId>,
    pub shape: crate::modal::Shape,
    /// Where the cursor was last drawn, in case its item goes away.
    pub position: usize,
    /// Actual row of the cursor in the last frame.
    pub row: usize,
    /// Pending wheel movement. Some(0) keeps the row on subsequent draws.
    pub wheel: Option<isize>,
}

#[derive(Default)]
struct Registry {
    next: u64,
    entries: BTreeMap<PanelId, Panel>,
}

impl Registry {
    fn insert(&mut self, title: String, lines: Option<Vec<String>>) -> PanelId {
        self.next = self.next.checked_add(1).expect("panel ID space exhausted");
        let id = WindowId(self.next);
        self.entries.insert(
            id,
            Panel {
                title,
                key: None,
                input: None,
                view: None,
                owner: None,
                passive: false,
                scrollable: lines.is_some(),
                lines,
                offset: 0,
                list: None,
            },
        );
        id
    }
}

/// The client keeps handles to native surfaces. Additional instances
/// share the same registry, regardless of their title or renderer.
pub struct Panels {
    registry: Registry,
    transcript: PanelId,
    current_view: Option<WindowId>,
    prompt: PanelId,
    draft_view: Option<PanelId>,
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
            current_view: None,
            prompt,
            draft_view: None,
            focused: transcript,
        }
    }
}

impl Panels {
    pub fn focusable(&self, id: PanelId) -> bool {
        self.get(id).is_some_and(|p| !p.passive)
    }

    pub fn transcript(&self) -> PanelId {
        self.current_view.unwrap_or(self.transcript)
    }

    pub fn native_transcript(&self) -> PanelId {
        self.transcript
    }

    pub fn prompt(&self) -> PanelId {
        self.draft_view.unwrap_or(self.prompt)
    }

    pub fn native_prompt(&self) -> PanelId {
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

    pub fn owner(&self, id: PanelId) -> WindowId {
        self.get(id).and_then(|p| p.owner).unwrap_or(id)
    }

    /// The window that a panel works in. The draft works in its conversation.
    pub fn home_window(&self, id: PanelId) -> WindowId {
        if id == self.prompt() {
            self.transcript()
        } else {
            self.owner(id)
        }
    }

    /// The window that qualifies a key, or its panel that has the focus.
    pub fn window_for_key(&self, key: &PanelKey) -> Option<PanelId> {
        let id = key.window_id()?;
        self.registry.entries.contains_key(&id).then_some(())?;
        let focus = self.focused();
        Some(if self.owner(focus) == id { focus } else { id })
    }

    pub fn attach(&mut self, id: PanelId, window: WindowId) {
        if let Some(panel) = self.registry.entries.get_mut(&id) {
            panel.owner = Some(window);
        }
    }

    pub fn window(&self, id: WindowId) -> Option<&ViewState> {
        self.get(id)?.view.as_ref()
    }

    pub(crate) fn views_mut(&mut self) -> impl Iterator<Item = &mut ViewState> {
        self.registry
            .entries
            .values_mut()
            .filter_map(|p| p.view.as_mut())
    }

    pub(crate) fn window_mut(&mut self, id: WindowId) -> Option<&mut ViewState> {
        self.registry.entries.get_mut(&id)?.view.as_mut()
    }

    pub(crate) fn add_window(&mut self, title: String, state: ViewState) -> WindowId {
        let id = self.register(title);
        if let Some(panel) = self.registry.entries.get_mut(&id) {
            panel.view = Some(state);
        }
        id
    }

    pub(crate) fn show_window(&mut self, id: WindowId, title: &str, floating: bool) {
        if let Some(panel) = self.registry.entries.get_mut(&id) {
            title.clone_into(&mut panel.title);
            if let Some(view) = panel.view.as_mut() {
                view.floating = floating;
            }
        }
    }

    pub(crate) fn set_transcript(&mut self, window: Option<WindowId>) {
        self.current_view = window;
    }

    pub fn register(&mut self, title: impl Into<String>) -> PanelId {
        self.registry.insert(title.into(), None)
    }

    fn view(
        &mut self,
        key: PanelKey,
        title: String,
        matches: impl Fn(&Panel) -> bool,
    ) -> (PanelId, &mut Panel) {
        let existing = self
            .iter()
            .find(|(_, p)| p.key.as_ref() == Some(&key) && matches(p))
            .map(|(id, _)| id);
        let id = existing.unwrap_or_else(|| self.register(String::new()));
        let panel = self.registry.entries.get_mut(&id).unwrap();
        panel.key = Some(key);
        panel.title = title;
        (id, panel)
    }

    pub fn text(
        &mut self,
        key: impl Into<PanelKey>,
        title: String,
        text: Option<&str>,
        scrollable: bool,
    ) -> PanelId {
        let (id, panel) = self.view(key.into(), title, |p| p.lines.is_some());
        panel.passive = text.is_none();
        let lines = text.map(text_lines).unwrap_or_default();
        panel.offset = if scrollable {
            panel.offset.min(lines.len().saturating_sub(1))
        } else {
            0
        };
        panel.scrollable = scrollable;
        panel.lines = Some(lines);
        id
    }

    pub fn input(&mut self, key: impl Into<PanelKey>, title: String, initial: String) -> PanelId {
        let (id, panel) = self.view(key.into(), title, |p| {
            matches!(p.input, Some(InputBuffer::Local(_)))
        });
        panel.input.get_or_insert(InputBuffer::Local(initial));
        id
    }

    pub fn draft(
        &mut self,
        key: impl Into<PanelKey>,
        title: String,
        session: SessionId,
    ) -> PanelId {
        let (id, panel) = self.view(
            key.into(),
            title,
            |p| matches!(p.input, Some(InputBuffer::Draft(bound)) if bound == session),
        );
        panel.owner = None;
        panel.input = Some(InputBuffer::Draft(session));
        id
    }

    pub(crate) fn edit(&mut self, id: PanelId, text: String) {
        if let Some(InputBuffer::Local(value)) = self
            .registry
            .entries
            .get_mut(&id)
            .and_then(|p| p.input.as_mut())
        {
            *value = text;
        }
    }

    /// Let a primary document share the lifetime and focus identity of its window.
    pub fn window_document(&mut self, id: WindowId, key: Option<PanelKey>) {
        if let Some(p) = self.registry.entries.get_mut(&id)
            && p.view.is_some()
            && p.key != key
        {
            p.list = key.as_ref().map(|_| ListState::default());
            p.key = key;
        }
    }

    pub fn list_id(&self, key: &PanelKey) -> Option<PanelId> {
        self.iter()
            .find(|(_, p)| p.list.is_some() && p.key.as_ref() == Some(key))
            .map(|(id, _)| id)
    }

    pub fn document_panel(&mut self, key: impl Into<PanelKey>, title: String) -> PanelId {
        let (id, panel) = self.view(key.into(), title, |p| p.list.is_some());
        panel.list.get_or_insert_default();
        id
    }

    pub fn document(
        &mut self,
        id: PanelId,
        generation: i64,
        cursor: Option<ItemId>,
        anchor: Option<ItemId>,
        shape: crate::modal::Shape,
    ) {
        if let Some(list) = self.list_mut(id) {
            list.document = Some(generation);
            list.cursor = cursor;
            list.anchor = anchor;
            list.shape = shape;
            list.wheel = None;
        }
    }

    pub fn select_draft(&mut self, session: SessionId) {
        let was_prompt = self.focused == self.prompt();
        let draft = self.iter().find_map(|(id, p)| {
            matches!(p.input, Some(InputBuffer::Draft(bound)) if session == bound).then_some(id)
        });
        self.draft_view = draft;
        if was_prompt {
            self.focused = self.prompt();
        }
    }

    pub fn retain_views(&mut self, active: Option<SessionId>, keep: impl Fn(PanelId) -> bool) {
        let was_prompt = self.focused == self.prompt();
        let mounted: std::collections::HashSet<_> = self
            .iter()
            .filter(|(id, _)| keep(*id))
            .filter_map(|(id, p)| p.owner.or_else(|| p.view.as_ref().map(|_| id)))
            .collect();
        let removed: Vec<_> = self
            .iter()
            .filter(|(id, p)| {
                p.key.is_some()
                    && p.view.is_none()
                    && !keep(*id)
                    && (matches!(p.input, Some(InputBuffer::Draft(_)))
                        || p.owner.is_none_or(|id| mounted.contains(&id)))
            })
            .map(|(id, _)| id)
            .collect();
        for id in removed {
            self.remove(id);
        }
        if let Some(session) = active {
            self.select_draft(session);
        } else {
            self.draft_view = None;
        }
        if was_prompt {
            self.focused = self.prompt();
        }
    }

    pub(crate) fn list_mut(&mut self, id: PanelId) -> Option<&mut ListState> {
        self.registry.entries.get_mut(&id)?.list.as_mut()
    }

    pub fn select(&mut self, id: PanelId, key: Option<ItemId>) {
        if let Some(list) = self.list_mut(id) {
            list.cursor = key;
            list.wheel = None;
        }
    }

    /// Start a selection at an item, or end it with `None`.
    pub fn set_anchor(&mut self, id: PanelId, key: Option<ItemId>) {
        if let Some(list) = self.list_mut(id) {
            list.anchor = key;
            list.shape = Default::default();
        }
    }

    /// Remember what a frame shows under the cursor.
    pub fn place_cursor(&mut self, id: PanelId, key: ItemId, position: usize, row: usize) {
        if let Some(list) = self.list_mut(id) {
            list.cursor = Some(key);
            list.position = position;
            list.row = row;
            if list.wheel.is_some() {
                list.wheel = Some(0);
            }
        }
    }

    pub fn add_text(&mut self, title: impl Into<String>, text: impl AsRef<str>) -> PanelId {
        let lines = text_lines(text.as_ref());
        self.registry.insert(title.into(), Some(lines))
    }

    pub fn remove(&mut self, id: PanelId) -> bool {
        if self.window(id).is_some() {
            return false;
        }
        self.retire(id)
    }

    pub(crate) fn retire_children(&mut self, id: WindowId) {
        let children: Vec<_> = self
            .iter()
            .filter_map(|(child, p)| (p.owner == Some(id)).then_some(child))
            .collect();
        for child in children {
            self.retire(child);
        }
    }

    pub(crate) fn retire(&mut self, id: PanelId) -> bool {
        if [self.transcript, self.prompt].contains(&id) {
            return false;
        }
        let Some(panel) = self.registry.entries.remove(&id) else {
            return false;
        };
        if panel.view.is_some() {
            self.retire_children(id);
        }
        if self.current_view == Some(id) {
            self.current_view = None;
        }
        if self.draft_view == Some(id) {
            self.draft_view = None;
        }
        if self.focused == id {
            self.focused = self.transcript;
        }
        true
    }

    pub(crate) fn focus(&mut self, id: PanelId) -> bool {
        if id == self.focused || !self.focusable(id) {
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

fn text_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.replace(char::is_control, " "))
        .collect()
}
