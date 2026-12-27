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

const NAMED: &[&str] = &[
    "CR", "Esc", "Tab", "BS", "Del", "Up", "Down", "Left", "Right", "Home", "End", "PageUp",
    "PageDown",
];

/// Split a mapping such as `gg` or `<C-n>` into keys with one canonical spelling.
pub fn parse_keys(text: &str) -> Result<Vec<String>, String> {
    let mut keys = Vec::new();
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let Some(end) = rest.find('>').filter(|&end| ch == '<' && end > 1) else {
            if ch.is_control() {
                return Err("Key sequences must contain printable characters".into());
            }
            keys.push(ch.to_string());
            rest = &rest[ch.len_utf8()..];
            continue;
        };
        keys.push(special(&rest[1..end]).ok_or_else(|| format!("Unknown key · {text}"))?);
        rest = &rest[end + 1..];
    }
    if keys.is_empty() {
        return Err("Expected a key".into());
    }
    Ok(keys)
}

fn special(name: &str) -> Option<String> {
    let mut parts: Vec<_> = name.split('-').collect();
    let base = parts.pop()?;
    let has = |flag: &str| parts.iter().any(|part| part.eq_ignore_ascii_case(flag));
    let (ctrl, alt, shift) = (has("C"), has("A") || has("M"), has("S"));
    if parts.len() != usize::from(ctrl) + usize::from(alt) + usize::from(shift) {
        return None;
    }
    let base = match base.to_ascii_lowercase().as_str() {
        "enter" | "return" => "CR",
        "space" => " ",
        "lt" => "<",
        lower => match NAMED.iter().find(|name| name.eq_ignore_ascii_case(lower)) {
            Some(name) => name,
            None => base,
        },
    };
    key_name(base, ctrl, alt, shift)
}

/// The canonical name of one key press. Shift is part of a printable character.
pub fn key_name(base: &str, ctrl: bool, alt: bool, shift: bool) -> Option<String> {
    let named = NAMED.contains(&base);
    if !named && base.chars().count() != 1 {
        return None;
    }
    if !named && !ctrl && !alt {
        return Some(base.into());
    }
    let mut name = String::from("<");
    for (flag, on) in [("C-", ctrl), ("A-", alt), ("S-", shift && named)] {
        if on {
            name.push_str(flag);
        }
    }
    name.push_str(&if ctrl && !named {
        base.to_lowercase()
    } else {
        base.into()
    });
    name.push('>');
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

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
