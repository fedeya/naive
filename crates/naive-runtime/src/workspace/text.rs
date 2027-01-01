//! Styled workspace text. Span actions belong to the last drawn frame.
use std::cell::RefCell;

use super::Resource;
use mlua::{AnyUserData, Function, Lua, Result, Table, Value};
use naive_client::ResourceId;
use naive_ui::{Bounds, StyledText};

pub(super) struct Draw<'a> {
    pub lua: &'a Lua,
    pub lent: &'a Table,
    pub cursor: naive_ui::DraftCursor,
    pub vim: bool,
    pub title: RefCell<&'a mut dyn FnMut(ResourceId) -> Option<String>>,
}

pub(super) struct Rendered {
    pub text: StyledText,
    pub actions: Vec<Option<Function>>,
    pub published: Option<Table>,
}

pub(super) struct TextSpec {
    content: Value,
    layout: naive_ui::TextLayout,
    limit: Option<u16>,
    scroll: usize,
    pub prepared: Option<Rendered>,
    cached: Option<CachedStatic>,
}

type CachedStatic = (u16, StyledText, Vec<Option<Function>>);

impl TextSpec {
    pub fn line_count(&self) -> Option<usize> {
        match &self.content {
            Value::String(s) => Some(s.to_string_lossy().lines().count()),
            _ => None,
        }
    }

    pub fn parse(node: &Table) -> Result<Self> {
        let content = node.get("text")?;
        if !matches!(
            content,
            Value::Function(_) | Value::Table(_) | Value::String(_)
        ) || node.contains_key("context")?
        {
            return Err(mlua::Error::runtime(
                "Expected text, lines or a renderer without context",
            ));
        }
        let mut spec = Self::new(content);
        spec.layout = super::lines::text_layout(node)?;
        Ok(spec)
    }

    pub fn new(content: Value) -> Self {
        Self {
            content,
            layout: Default::default(),
            limit: None,
            scroll: 0,
            prepared: None,
            cached: None,
        }
    }

    pub fn scroll_to(&mut self, offset: usize) {
        if self.scroll != offset {
            self.scroll = offset;
            self.cached = None;
            self.prepared = None;
        }
    }

    pub fn measure(
        &mut self,
        draw: &Draw,
        app: &naive_client::App,
        width: u16,
        height: u16,
    ) -> u16 {
        self.limit = Some(height);
        let rendered = self.render(
            draw,
            app,
            Bounds {
                width,
                height,
                ..Default::default()
            },
        );
        let rows = rendered
            .text
            .layout
            .height(&rendered.text.lines, width, height);
        self.prepared = Some(rendered);
        rows
    }

    pub fn remeasure(&mut self, draw: &Draw, app: &naive_client::App, bounds: Bounds) -> bool {
        self.limit
            .map(|h| self.measure(draw, app, bounds.width, h))
            .is_some_and(|h| h != bounds.height)
    }

    pub fn render(&mut self, draw: &Draw, app: &naive_client::App, bounds: Bounds) -> Rendered {
        crate::runtime::rendering(draw.lua, || self.try_render(draw, app, bounds)).unwrap_or_else(
            |error| Rendered {
                text: super::scene::error_text(&format!("Lua · {error}")),
                actions: vec![],
                published: None,
            },
        )
    }

    fn try_render(
        &mut self,
        draw: &Draw,
        app: &naive_client::App,
        bounds: Bounds,
    ) -> Result<Rendered> {
        let mut actions = vec![];
        let height = if self.layout.offset > 0 || self.layout.from_end {
            u16::MAX
        } else {
            bounds.height
        };
        let mut published = None;
        let mut text = if let Value::Function(render) = &self.content {
            let (lua, lent) = (draw.lua, draw.lent);
            let token = lua.create_table()?;
            let (rows, delay): (Option<Table>, Option<u32>) = lua.scope(|scope| {
                let lookup = scope.create_function_mut(|_, handle: AnyUserData| {
                    Ok(draw.title.borrow_mut()(handle.borrow::<Resource>()?.id))
                })?;
                lent.set("title", lookup)?;
                let result = super::transcript::with_latest(lua, lent, app, &token, || {
                    render.call((bounds.width, bounds.height, draw.vim))
                });
                lent.set("title", Value::Nil)?;
                result
            })?;
            let mut text = match rows {
                Some(rows) => styled_text(rows, height, &mut actions)?,
                None => StyledText::default(),
            };
            if !text.lines.is_empty() {
                published = Some(token);
                text.redraw_after =
                    delay.map(|ms| std::time::Duration::from_millis(ms.max(1).into()));
            }
            text
        } else if let Some((_, text, saved)) = self.cached.as_ref().filter(|(h, ..)| *h == height) {
            actions.clone_from(saved);
            text.clone()
        } else {
            let text = match &self.content {
                Value::Table(rows) => styled_text(rows.clone(), height, &mut actions)?,
                Value::String(s) => StyledText {
                    lines: super::lines::plain_lines(&s.to_string_lossy(), self.scroll, height),
                    ..Default::default()
                },
                _ => return Err(mlua::Error::runtime("Expected text or an array of lines")),
            };
            self.cached = Some((height, text.clone(), actions.clone()));
            text
        };
        text.layout = self.layout;
        Ok(Rendered {
            text,
            actions,
            published,
        })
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
        text.lines.push(super::lines::styled(row)?);
    }
    text.clickable = actions.iter().map(Option::is_some).collect();
    Ok(text)
}
