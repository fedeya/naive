//! A modal dialog above the workspace. Its owner decides what it shows and what
//! its keys do. The client holds only the text field and the mode.
use crate::Mode;
use std::path::Path;

/// A filesystem root may not have a final component.
pub fn project_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

/// Never reused, so an event cannot reach the dialog that replaced its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatId(pub(crate) u64);

pub struct Float {
    pub(crate) id: FloatId,
    pub mode: Mode,
    pub text: String,
    pub multiline: bool,
    keys: Vec<(Mode, Vec<String>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FloatAction {
    /// The user dismissed the dialog without one of its own keys.
    Close,
    Key(String),
    Edit {
        text: String,
        mode: Mode,
    },
    /// The rendered view under the pointer and its zero-based row.
    Click {
        view: usize,
        row: usize,
    },
    Scroll {
        view: usize,
        step: isize,
        at: Pointer,
    },
    /// Cells that the pointer moved with the left button down.
    Drag {
        view: usize,
        columns: i32,
        rows: i32,
    },
}

/// A cell inside a view of the given size. Both count from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub column: u16,
    pub row: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyMatch {
    Complete,
    Partial,
    None,
}

impl Float {
    pub fn new(mode: Mode, text: String, keys: Vec<(Mode, Vec<String>)>) -> Self {
        Self {
            id: FloatId(0),
            mode,
            text,
            multiline: false,
            keys,
        }
    }

    pub fn id(&self) -> FloatId {
        self.id
    }

    pub fn find(&self, pressed: &[String]) -> KeyMatch {
        let mut found = KeyMatch::None;
        for (mode, keys) in &self.keys {
            if *mode == self.mode && keys.starts_with(pressed) {
                if keys.len() == pressed.len() {
                    return KeyMatch::Complete;
                }
                found = KeyMatch::Partial;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_keys;

    #[test]
    fn mappings_have_one_spelling_and_partial_sequences_wait() {
        assert_eq!(parse_keys("<c-N>").unwrap(), ["<C-n>"]);
        assert_eq!(parse_keys("g<Enter>").unwrap(), ["g", "<CR>"]);
        assert_eq!(parse_keys("<lt>ñ< ").unwrap(), ["<", "ñ", "<", " "]);
        assert_eq!(parse_keys("<s-tab>").unwrap(), ["<S-Tab>"]);
        for bad in ["", "<nope>", "<X-a>", "<C-C-a>", "\n"] {
            assert!(parse_keys(bad).is_err(), "{bad:?}");
        }
        let float = Float::new(
            Mode::Normal,
            String::new(),
            vec![
                (Mode::Normal, parse_keys("gg").unwrap()),
                (Mode::Insert, parse_keys("<C-n>").unwrap()),
            ],
        );
        let key = |text: &str| float.find(&parse_keys(text).unwrap());
        assert_eq!(key("g"), KeyMatch::Partial);
        assert_eq!(key("gg"), KeyMatch::Complete);
        assert_eq!(key("<C-n>"), KeyMatch::None);
    }
}
