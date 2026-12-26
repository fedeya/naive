//! Styled workspace text. Span actions belong to the last drawn frame.
use std::cell::RefCell;

use super::Resource;
use mlua::{AnyUserData, Function, Lua, Result, Table, Value};
use naive_client::ResourceId;
use naive_ui::{Bounds, StyledText};

type CachedStatic = (u16, StyledText, Vec<Option<Function>>);

pub(super) struct TextSpec {
    content: Value,
    cached: RefCell<Option<CachedStatic>>,
}

impl TextSpec {
    pub fn new(content: Value) -> Self {
        Self {
            content,
            cached: RefCell::new(None),
        }
    }

    pub fn draw(
        &self,
        lua: &Lua,
        lent: &Table,
        bounds: Bounds,
        title: &mut dyn FnMut(ResourceId) -> Option<String>,
        actions: &mut Vec<Option<Function>>,
    ) -> Result<StyledText> {
        if let Value::Table(rows) = &self.content {
            if let Some((height, text, saved)) = &*self.cached.borrow()
                && *height == bounds.height
            {
                actions.extend(saved.iter().cloned());
                return Ok(text.clone());
            }
            let start = actions.len();
            let text = styled_text(rows.clone(), bounds.height, actions)?;
            *self.cached.borrow_mut() =
                Some((bounds.height, text.clone(), actions[start..].to_vec()));
            return Ok(text);
        }
        let mut uses_titles = false;
        let Value::Function(render) = &self.content else {
            unreachable!()
        };
        let rows = lua.scope(|scope| {
            let lookup = scope.create_function_mut(|_, handle: AnyUserData| {
                uses_titles = true;
                Ok(title(handle.borrow::<Resource>()?.id))
            })?;
            lent.set("title", lookup)?;
            let result = render.call::<Table>((bounds.width, bounds.height));
            lent.set("title", Value::Nil)?;
            result
        })?;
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
        span_actions(&row, actions)?;
        text.lines.push(super::list::styled(row)?);
    }
    text.clickable = actions.iter().map(Option::is_some).collect();
    Ok(text)
}
