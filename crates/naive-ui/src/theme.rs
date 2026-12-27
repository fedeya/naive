//! Resolved styles shared by all views. The frontend never calls Lua for a glyph.
use std::collections::HashMap;

use crate::Span;

#[derive(Default)]
pub struct Theme {
    pub styles: HashMap<String, Paint>,
    pub gutter: u16,
    pub prompt: MessageStyle,
    pub message: MessageStyle,
}

#[derive(Clone, Copy, Default)]
pub struct Paint {
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
    pub underline: bool,
    pub strikethrough: bool,
    pub reverse: bool,
    pub bold: bool,
    pub italic: bool,
    /// The background keeps its color in panels without focus.
    pub lit: bool,
}

#[derive(Clone, Default)]
pub struct MessageStyle {
    pub background: Option<String>,
    pub prefix: Span,
    pub margin: u8,
    pub padding: u8,
    pub top: u8,
    pub bottom: u8,
    pub before: u8,
    pub after: u8,
}
