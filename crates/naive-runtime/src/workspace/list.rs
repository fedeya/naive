use std::collections::HashMap;

use mlua::{Error, Function, Lua, Result, Table, Value};
use naive_client::{App, ItemId, PanelId};
use naive_ui::{Bounds, List, Navigation, Row, Span};

pub(super) struct ListSpec {
    pub(super) key: String,
    pub(super) title: String,
    heading: Option<String>,
    button: Option<String>,
    pub(super) on_button: Option<Function>,
    render: Function,
    pub(super) activate: Function,
    row_height: u16,
    pub(super) active: Option<ItemId>,
    pub(super) follow_active: bool,
    keys: Vec<ItemId>,
    pub(super) items: HashMap<ItemId, Table>,
}

fn clean(text: String) -> String {
    text.replace(char::is_control, " ")
}

fn item_key(value: Value) -> Result<ItemId> {
    match value {
        Value::String(s) if !s.as_bytes().is_empty() => Ok(ItemId::Text(s.to_str()?.to_string())),
        Value::Integer(i) => Ok(ItemId::Integer(i)),
        _ => Err(Error::runtime("List items need a string or integer id")),
    }
}

impl ListSpec {
    pub(super) fn parse(spec: &Table) -> Result<Self> {
        let key = spec.get::<String>("key")?;
        let row_height = spec.get::<Option<u16>>("row_height")?.unwrap_or(1);
        if key.is_empty() || row_height == 0 {
            return Err(Error::runtime("Lists need a key and a positive row height"));
        }
        let mut items = HashMap::new();
        let mut keys = Vec::new();
        for item in spec.get::<Table>("items")?.sequence_values::<Table>() {
            let item = item?;
            let id = item_key(item.get("id")?)?;
            if items.insert(id.clone(), item).is_some() {
                return Err(Error::runtime("Duplicate list item id"));
            }
            keys.push(id);
        }
        let button = spec.get::<Option<String>>("button")?.map(clean);
        let on_button = spec.get::<Option<Function>>("on_button")?;
        if button.is_some() != on_button.is_some() {
            return Err(Error::runtime(
                "List buttons need both button and on_button",
            ));
        }
        Ok(Self {
            title: clean(
                spec.get::<Option<String>>("title")?
                    .unwrap_or_else(|| key.clone()),
            ),
            heading: spec.get::<Option<String>>("heading")?.map(clean),
            key,
            button,
            on_button,
            items,
            keys,
            row_height,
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
        let cursor = app
            .panels
            .get(panel)
            .and_then(|p| p.list.as_ref()?.cursor.as_ref());
        let selected = cursor
            .filter(|key| self.items.contains_key(*key))
            .or(self.active.as_ref());
        let header = u16::from(self.heading.is_some()) + u16::from(self.button.is_some());
        let capacity = bounds.height.saturating_sub(header) / self.row_height;
        let mut list = List {
            heading: self.heading.clone(),
            button: self.button.clone(),
            row_height: self.row_height,
            rows: vec![],
            navigation: None,
        };
        if let Some((nav, range)) = Navigation::window(&self.keys, selected, capacity.into()) {
            for i in range {
                let key = &self.keys[i];
                let active = self.active.as_ref() == Some(key);
                let state = lua.create_table()?;
                state.set("focused", focused)?;
                state.set("selected", focused && key == &nav.selected)?;
                state.set("active", active)?;
                state.set("width", bounds.width)?;
                let value = self.render.call((self.items[key].clone(), state))?;
                list.rows.push(Row {
                    key: key.clone(),
                    active,
                    lines: lines(value, self.row_height)?,
                });
            }
            app.panels.select(panel, Some(nav.selected.clone()));
            list.navigation = Some(nav);
        }
        Ok(list)
    }
}

fn lines(value: Value, height: u16) -> Result<Vec<Vec<Span>>> {
    let plain = |text: mlua::LuaString| {
        vec![Span {
            text: clean(text.to_string_lossy()),
            style: "text".into(),
        }]
    };
    match value {
        Value::String(s) => Ok(vec![plain(s)]),
        Value::Table(rows) => rows
            .sequence_values::<Value>()
            .take(height.into())
            .map(|row| match row? {
                Value::String(s) => Ok(plain(s)),
                Value::Table(spans) => spans
                    .sequence_values::<Table>()
                    .map(|span| {
                        let span = span?;
                        Ok(Span {
                            text: clean(span.get("text")?),
                            style: span.get::<Option<String>>("style")?.unwrap_or_default(),
                        })
                    })
                    .collect(),
                _ => Err(Error::runtime("Expected text or a line of spans")),
            })
            .collect(),
        _ => Err(Error::runtime(
            "List render must return text or an array of lines",
        )),
    }
}
