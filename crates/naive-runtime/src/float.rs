//! Lua draws a dialog and handles its keys. The host keeps the callbacks here
//! and forwards events by position, so a click reaches the view on screen.
use std::collections::HashMap;

use mlua::{Error, Function, Lua, Result, Table, Value};
use naive_client::{App, Bounds, Float, FloatAction, Mode, parse_keys};
use naive_ui::{FloatNode, FloatView, Line, Node, Span, View};

use crate::workspace::{extent, lend, line, lines, node_extent};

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
struct Target {
    click: Option<Function>,
    scroll: Option<Function>,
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
        Ok((
            Self {
                spec: spec.clone(),
                render: spec.get("render")?,
                keys,
                change: spec.get("on_change")?,
                close: spec.get("on_close")?,
                targets: Vec::new(),
            },
            Float::new(mode, text.replace(char::is_control, " "), sequences),
        ))
    }

    /// The callback for an event and its argument.
    pub fn handler(&self, action: &FloatAction, mode: Mode) -> Option<(Function, Value)> {
        let target = |view: &usize| self.targets.get(*view);
        let (callback, argument) = match action {
            FloatAction::Close => (self.close.clone(), Value::Nil),
            FloatAction::Edit { .. } => (self.change.clone(), Value::Nil),
            FloatAction::Key(keys) => {
                let key = (mode == Mode::Insert, keys.clone());
                (self.keys.get(&key).cloned(), Value::Nil)
            }
            FloatAction::Click { view, row } => {
                (target(view)?.click.clone(), Value::Integer(*row as i64 + 1))
            }
            FloatAction::Scroll { view, step } => {
                (target(view)?.scroll.clone(), Value::Integer(*step as i64))
            }
        };
        Some((callback?, argument))
    }

    pub fn compose(
        &mut self,
        lua: &Lua,
        lent: &Table,
        app: &App,
        width: u16,
        height: u16,
    ) -> Result<Option<FloatView>> {
        let Some(float) = app.float() else {
            return Ok(None);
        };
        let ctx = lua.create_table()?;
        ctx.set("width", width)?;
        ctx.set("height", height)?;
        ctx.set("text", float.text.as_str())?;
        ctx.set("mode", mode_name(float.mode))?;
        let spec: Table = lend(lua, lent, app, || self.render.call(ctx))?;
        layout(spec, width, height, Some(&mut self.targets)).map(Some)
    }
}

pub(crate) fn passive(
    render: Function,
    ctx: &Table,
    width: u16,
    height: u16,
) -> Result<(Option<FloatView>, Option<u32>)> {
    let (spec, delay): (Option<Table>, Option<u32>) = render.call(ctx)?;
    let view = spec
        .map(|spec| layout(spec, width, height, None))
        .transpose()?;
    Ok((view, delay))
}

fn layout(
    spec: Table,
    width: u16,
    height: u16,
    mut handlers: Option<&mut Vec<Target>>,
) -> Result<FloatView> {
    let passive = handlers.is_none();
    let min = if passive { 1 } else { 3 };
    let size = |key, limit: u16| -> Result<u16> {
        Ok(extent(spec.get(key)?)?
            .resolve(limit)
            .clamp(min, limit.max(min)))
    };
    let (columns, rows) = (size("width", width)?, size("height", height)?);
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
    let mut targets = Vec::new();
    let mut fields = 0;
    let tree = parse(spec.get("view")?, rows, &mut targets, &mut fields, 0)?;
    if fields > 1 {
        return Err(Error::runtime("A float can only have one text field"));
    }
    if passive && fields != 0 {
        return Err(Error::runtime("Passive floats cannot contain input fields"));
    }
    let mut views = Vec::new();
    if let Some(list) = &mut handlers {
        list.clear();
    }
    for ((node, target), mut area) in tree.layout(columns, rows).map_err(Error::external)? {
        // A view that does not fit is hidden instead of spilling out.
        if area.x >= columns || area.y >= rows {
            area = Bounds::default();
        }
        area.width = area.width.min(columns - area.x);
        area.height = area.height.min(rows - area.y);
        area.x += bounds.x;
        area.y += bounds.y;
        if let Some(list) = &mut handlers {
            list.push(target.map_or_else(Target::default, |i| std::mem::take(&mut targets[i])));
        }
        views.push((area, node));
    }
    Ok(FloatView { bounds, views })
}

type Leaf = (FloatNode, Option<usize>);

fn label(node: &Table, key: &str) -> Result<Vec<Span>> {
    match node.get::<Value>(key)? {
        Value::Nil => Ok(Vec::new()),
        value => line(value),
    }
}

fn parse(
    node: Table,
    rows: u16,
    targets: &mut Vec<Target>,
    fields: &mut usize,
    depth: u8,
) -> Result<Node<Leaf>> {
    if depth > 32 {
        return Err(Error::runtime("Float layout exceeds 32 levels"));
    }
    let kind = node.get::<String>("kind")?;
    let view = match kind.as_str() {
        "row" | "column" => {
            let children = node
                .clone()
                .sequence_values::<Table>()
                .map(|child| parse(child?, rows, targets, fields, depth + 1))
                .collect::<Result<_>>()?;
            if kind == "row" {
                View::Row(children)
            } else {
                View::Column(children)
            }
        }
        "frame" => {
            let child = parse(node.get(1)?, rows, targets, fields, depth + 1)?;
            let frame = FloatNode::Frame {
                title: label(&node, "title")?,
                status: label(&node, "status")?,
                footer: label(&node, "footer")?,
                style: node.get::<Option<String>>("style")?.unwrap_or_default(),
            };
            View::Frame((frame, None), Box::new(child))
        }
        "image" => {
            let target = Target {
                click: node.get("on_click")?,
                scroll: None,
            };
            let image = FloatNode::Image {
                thumbnail: crate::workspace::parse_thumbnail(&node, 128, 40)?,
                clickable: target.click.is_some(),
            };
            targets.push(target);
            View::Leaf((image, Some(targets.len() - 1)))
        }
        "rule" => View::Leaf((FloatNode::Rule, None)),
        "field" => {
            *fields += 1;
            let placeholder = node
                .get::<Option<String>>("placeholder")?
                .unwrap_or_default()
                .replace(char::is_control, " ");
            View::Leaf((FloatNode::Field { placeholder }, None))
        }
        "text" => {
            let target = Target {
                click: node.get("on_click")?,
                scroll: node.get("on_scroll")?,
            };
            let text = FloatNode::Text {
                lines: text_lines(node.get("text")?, rows)?,
                wrap: node.get("wrap")?,
                offset: node.get::<Option<u16>>("offset")?.unwrap_or(0),
                from_end: node.get("from_end")?,
                clickable: target.click.is_some(),
                scrollable: target.scroll.is_some(),
            };
            targets.push(target);
            View::Leaf((text, Some(targets.len() - 1)))
        }
        _ => return Err(Error::runtime(format!("Unknown float view: {kind}"))),
    };
    Ok(Node {
        width: node_extent(&node, "width")?,
        height: node_extent(&node, "height")?,
        view,
    })
}

fn text_lines(value: Value, rows: u16) -> Result<Vec<Line>> {
    // A wrapped preview can be longer than the dialog. Its owner bounds it.
    let limit = rows.max(1000);
    let Value::Table(table) = &value else {
        let Value::String(text) = &value else {
            return Err(Error::runtime("Expected text or an array of lines"));
        };
        return Ok(text
            .to_string_lossy()
            .lines()
            .take(limit.into())
            .map(|text| Line {
                spans: vec![Span {
                    text: text.replace(char::is_control, " "),
                    ..Default::default()
                }],
                background: None,
            })
            .collect());
    };
    let backgrounds = table
        .clone()
        .sequence_values::<Value>()
        .take(limit.into())
        .map(|row| match row? {
            Value::Table(row) => row.get("background"),
            _ => Ok(None),
        })
        .collect::<Result<Vec<Option<String>>>>()?;
    Ok(lines(value, limit)?
        .into_iter()
        .zip(backgrounds)
        .map(|(spans, background)| Line { spans, background })
        .collect())
}
