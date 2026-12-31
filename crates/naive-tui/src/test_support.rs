//! Access to frontend state for integration tests with the Lua runtime.
use super::*;
pub use crate::{
    editor::{Edit, Editors, Vim},
    graphics::PIXELS,
    input::{Dispatch, Hits},
    palette::Palette,
    selection::{Follow, Gesture},
    view::{Options, blend, dim_inactive, render},
};
pub use naive_ui::{FloatNode, KeyPreview, Theme, Workspace};
pub mod input {
    pub use crate::input::{binding_command, command};
}
pub mod float {
    pub use crate::float::{Layer, Pending, Reply, draw, event};
}
pub mod terminal {
    pub use crate::terminal::{Terminal, content_size};
}
pub mod document {
    pub use crate::document::draw;
}

impl Tui {
    pub fn attach_view(&mut self, id: ClientId, view: View) {
        self.screen.attach(id, view);
    }
    pub fn accept(&mut self, id: ClientId, event: Event) {
        self.screen.accept(id, event);
    }
    pub fn hits(&self) -> &Hits {
        &self.hits
    }
    pub fn set_hits(&mut self, hits: Hits) {
        self.hits = hits;
    }
    pub fn editors(&mut self) -> &mut Editors {
        &mut self.editors
    }
    pub fn repeat_until(&mut self) -> &mut Option<Instant> {
        &mut self.input.repeat_until
    }
    pub fn terminal_children(&self) -> &HashMap<ResourceId, Child> {
        &self.terminals.children
    }
    pub fn attaching(&self) -> &HashMap<ResourceId, Vec<Event>> {
        &self.terminals.attaching
    }
    pub fn dispatch_key(&mut self, app: &mut App, event: Event) -> Dispatch {
        self.handle_editor_or_keymap(app, event)
    }
}

impl TerminalOutput {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
    pub fn new(id: u64, bytes: Vec<u8>) -> Self {
        Self { id, bytes }
    }
}
