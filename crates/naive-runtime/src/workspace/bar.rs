//! A single row of styled spans with actions bound to the last drawn frame.
use super::{Resource, line};
use mlua::{AnyUserData, Function, Lua, Result, Table, Value};
use naive_client::ResourceId;
use naive_ui::Bar;

pub(super) struct BarSpec {
    render: Function,
    background: Option<String>,
    pub actions: Vec<Option<Function>>,
}

impl BarSpec {
    pub fn parse(node: &Table) -> Result<Self> {
        Ok(Self {
            render: node.get("render")?,
            background: node.get("background")?,
            actions: vec![],
        })
    }

    pub fn draw(
        &mut self,
        lua: &Lua,
        width: u16,
        title: &mut dyn FnMut(ResourceId) -> Option<String>,
    ) -> Result<Bar> {
        self.actions.clear();
        let mut uses_titles = false;
        let row: Table = lua.scope(|scope| {
            let lookup = scope.create_function_mut(|_, handle: AnyUserData| {
                uses_titles = true;
                Ok(title(handle.borrow::<Resource>()?.0))
            })?;
            self.render.call((width, lookup))
        })?;
        let spans = line(Value::Table(row.clone()))?;
        let actions = row
            .sequence_values::<Table>()
            .map(|span| span?.get("on_click"))
            .collect::<Result<Vec<Option<Function>>>>()?;
        let spans = spans
            .into_iter()
            .zip(&actions)
            .map(|(span, action)| (span, action.is_some()))
            .collect();
        self.actions = actions;
        Ok(Bar {
            background: self.background.clone(),
            spans,
            uses_titles,
        })
    }
}
