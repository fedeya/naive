//! The Lua handle identifies a session draft without copying its text into a view.
use super::Resource;
use mlua::{AnyUserData, Error, Function, Result, Table};
use naive_client::{Keymap, ResourceId, SessionId};
use naive_ui::{Bounds, Completion, Conceal, Footer, InputView, Span};
use std::collections::BTreeMap;

pub(super) struct InputSpec {
    pub key: String,
    pub title: String,
    pub draft: Option<SessionId>,
    pub max_rows: Option<u16>,
    pub initial: String,
    pub actions: InputActions,
    pub view: InputView,
    footer: Option<Function>,
    complete: Option<Function>,
}

pub(super) struct InputActions {
    pub submit: Function,
    pub controls: BTreeMap<char, Function>,
    /// Click actions by footer span, the left side first.
    pub footer: Vec<Option<Function>>,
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
        if vim && draft.is_none() {
            return Err(Error::runtime("Vim editing needs a draft buffer"));
        }
        if let Some(id) = draft
            && app.sessions().get(id.index()).is_none_or(|s| s.deleted)
        {
            return Err(Error::runtime("Draft session no longer exists"));
        }
        let badge = if let Some(span) = node.get::<Option<Table>>("badge")? {
            Some(Span {
                text: text(&span, "text", "")?,
                style: text(&span, "style", "text")?,
                background: span.get::<Option<String>>("background")?,
                ..Default::default()
            })
        } else {
            None
        };
        let complete = node.get::<Option<Function>>("complete")?;
        if complete.is_some() && !vim {
            return Err(Error::runtime("Completion requires a modal draft"));
        }
        let mut controls = BTreeMap::new();
        if let Some(keys) = node.get::<Option<Table>>("insert_keys")? {
            for pair in keys.pairs::<String, Function>() {
                let (key, callback) = pair?;
                let ch = match key.as_str() {
                    "<Tab>" => '\t',
                    "<Esc>" => '\x1b',
                    _ => match Keymap::control_chord(&key) {
                        Some('c' | 'i' | 'm') | None => {
                            return Err(Error::runtime(
                                "Use <Tab>, <Esc> or a control chord other than Ctrl-c, Ctrl-i or Ctrl-m",
                            ));
                        }
                        Some(ch) => ch,
                    },
                };
                if controls.insert(ch, callback).is_some() {
                    return Err(Error::runtime("Duplicate input shortcut"));
                }
            }
        }
        let footer = node.get::<Option<Function>>("footer")?;
        Ok(Self {
            view: InputView {
                vim,
                conceal: conceal(node, app, vim, draft)?,
                completions: Default::default(),
                completion_hint: Vec::new(),
                controls: controls.keys().copied().collect(),
                placeholder: text(node, "placeholder", &title)?,
                border: node.get("border")?,
                background: node.get("background")?,
                margin_top: node.get::<Option<u8>>("margin_top")?.unwrap_or_default(),
                padding: node.get::<Option<u8>>("padding")?.unwrap_or_default(),
                top: node.get::<Option<u8>>("top")?.unwrap_or_default(),
                bottom: node.get::<Option<u8>>("bottom")?.unwrap_or_default(),
                footer: footer.as_ref().map(|_| Footer::default()),
                label: text(node, "label", "")?,
                badge,
                hint: text(node, "hint", "")?,
            },
            footer,
            complete,
            key,
            max_rows: node.get("max_rows")?,
            title,
            draft,
            initial: text(node, "initial", "")?,
            actions: InputActions {
                submit: node.get("on_submit")?,
                controls,
                footer: Vec::new(),
            },
        })
    }

    pub fn complete(&mut self, draft: &str) -> Result<()> {
        let Some(complete) = &self.complete else {
            return Ok(());
        };
        let (items, hint): (Option<Table>, Option<mlua::Value>) = complete.call(draft)?;
        let Some(items) = items else {
            return Ok(());
        };
        let mut choices = Vec::new();
        for item in items.sequence_values::<Table>() {
            let item = item?;
            let replacement = item
                .get::<String>("text")?
                .replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), " ");
            choices.push(Completion {
                label: text(&item, "label", &replacement)?,
                detail: text(&item, "detail", "")?,
                text: replacement,
            });
        }
        if choices.is_empty()
            && let Some(hint) = hint
        {
            self.view.completion_hint = super::line(hint)?;
        }
        self.view.completions = choices.into();
        Ok(())
    }

    pub fn layout(&mut self, bounds: Bounds) -> Result<()> {
        let width = bounds.width.saturating_sub(2 * self.view.inset());
        if width == 0 || bounds.height <= self.view.extra_rows() {
            return Err(Error::runtime(
                "Input decoration leaves no room for editing",
            ));
        }
        if let Some(render) = &self.footer {
            let result = render.call::<Table>(width)?;
            let mut actions = Vec::new();
            let mut side = |key: &str| -> Result<Vec<Span>> {
                let Some(value) = result.get::<Option<mlua::Value>>(key)? else {
                    return Ok(Vec::new());
                };
                super::text::span_actions(&value, &mut actions)?;
                super::line(value)
            };
            let (left, right) = (side("left")?, side("right")?);
            self.view.footer = Some(Footer {
                left,
                right,
                clickable: actions.iter().map(Option::is_some).collect(),
            });
            self.actions.footer = actions;
        }
        Ok(())
    }
}
