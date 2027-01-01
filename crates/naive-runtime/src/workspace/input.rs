//! The Lua handle identifies a session draft without copying its text into a view.
use super::Resource;
use mlua::{AnyUserData, Error, Function, Result, Table};
use naive_client::{InputAction, Keymap, ResourceId, SessionId};
use naive_ui::{Conceal, InputView};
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
    pub controls: BTreeMap<InputAction, Function>,
}

fn text(node: &Table, key: &str, default: &str) -> Result<String> {
    Ok(node
        .get::<Option<String>>(key)?
        .as_deref()
        .unwrap_or(default)
        .replace(char::is_control, " "))
}

fn conceal(
    node: &Table,
    app: &naive_client::App,
    vim: bool,
    draft: Option<naive_client::SessionId>,
) -> Result<std::rc::Rc<[Conceal]>> {
    let Some(callback) = node.get::<Option<Function>>("conceal")? else {
        return Ok(Default::default());
    };
    if !vim {
        return Err(Error::runtime("Conceal requires a modal draft"));
    }
    let session = draft
        .and_then(|id| app.sessions().get(id.index()))
        .ok_or_else(|| Error::runtime("Missing draft"))?;
    let source = &session.draft;
    let mode = if app.mode() == naive_client::Mode::Insert {
        "i"
    } else {
        "n"
    };
    let (rows, keep) =
        callback.call::<(Option<Table>, bool)>((source.as_str(), session.id.index() + 1, mode))?;
    let Some(rows) = rows else {
        return Ok(Default::default());
    };
    let mut spans = Vec::new();
    let mut previous = 0;
    for row in rows.sequence_values::<Table>() {
        let row = row?;
        let start = row.get::<usize>("start")?;
        let end = row.get::<usize>("finish")?;
        if start < previous
            || start >= end
            || !source.is_char_boundary(start)
            || !source.is_char_boundary(end)
        {
            return Err(Error::runtime(
                "Expected ordered, non-overlapping UTF-8 conceal ranges",
            ));
        }
        spans.push(Conceal {
            range: start..end,
            keep,
            text: text(&row, "text", "")?,
        });
        previous = end;
    }
    Ok(spans.into())
}

impl InputSpec {
    pub fn parse(
        node: &Table,
        key: String,
        title: String,
        app: &naive_client::App,
    ) -> Result<Self> {
        let draft = node
            .get::<Option<AnyUserData>>("buffer")?
            .map(|handle| match handle.borrow::<Resource>()?.id {
                ResourceId::Draft(id) => Ok(id),
                _ => Err(Error::runtime("ui.input requires a draft resource")),
            })
            .transpose()?;
        if draft.is_some() && node.contains_key("initial")? {
            return Err(Error::runtime("A bound input cannot have an initial value"));
        }
        let vim = node.get::<bool>("vim")?;
        if let Some(id) = draft
            && app.sessions().get(id.index()).is_none_or(|s| s.deleted)
        {
            return Err(Error::runtime("Draft session no longer exists"));
        }
        for key in [
            "border",
            "background",
            "padding",
            "top",
            "bottom",
            "margin_top",
            "footer",
            "label",
            "badge",
            "hint",
        ] {
            if node.contains_key(key)? {
                return Err(Error::runtime(format!(
                    "Use ui.frame and ui.text instead of ui.input.{key}"
                )));
            }
        }
        let mut controls = BTreeMap::new();
        if let Some(keys) = node.get::<Option<Table>>("insert_keys")? {
            for pair in keys.pairs::<String, Function>() {
                let (key, callback) = pair?;
                let action = match key.as_str() {
                    "<Tab>" => InputAction::Control('\t'),
                    "<Esc>" => InputAction::Control('\x1b'),
                    "<Up>" => InputAction::Up,
                    "<Down>" => InputAction::Down,
                    _ => match Keymap::control_chord(&key) {
                        Some('c' | 'i' | 'm') | None => {
                            return Err(Error::runtime(
                                "Use <Tab>, <Esc>, <Up>, <Down> or a control chord other than Ctrl-c, Ctrl-i or Ctrl-m",
                            ));
                        }
                        Some(ch) => InputAction::Control(ch),
                    },
                };
                if controls.insert(action, callback).is_some() {
                    return Err(Error::runtime("Duplicate input shortcut"));
                }
            }
        }

        Ok(Self {
            view: InputView {
                vim,
                conceal: conceal(node, app, vim, draft)?,
                controls: controls.keys().copied().collect(),
                placeholder: text(node, "placeholder", &title)?,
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
