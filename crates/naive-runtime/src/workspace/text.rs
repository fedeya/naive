//! Styled workspace text. Span actions belong to the last drawn frame.
use super::{Resource, line};
use mlua::{AnyUserData, Function, Lua, Result, Table, Value};
use naive_client::ResourceId;
use naive_ui::{Bounds, Line, StyledText};

pub(super) struct TextSpec {
    content: Value,
    pub actions: Vec<Option<Function>>,
}

impl TextSpec {
    pub fn new(content: Value) -> Self {
        Self {
            content,
            actions: vec![],
        }
    }

    pub fn draw(
        &mut self,
        lua: &Lua,
        lent: &Table,
        bounds: Bounds,
        title: &mut dyn FnMut(ResourceId) -> Option<String>,
    ) -> Result<StyledText> {
        self.actions.clear();
        let mut text = StyledText::default();
        let rows = match &self.content {
            Value::Function(render) => lua.scope(|scope| {
                let lookup = scope.create_function_mut(|_, handle: AnyUserData| {
                    text.uses_titles = true;
                    Ok(title(handle.borrow::<Resource>()?.0))
                })?;
                lent.set("title", lookup)?;
                let result = render.call::<Table>((bounds.width, bounds.height));
                lent.set("title", Value::Nil)?;
                result
            })?,
            Value::Table(rows) => rows.clone(),
            _ => unreachable!(),
        };
        let mut actions = Vec::new();
        for row in rows.sequence_values::<Value>().take(bounds.height.into()) {
            let row = row?;
            let spans = line(row.clone())?;
            let mut background = None;
            if let Value::Table(parts) = row {
                background = parts.get("background")?;
                for span in parts.sequence_values::<Table>() {
                    actions.push(span?.get::<Option<Function>>("on_click")?);
                }
            } else {
                actions.push(None);
            }
            text.lines.push(Line { spans, background });
        }
        text.clickable = actions.iter().map(Option::is_some).collect();
        self.actions = actions;
        Ok(text)
    }
}
