//! The Lua handle identifies a session draft without copying its text into a view.
use super::Resource;
use mlua::{AnyUserData, Error, Function, Result, Table};
use naive_client::{Keymap, ResourceId, SessionId};
use naive_ui::{InputView, Span};
use std::collections::BTreeMap;

pub(super) struct InputSpec {
    pub key: String,
    pub title: String,
    pub draft: Option<SessionId>,
    pub max_rows: Option<u16>,
    pub initial: String,
    pub actions: InputActions,
    pub view: InputView,
}

pub(super) struct InputActions {
    pub submit: Function,
    pub controls: BTreeMap<char, Function>,
}

fn text(node: &Table, key: &str, default: &str) -> Result<String> {
    Ok(node
        .get::<Option<String>>(key)?
        .as_deref()
        .unwrap_or(default)
        .replace(char::is_control, " "))
}

impl InputSpec {
    pub fn parse(node: &Table, key: String, title: String) -> Result<Self> {
        let draft = node
            .get::<Option<AnyUserData>>("buffer")?
            .map(|handle| match handle.borrow::<Resource>()?.0 {
                ResourceId::Draft(id) => Ok(id),
                _ => Err(Error::runtime("ui.input requires a draft resource")),
            })
            .transpose()?;
        if draft.is_some() && node.contains_key("initial")? {
            return Err(Error::runtime("A bound input cannot have an initial value"));
        }
        let vim = node.get::<bool>("vim")?;
        if vim && draft.is_none() {
            return Err(Error::runtime("Vim editing needs a draft buffer"));
        }
        let badge = if let Some(span) = node.get::<Option<Table>>("badge")? {
            Some(Span {
                text: text(&span, "text", "")?,
                style: text(&span, "style", "text")?,
                ..Default::default()
            })
        } else {
            None
        };
        let mut controls = BTreeMap::new();
        if let Some(keys) = node.get::<Option<Table>>("insert_keys")? {
            for pair in keys.pairs::<String, Function>() {
                let (key, callback) = pair?;
                let ch = Keymap::control_chord(&key)
                    .ok_or_else(|| Error::runtime("Input shortcuts must use <C-letter>"))?;
                if matches!(ch, 'c' | 'i' | 'm') {
                    return Err(Error::runtime("Ctrl-c, Tab and Enter are reserved"));
                }
                if controls.insert(ch, callback).is_some() {
                    return Err(Error::runtime("Duplicate input shortcut"));
                }
            }
        }
        Ok(Self {
            view: InputView {
                vim,
                controls: controls.keys().copied().collect(),
                placeholder: text(node, "placeholder", &title)?,
                border: node.get("border")?,
                padded: vim && node.get("padded")?,
                label: text(node, "label", "")?,
                badge,
                hint: text(node, "hint", "")?,
            },
            key,
            max_rows: node.get("max_rows")?,
            title,
            draft,
            initial: text(node, "initial", "")?,
            actions: InputActions {
                submit: node.get("on_submit")?,
                controls,
            },
        })
    }
}
