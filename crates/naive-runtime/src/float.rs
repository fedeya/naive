//! Dialogs and passive floats share a layout. Only dialogs retain input handlers.
use std::collections::HashMap;

use mlua::{Error, Function, IntoLuaMulti, Lua, MultiValue, Result, Table, Value};
use naive_client::{App, Bounds, Float, FloatAction, Mode, parse_keys};
use naive_ui::{FloatNode, FloatView, Node, View, Viewport};

use crate::workspace::{extent, lend, lines, node_extent};

pub(crate) struct FloatSpec {
    /// Identifies the dialog in Lua.
    pub spec: Table,
    render: Function,
    keys: HashMap<(bool, String), Function>,
    change: Option<Function>,
    close: Option<Function>,
    targets: Vec<Target>,
}

#[derive(Default)]
pub(crate) struct Target {
    click: Option<Function>,
    scroll: Option<Function>,
    drag: Option<Function>,
}

fn mode_name(mode: Mode) -> &'static str {
    if mode == Mode::Insert {
        "insert"
    } else {
        "normal"
    }
}

impl FloatSpec {
    pub fn parse(spec: &Table) -> Result<(Self, Float)> {
        let mode = match spec.get::<Option<String>>("mode")?.as_deref() {
            None | Some("insert") => Mode::Insert,
            Some("normal") => Mode::Normal,
            Some(mode) => return Err(Error::runtime(format!("Unknown mode · {mode}"))),
        };
        let mut keys = HashMap::new();
        let mut sequences = Vec::new();
        if let Some(maps) = spec.get::<Option<Table>>("keys")? {
            for (name, mode) in [("n", Mode::Normal), ("i", Mode::Insert)] {
                let Some(map) = maps.get::<Option<Table>>(name)? else {
                    continue;
                };
                for pair in map.pairs::<String, Function>() {
                    let (text, callback) = pair?;
                    let sequence = parse_keys(&text).map_err(Error::runtime)?;
                    keys.insert((mode == Mode::Insert, sequence.concat()), callback);
                    sequences.push((mode, sequence));
                }
            }
        }
        let text = spec.get::<Option<String>>("text")?.unwrap_or_default();
        let multiline = spec.get::<bool>("multiline")?;
        let text = text.replace(|c: char| c.is_control() && !(multiline && c == '\n'), " ");
        let mut float = Float::new(mode, text, sequences);
        float.multiline = multiline;
        Ok((
            Self {
                spec: spec.clone(),
                render: spec.get("render")?,
                keys,
                change: spec.get("on_change")?,
                close: spec.get("on_close")?,
                targets: Vec::new(),
            },
            float,
        ))
    }

    /// The callback for an event and its arguments.
    pub fn handler(
        &self,
        lua: &Lua,
        action: &FloatAction,
        mode: Mode,
    ) -> Result<Option<(Function, MultiValue)>> {
        let (callback, arguments) = match action {
            FloatAction::Close => (self.close.clone(), ().into_lua_multi(lua)?),
            FloatAction::Edit { text, .. } => {
                (self.change.clone(), text.as_str().into_lua_multi(lua)?)
            }
            FloatAction::Key(keys) => {
                let key = (mode == Mode::Insert, keys.clone());
                (self.keys.get(&key).cloned(), ().into_lua_multi(lua)?)
            }
            _ => return pointer_handler(lua, &self.targets, action),
        };
        Ok(callback.map(|callback| (callback, arguments)))
    }

    pub fn compose(
        &mut self,
        lua: &Lua,
        lent: &Table,
        app: &App,
        (width, height): (u16, u16),
        cell: Option<(u16, u16)>,
        elapsed_ms: u64,
    ) -> Result<Option<FloatView>> {
        let Some(float) = app.float() else {
            return Ok(None);
        };
        let ctx = lua.create_table()?;
        ctx.set("width", width)?;
        ctx.set("height", height)?;
        ctx.set("text", float.text.as_str())?;
        ctx.set("mode", mode_name(float.mode))?;
        ctx.set("elapsed_ms", elapsed_ms)?;
        if let Some((width, height)) = cell {
            let size = lua.create_table()?;
            size.set("width", width)?;
            size.set("height", height)?;
            ctx.set("cell", size)?;
        }
        lend(lua, lent, app, || {
            let (spec, delay): (Table, Option<u32>) = self.render.call(ctx)?;
            let mut view = layout(spec, (width, height), cell, false, &mut self.targets)?;
            if let Some(ms) = delay {
                let d = std::time::Duration::from_millis(ms.max(1).into());
                view.redraw_after = Some(view.redraw_after.map_or(d, |old| old.min(d)));
            }
            Ok(Some(view))
        })
    }
}

pub(crate) fn pointer_handler(
    lua: &Lua,
    targets: &[Target],
    action: &FloatAction,
) -> Result<Option<(Function, MultiValue)>> {
    let target = |view: &usize| targets.get(*view);
    let (callback, arguments) = match action {
        FloatAction::Click { view, row } => (
            target(view).and_then(|target| target.click.clone()),
            (*row + 1).into_lua_multi(lua)?,
        ),
        FloatAction::Scroll { view, step, at } => {
            let pointer = lua.create_table()?;
            pointer.set("x", f64::from(at.column) + 0.5)?;
            pointer.set("y", f64::from(at.row) + 0.5)?;
            pointer.set("width", at.width)?;
            pointer.set("height", at.height)?;
            (
                target(view).and_then(|target| target.scroll.clone()),
                (*step, pointer).into_lua_multi(lua)?,
            )
        }
        FloatAction::Drag {
            view,
            columns,
            rows,
        } => (
            target(view).and_then(|target| target.drag.clone()),
            (*columns, *rows).into_lua_multi(lua)?,
        ),
        _ => return Ok(None),
    };
    Ok(callback.map(|callback| (callback, arguments)))
}

pub(crate) type PassiveFloat = (FloatView, Vec<Target>);

pub(crate) fn passive(
    render: Function,
    ctx: &Table,
    width: u16,
    height: u16,
) -> Result<(Option<PassiveFloat>, Option<u32>)> {
    let (spec, delay): (Option<Table>, Option<u32>) = render.call(ctx)?;
    let view = spec
        .map(|spec| {
            let mut targets = Vec::new();
            let view = layout(spec, (width, height), None, true, &mut targets)?;
            Ok::<_, Error>((view, targets))
        })
        .transpose()?;
    let delay = match view.as_ref().and_then(|(v, _)| v.redraw_after) {
        Some(d) => Some(delay.unwrap_or(u32::MAX).min(d.as_millis() as u32)),
        None => delay,
    };
    Ok((view, delay))
}

fn layout(
    spec: Table,
    (width, height): (u16, u16),
    cell: Option<(u16, u16)>,
    passive: bool,
    handlers: &mut Vec<Target>,
) -> Result<FloatView> {
    let mut fields = 0;
    let tree = parse(spec.get("view")?, height, cell, passive, &mut fields, 0)?;
    let size = |key, limit: u16, min: u16| -> Result<u16> {
        Ok(extent(spec.get(key)?)?
            .resolve(limit)
            .clamp(min, limit.max(min)))
    };
    let narrowest = if passive { 1 } else { 3 };
    let shortest = if passive || !framed(&tree) { 1 } else { 3 };
    let columns = size("width", width, narrowest)?;
    let rows = size("height", height, shortest)?;
    let anchor = spec.get::<Option<String>>("anchor")?;
    let (right, bottom) = match anchor.as_deref() {
        None => (None, None),
        Some("top-left") => (Some(false), Some(false)),
        Some("top-right") => (Some(true), Some(false)),
        Some("bottom-left") => (Some(false), Some(true)),
        Some("bottom-right") => (Some(true), Some(true)),
        Some(other) => return Err(Error::runtime(format!("Unknown float anchor: {other}"))),
    };
    let place = |key, room: u16, end| -> Result<u16> {
        let offset = spec.get::<Option<u16>>(key)?;
        Ok(match end {
            Some(true) => room.saturating_sub(offset.unwrap_or_default()),
            Some(false) => offset.unwrap_or_default().min(room),
            None => offset.unwrap_or(room / 2).min(room),
        })
    };
    let bounds = Bounds {
        x: place("x", width.saturating_sub(columns), right)?,
        y: place("y", height.saturating_sub(rows), bottom)?,
        width: columns,
        height: rows,
    };
    if fields > 1 {
        return Err(Error::runtime("A float can only have one text field"));
    }
    if passive && fields != 0 {
        return Err(Error::runtime("Passive floats cannot contain input fields"));
    }
    let mut views = Vec::new();
    handlers.clear();
    let mut failure = None;
    let mut delay = None;
    let mut fill =
        |node: &mut FloatNode, render: &mut Option<Function>, width, height| -> Result<u16> {
            let FloatNode::Text {
                lines: content,
                layout,
                ..
            } = node
            else {
                return Ok(0);
            };
            if let Some(render) = render.take() {
                let (value, ms): (Value, Option<u32>) = render.call((width, height, false))?;
                if let Some(ms) = ms {
                    delay = Some(delay.map_or(ms, |old: u32| old.min(ms)));
                }
                if !value.is_nil() {
                    *content = lines(value, rows.max(1000))?;
                }
            }
            Ok(layout.height(content, width, height))
        };
    let placed = tree
        .layout_measured(columns, rows, |(node, _, render), width, limit| {
            let height = limit?;
            match fill(node, render, width, height) {
                Ok(n) => Some(n),
                Err(err) => {
                    failure = Some(err);
                    None
                }
            }
        })
        .map_err(Error::external)?;
    if let Some(err) = failure {
        return Err(err);
    }
    for ((mut node, target, mut render), mut area) in placed {
        if area.x >= columns || area.y >= rows {
            area = Bounds::default();
        }
        area.width = area.width.min(columns - area.x);
        area.height = area.height.min(rows - area.y);
        area.x += bounds.x;
        area.y += bounds.y;
        if render.is_some() {
            fill(&mut node, &mut render, area.width, area.height)?;
        }
        handlers.push(target);
        views.push((area, node));
    }
    let dim = match spec.get("dim")? {
        Value::Nil => true,
        Value::Boolean(dim) => dim,
        other => return Err(expected("Float dim", "a boolean", &other)),
    };
    let background = match spec.get("background")? {
        Value::Nil => "float".into(),
        Value::String(name) => name.to_str()?.to_owned(),
        other => return Err(expected("Float background", "a highlight group", &other)),
    };
    Ok(FloatView {
        bounds,
        dim: dim && !passive,
        background,
        views,
        redraw_after: delay.map(|ms| std::time::Duration::from_millis(ms.max(1).into())),
    })
}

type Leaf = (FloatNode, Target, Option<Function>);

/// A frame needs a row for each end and one for its contents.
fn framed(node: &Node<Leaf>) -> bool {
    match &node.view {
        View::Frame(..) => true,
        View::Row(children) | View::Column(children) => children.iter().any(framed),
        _ => false,
    }
}

use crate::workspace::lines::expected;

fn parse(
    node: Table,
    rows: u16,
    cell: Option<(u16, u16)>,
    passive: bool,
    fields: &mut usize,
    depth: u8,
) -> Result<Node<Leaf>> {
    if depth > 32 {
        return Err(Error::runtime("Float layout exceeds 32 levels"));
    }
    let kind = node.get::<String>("kind")?;
    let handler = |key| {
        if passive && key == "on_drag" {
            Ok(None)
        } else {
            node.get::<Option<Function>>(key)
        }
    };
    let view = match kind.as_str() {
        "row" | "column" => {
            let children = node
                .clone()
                .sequence_values::<Table>()
                .map(|child| parse(child?, rows, cell, passive, fields, depth + 1))
                .collect::<Result<_>>()?;
            if kind == "row" {
                View::Row(children)
            } else {
                View::Column(children)
            }
        }
        "frame" => {
            let child = parse(node.get(1)?, rows, cell, passive, fields, depth + 1)?;
            let frame = crate::workspace::lines::frame(&node)?;
            let inset = frame.insets();
            View::Frame(
                (FloatNode::Frame(frame), Target::default(), None),
                inset,
                Box::new(child),
            )
        }
        "image" => {
            let target = Target {
                click: handler("on_click")?,
                scroll: handler("on_scroll")?,
                drag: handler("on_drag")?,
            };
            let source = node.get("thumbnail")?;
            let mut thumbnail = crate::workspace::parse_thumbnail(&source)?;
            if let Some(cell) = cell {
                thumbnail.cell = cell;
            }
            let image = FloatNode::Image {
                thumbnail: thumbnail.into(),
                viewport: viewport(&node, &source, cell)?,
                clickable: target.click.is_some(),
                scrollable: target.scroll.is_some(),
                draggable: target.drag.is_some(),
            };
            View::Leaf((image, target, None))
        }
        "rule" => View::Leaf((FloatNode::Rule, Target::default(), None)),
        "field" => {
            *fields += 1;
            let placeholder = node
                .get::<Option<String>>("placeholder")?
                .unwrap_or_default()
                .replace(char::is_control, " ");
            View::Leaf((FloatNode::Field { placeholder }, Target::default(), None))
        }
        "text" => {
            let target = Target {
                click: handler("on_click")?,
                scroll: handler("on_scroll")?,
                drag: None,
            };
            let (content, render) = match node.get::<Value>("text")? {
                Value::Function(f) => (Vec::new(), Some(f)),
                value => (lines(value, rows.max(1000))?, None),
            };
            let text = FloatNode::Text {
                lines: content,
                layout: crate::workspace::lines::text_layout(&node)?,
                clickable: target.click.is_some(),
                scrollable: target.scroll.is_some(),
            };
            View::Leaf((text, target, render))
        }
        _ => return Err(Error::runtime(format!("Unknown float view: {kind}"))),
    };
    Ok(Node {
        width: node_extent(&node, "width")?,
        height: node_extent(&node, "height")?,
        view,
    })
}

/// Without a cell size there is no scale to respect, so the image fits.
fn viewport(node: &Table, source: &Table, cell: Option<(u16, u16)>) -> Result<Option<Viewport>> {
    let (Some(cell), Some(zoom)) = (cell, node.get::<Option<f64>>("zoom")?) else {
        return Ok(None);
    };
    if !(zoom.is_finite() && zoom > 0.0) {
        return Err(Error::runtime("Expected a positive image zoom"));
    }
    let center = |key| -> Result<f64> {
        let at = node.get::<Option<f64>>(key)?.unwrap_or(0.5);
        Ok(if at.is_finite() {
            at.clamp(0.0, 1.0)
        } else {
            0.5
        })
    };
    let size = (source.get::<u32>("width")?, source.get::<u32>("height")?);
    Ok(Some(Viewport {
        size: (size.0.max(1), size.1.max(1)),
        zoom: zoom.clamp(0.001, 1000.0),
        center: (center("x")?, center("y")?),
        cell,
    }))
}
