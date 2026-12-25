//! Styled workspace text. Span actions belong to the last drawn frame.
use super::{Resource, line};
use mlua::{AnyUserData, Function, Lua, Result, Table, Value};
use naive_client::ResourceId;
use naive_ui::{Bounds, Line, StyledText};

pub(super) struct TextSpec {
    content: Value,
}

impl TextSpec {
    pub fn new(content: Value) -> Self {
        Self { content }
    }

    pub fn draw(
        &self,
        lua: &Lua,
        lent: &Table,
        bounds: Bounds,
        title: &mut dyn FnMut(ResourceId) -> Option<String>,
        actions: &mut Vec<Option<Function>>,
    ) -> Result<StyledText> {
        let mut uses_titles = false;
        let rows = match &self.content {
            Value::Function(render) => lua.scope(|scope| {
                let lookup = scope.create_function_mut(|_, handle: AnyUserData| {
                    uses_titles = true;
                    Ok(title(handle.borrow::<Resource>()?.id))
                })?;
                lent.set("title", lookup)?;
                let result = render.call::<Table>((bounds.width, bounds.height));
                lent.set("title", Value::Nil)?;
                result
            })?,
            Value::Table(rows) => rows.clone(),
            _ => unreachable!(),
        };
        let mut text = styled_text(rows, bounds.height, actions)?;
        if uses_titles {
            // Quiet foreground jobs may change titles without producing output.
            text.redraw_after = Some(std::time::Duration::from_secs(1));
        }
        Ok(text)
    }
}

/// Collect one optional click action per span of a line.
pub(super) fn span_actions(row: &Value, actions: &mut Vec<Option<Function>>) -> Result<()> {
    if let Value::Table(parts) = row {
        for span in parts.sequence_values::<Table>() {
            actions.push(span?.get::<Option<Function>>("on_click")?);
        }
    } else {
        actions.push(None);
    }
    Ok(())
}

pub(super) fn styled_text(
    rows: Table,
    height: u16,
    actions: &mut Vec<Option<Function>>,
) -> Result<StyledText> {
    let mut text = StyledText::default();
    for row in rows.sequence_values::<Value>().take(height.into()) {
        let row = row?;
        let pixels = super::list::pixels(&row)?;
        span_actions(&row, actions)?;
        let background = match &row {
            Value::Table(parts) => parts.get("background")?,
            _ => None,
        };
        let spans = line(row)?;
        text.lines.push(Line {
            spans,
            background,
            pixels,
        });
    }
    text.clickable = actions.iter().map(Option::is_some).collect();
    Ok(text)
}
