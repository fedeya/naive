//! Resolved styles shared by all views. The frontend never calls Lua for a glyph.
use std::collections::HashMap;

#[derive(Default)]
pub struct Theme {
    pub styles: HashMap<String, Paint>,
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
