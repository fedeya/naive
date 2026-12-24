//! Resolved styles shared by all views. The frontend never calls Lua for a glyph.
use std::collections::HashMap;

use crate::Span;

#[derive(Default)]
pub struct Theme {
    pub styles: HashMap<String, Paint>,
    pub backgrounds: HashMap<String, [u8; 3]>,
    pub activity_before: u8,
    pub spinner: Option<Spinner>,
    pub progress: HashMap<String, Vec<Span>>,
    pub gutter: u16,
    pub prompt: MessageStyle,
    pub message: MessageStyle,
}

pub struct Spinner {
    pub interval: std::time::Duration,
    pub frames: Vec<Vec<Span>>,
}

#[derive(Clone, Copy, Default)]
pub struct Paint {
    pub color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
}

#[derive(Default)]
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
