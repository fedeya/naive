use std::{collections::HashMap, rc::Rc};

use mlua::{Error, Function, Lua, Result, Table, Value};
use naive_client::{App, ItemId, PanelId};
use naive_ui::{Bounds, Line, List, Navigation, Row, Span};

struct Rows {
    source: Table,
    keys: Vec<ItemId>,
    items: HashMap<ItemId, (usize, Table)>,
}

pub(super) struct ListSpec {
    pub(super) key: String,
    pub(super) title: String,
    pub(super) shortcuts: HashMap<String, Function>,
    heading: Option<String>,
    button: Option<String>,
    pub(super) on_button: Option<Function>,
    render: Function,
    pub(super) activate: Function,
    row_height: u16,
    pub(super) top: Option<usize>,
    pub(super) document: Option<Table>,
    pub(super) active: Option<ItemId>,
    pub(super) follow_active: bool,
    rows: Rc<Rows>,
    /// What the plugin passed, for actions on the rows it mounted.
    pub(super) spec: Table,
}

fn clean(text: String) -> String {
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) || !text.chars().any(char::is_control) {
        text
    } else {
        text.replace(char::is_control, " ")
    }
}

pub(crate) fn item_key(value: Value) -> Result<ItemId> {
    match value {
        Value::String(s) if !s.as_bytes().is_empty() => Ok(ItemId::Text(s.to_str()?.to_string())),
        Value::Integer(i) => Ok(ItemId::Integer(i)),
        _ => Err(Error::runtime("List items need a string or integer id")),
    }
}

impl ListSpec {
    pub(super) fn item(&self, key: &ItemId) -> Option<&Table> {
        self.rows.items.get(key).map(|(_, row)| row)
    }

    pub(super) fn parse(
        spec: &Table,
        key: String,
        title: String,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let row_height = spec.get::<Option<u16>>("row_height")?.unwrap_or(1);
        if row_height == 0 {
            return Err(Error::runtime("Lists need a positive row height"));
        }
        // Only document layouts provide immutable rows. Re-parse handlers
        // every scene, but reuse the index while that layout is current.
        let source = spec.get::<Table>("items")?;
        let rows = if let Some(old) =
            previous.filter(|old| old.document.is_some() && old.rows.source == source)
        {
            Rc::clone(&old.rows)
        } else {
            let mut items = HashMap::new();
            let mut keys = Vec::new();
            for item in source.sequence_values::<Table>() {
                let item = item?;
                let id = item_key(item.get("id")?)?;
                if items.insert(id.clone(), (keys.len(), item)).is_some() {
                    return Err(Error::runtime("Duplicate list item id"));
                }
                keys.push(id);
            }
            Rc::new(Rows {
                source,
                items,
                keys,
            })
        };
        let mut shortcuts = HashMap::new();
        if let Some(bindings) = spec.get::<Option<Table>>("keys")? {
            for pair in bindings.pairs::<String, Function>() {
                let (mut key, handler) = pair?;
                if key == "<Tab>" {
                    key = "\t".into();
                } else if key.is_empty() || key.chars().any(char::is_control) {
                    return Err(Error::runtime("Expected printable list keys or <Tab>"));
                }
                shortcuts.insert(key, handler);
            }
        }
        let button = spec.get::<Option<String>>("button")?.map(clean);
        let on_button = spec.get::<Option<Function>>("on_button")?;
        if button.is_some() != on_button.is_some() {
            return Err(Error::runtime(
                "List buttons need both button and on_button",
            ));
        }
        Ok(Self {
            spec: spec.clone(),
            title,
            shortcuts,
            heading: spec.get::<Option<String>>("heading")?.map(clean),
            key,
            button,
            on_button,
            rows,
            row_height,
            top: None,
            document: None,
            render: spec.get("render")?,
            activate: spec.get("on_activate")?,
            active: spec
                .get::<Option<Value>>("active")?
                .map(item_key)
                .transpose()?,
            follow_active: spec.get("follow_active")?,
        })
    }

    pub(super) fn visible(
        &self,
        lua: &Lua,
        app: &mut App,
        panel: PanelId,
        bounds: Bounds,
    ) -> Result<List> {
        let focused = app.panel() == panel;
        let state = app.panels.get(panel).and_then(|p| p.list.as_ref());
        let selected = state
            .and_then(|state| {
                let key = state.cursor.as_ref()?;
                // Acting on an item can remove it. Stay where it was.
                let next = || self.rows.keys.get(state.position).or(self.rows.keys.last());
                let gone = !self.rows.items.contains_key(key);
                if gone { next() } else { Some(key) }
            })
            .or(self.active.as_ref());
        let anchor = state.and_then(|state| state.anchor.as_ref());
        let index = |key: &ItemId| self.rows.items.get(key).map(|(i, _)| *i);
        let header = u16::from(self.heading.is_some() || self.button.is_some());
        let capacity = usize::from(bounds.height.saturating_sub(header) / self.row_height);
        let current = selected.and_then(index).unwrap_or(0);
        let step = state.and_then(|list| list.wheel).unwrap_or_default();
        let position = current
            .saturating_add_signed(step)
            .min(self.rows.keys.len().saturating_sub(1));
        let row = state.and_then(|list| {
            list.wheel?;
            // Wheel movement keeps the cursor on its screen row. When switching
            // back to keys, approach the center without scrolling backwards.
            let center = capacity / 2;
            let moved = current.saturating_sub(list.position.saturating_sub(list.row));
            Some(moved.clamp(list.row.min(center), list.row.max(center)))
        });
        let marked = anchor.and_then(index).map(|a| (a, position));
        let marked = marked.map(|(a, b)| a.min(b)..=a.max(b));
        let gone = anchor.is_some() && marked.is_none();
        let mut list = List {
            heading: self.heading.clone(),
            button: self.button.clone(),
            row_height: self.row_height,
            rows: vec![],
            navigation: None,
            document: state.and_then(|list| list.document),
        };
        if let Some((nav, range)) = Navigation::window(&self.rows.keys, position, capacity, row) {
            let range = self.top.map_or(range, |start| {
                start..(start + capacity).min(self.rows.keys.len())
            });
            let cursor_row = position.saturating_sub(range.start);
            for i in range {
                let key = &self.rows.keys[i];
                let active = self.active.as_ref() == Some(key);
                let state = lua.create_table_with_capacity(0, 5)?;
                state.raw_set("focused", focused)?;
                state.raw_set("selected", focused && key == &nav.selected)?;
                state.raw_set("active", active)?;
                let marked = marked.as_ref().is_some_and(|range| range.contains(&i));
                state.raw_set("marked", marked)?;
                state.raw_set("width", bounds.width)?;
                let value: Value = self.render.call((self.rows.items[key].1.clone(), state))?;
                let cells = match &value {
                    Value::Table(rows) if self.document.is_some() => {
                        rows.get::<Option<Table>>("cells")?
                    }
                    _ => None,
                };
                let range = |start: &str, end: &str| -> Result<Option<std::ops::Range<u16>>> {
                    if let Some(t) = &cells
                        && let Some(a) = t.get::<Option<u16>>(start)?
                    {
                        return Ok(Some(a..t.get(end)?));
                    }
                    Ok(None)
                };
                list.rows.push(Row {
                    key: key.clone(),
                    active,
                    marked: marked && self.document.is_none(),
                    selection: range("start", "end")?,
                    cursor: range("cursor", "cursor_end")?,
                    background: match &value {
                        Value::Table(rows) => rows.get("background")?,
                        _ => None,
                    },
                    lines: lines(value, self.row_height)?,
                });
            }
            app.panels
                .place_cursor(panel, nav.selected.clone(), position, cursor_row);
            list.navigation = Some(nav);
        }
        if gone {
            app.panels.set_anchor(panel, None);
        }
        Ok(list)
    }
}

/// Plain text or an array of spans.
pub(crate) fn line(value: Value) -> Result<Vec<Span>> {
    match value {
        Value::String(text) => Ok(vec![Span {
            text: clean(text.to_string_lossy()),
            ..Default::default()
        }]),
        Value::Table(spans) => {
            let count = spans.raw_len();
            let mut out = Vec::with_capacity(count);
            for i in 1..=count {
                let span: Table = spans.raw_get(i)?;
                out.push(Span {
                    text: clean(span.raw_get("text")?),
                    style: span.raw_get::<Option<String>>("style")?.unwrap_or_default(),
                    bold: span.raw_get::<Option<bool>>("bold")?.unwrap_or(false),
                    italic: span.raw_get::<Option<bool>>("italic")?.unwrap_or(false),
                });
            }
            Ok(out)
        }
        _ => Err(Error::runtime("Expected text or a line of spans")),
    }
}

/// Parse image placements once for both list items and workspace text.
pub(super) fn styled(row: Value) -> Result<Line> {
    use std::sync::Arc;
    use unicode_width::UnicodeWidthStr;
    let spans = line(row.clone())?;
    let mut graphics = Vec::new();
    let mut background = None;
    if let Value::Table(parts) = row {
        background = parts.raw_get("background")?;
        let mut place = |column, data: mlua::AnyUserData| -> Result<()> {
            let pixels = data.borrow::<Arc<naive_ui::PixelRow>>()?;
            graphics.push((column, Arc::clone(&pixels)));
            Ok(())
        };
        if let Some(data) = parts.raw_get::<Option<mlua::AnyUserData>>("pixels")? {
            let prefix: usize = spans.iter().map(|s| s.text.width()).sum();
            place(prefix.min(u16::MAX as usize) as u16, data)?;
        }
        if let Some(images) = parts.raw_get::<Option<Table>>("graphics")? {
            for image in images.sequence_values::<Table>() {
                let image = image?;
                place(image.raw_get("column")?, image.raw_get("pixels")?)?;
            }
        }
    }
    Ok(Line {
        spans,
        background,
        graphics,
    })
}

pub(crate) fn lines(value: Value, height: u16) -> Result<Vec<Line>> {
    match value {
        Value::String(_) => Ok(vec![styled(value)?]),
        Value::Table(rows) => rows
            .sequence_values::<Value>()
            .take(height.into())
            .map(|row| styled(row?))
            .collect(),
        _ => Err(Error::runtime("Expected text or an array of lines")),
    }
}
