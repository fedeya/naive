use crate::workspace::Resource;
use crate::workspace::input::InputSpec;
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, Value};
use naive_client::{App, PanelId, PanelKey, ResourceId};
use naive_ui::{Bounds, DraftCursor, Extent, Node, View};
use std::collections::HashSet;

pub(super) enum Leaf {
    Responsive(Function, u8),
    Prepared {
        id: PanelId,
        render: Option<Function>,
        win: Table,
        peers: Table,
    },
    Overlay(Box<[Node<Leaf>; 2]>),
    Raised(Box<Node<Leaf>>),
    Split {
        key: String,
        horizontal: bool,
        initial: Extent,
        ratio: bool,
        minimum: [u16; 2],
        children: Box<[Node<Leaf>; 2]>,
    },
    Mounted(PanelId),
    Surface(u64),
    Windows {
        resource: AnyUserData,
        key: String,
        title: String,
        follow: Option<bool>,
        reveal: bool,
        scope: Option<Table>,
        render: Option<Function>,
        projection: Option<Value>,
    },
    Document(String, String, Table),
    Text {
        key: String,
        title: String,
        text: Value,
        scroll: bool,
        context: Option<String>,
        dim_with: Option<PanelKey>,
    },
    Input(Box<InputSpec>),
}

pub(super) fn separator_lines(
    lua: &Lua,
    ui: &Table,
    areas: &[Bounds],
    focused: Option<&Bounds>,
) -> Result<Table> {
    let rect = |area: &Bounds| {
        let rect = lua.create_table_with_capacity(0, 4)?;
        rect.set("x", area.x)?;
        rect.set("y", area.y)?;
        rect.set("width", area.width)?;
        rect.set("height", area.height)?;
        Ok::<_, Error>(rect)
    };
    let rects = lua.create_table_with_capacity(areas.len(), 0)?;
    for area in areas {
        rects.raw_push(rect(area)?)?;
    }
    ui.get::<Function>("window_separators")?
        .call((rects, focused.map(rect).transpose()?))
}

pub(super) fn layout_window(
    app: &App,
    node: Table,
    seen: &mut HashSet<PanelKey>,
    id: PanelId,
    area: Bounds,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    let native = !matches!(
        app.panels.window(id).unwrap().resource,
        ResourceId::Plugin(..)
    );
    let tree = parse_node(app, node, &mut HashSet::new(), 0)?;
    let mut children = layout_nodes(app, tree, area.width, area.height, cursor)?;
    let mut mounted = false;
    for (child, rect) in &mut children {
        let local = match child {
            Leaf::Surface(handle) if native && *handle == id.get() && !mounted => {
                *child = Leaf::Mounted(id);
                mounted = true;
                None
            }
            Leaf::Document(key, _, node) => {
                if node.get::<Option<u64>>("_window")? == Some(id.get())
                    && !mounted
                    && app.window_session(id).is_some()
                {
                    mounted = true;
                }
                Some(key.as_str())
            }
            Leaf::Text { key, .. } => Some(key.as_str()),
            Leaf::Input(input) if input.draft.is_none() => Some(input.key.as_str()),
            Leaf::Input(input) => {
                if !seen.insert(PanelKey::global(input.key.clone())) {
                    return Err(Error::runtime("Duplicate draft key"));
                }
                None
            }
            _ => {
                return Err(Error::runtime(
                    "A split cannot mount another window or surface",
                ));
            }
        };
        if let Some(key) = local
            && !seen.insert(PanelKey::window(id, key))
        {
            return Err(Error::runtime("Duplicate window widget key"));
        }
        rect.x += area.x;
        rect.y += area.y;
    }
    if native && !mounted {
        return Err(Error::runtime("A split layout must include win:view()"));
    }
    Ok(children)
}

pub(super) fn layout_in(
    app: &App,
    tree: Node<Leaf>,
    area: Bounds,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    let mut children = layout_nodes(app, tree, area.width, area.height, cursor)?;
    for (_, rect) in &mut children {
        rect.x += area.x;
        rect.y += area.y;
    }
    Ok(children)
}

pub(super) fn layout_nodes(
    app: &App,
    tree: Node<Leaf>,
    width: u16,
    height: u16,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    tree.layout_measured(width, height, |leaf, columns| {
        let Leaf::Input(spec) = leaf else { return None };
        if !spec.view.vim {
            return None;
        }
        let limit = spec.max_rows?.max(1);
        let inner = columns.saturating_sub(2 * spec.view.inset());
        let session = app.sessions().get(spec.draft?.index())?;
        let caret = if app.current().is_some_and(|s| s.id == session.id) {
            cursor
        } else {
            DraftCursor::Inactive
        };
        let (text, _) = caret.display(&session.draft, &spec.view.conceal);
        let visible = if session.draft.is_empty() {
            &spec.view.placeholder[..]
        } else {
            &text
        };
        let rows = naive_ui::draft_rows(visible, inner)
            .take(limit.into())
            .count();
        Some((rows as u16).saturating_add(spec.view.extra_rows()))
    })
    .map_err(Error::external)
}

pub(crate) fn extent(value: f64) -> Result<Extent> {
    if value > 0.0 && value < 1.0 {
        Ok(Extent::Fraction(value))
    } else if value.fract() == 0.0 && (0.0..=f64::from(u16::MAX)).contains(&value) {
        Ok(Extent::Cells(value as u16))
    } else {
        Err(Error::runtime(
            "Expected whole cells (0–65535) or a fraction between 0 and 1",
        ))
    }
}

pub(crate) fn node_extent(node: &Table, key: &str) -> Result<Option<Extent>> {
    node.get::<Option<f64>>(key)?.map(extent).transpose()
}

pub(super) fn parse_node(
    app: &App,
    node: Table,
    seen: &mut HashSet<PanelKey>,
    depth: u8,
) -> Result<Node<Leaf>> {
    if depth > 32 {
        return Err(Error::runtime("Workspace layout exceeds 32 levels"));
    }
    let kind = node.get::<String>("kind")?;
    let view = match kind.as_str() {
        "row" | "column" => {
            let children = node
                .sequence_values::<Table>()
                .map(|value| parse_node(app, value?, seen, depth + 1))
                .collect::<Result<Vec<_>>>()?;
            if kind == "row" {
                View::Row(children)
            } else {
                View::Column(children)
            }
        }
        "responsive" => View::Leaf(Leaf::Responsive(node.get("render")?, depth)),
        "overlay" => {
            if node.raw_len() != 2 {
                return Err(Error::runtime("ui.overlay needs two children"));
            }
            View::Leaf(Leaf::Overlay(Box::new([
                parse_node(app, node.raw_get(1)?, seen, depth + 1)?,
                parse_node(app, node.raw_get(2)?, seen, depth + 1)?,
            ])))
        }
        "surface" => View::Leaf(Leaf::Surface(node.get("id")?)),
        "document" | "text" | "input" | "windows" | "split" => {
            let key = match node.get::<Option<String>>("key")? {
                Some(key) if !key.is_empty() => key,
                None if kind == "text" => format!("@text:{}", seen.len()),
                _ => return Err(Error::runtime("Expected a nonempty view key")),
            };
            if !seen.insert(PanelKey::global(key.clone())) {
                return Err(Error::runtime(format!("Duplicate view key: {key}")));
            }
            let title = node
                .get::<Option<String>>("title")?
                .unwrap_or_default()
                .replace(char::is_control, " ");
            View::Leaf(match kind.as_str() {
                "split" => {
                    if node.raw_len() != 2 {
                        return Err(Error::runtime("ui.split needs two children"));
                    }
                    let horizontal = match node.get::<Option<String>>("direction")?.as_deref() {
                        None | Some("right") => true,
                        Some("down") => false,
                        _ => return Err(Error::runtime("Expected right or down")),
                    };
                    let initial = node_extent(&node, "size")?.unwrap_or(Extent::Fraction(0.5));
                    let ratio = match node.get::<Option<String>>("sizing")?.as_deref() {
                        None => matches!(initial, Extent::Fraction(_)),
                        Some("ratio") => true,
                        Some("cells") => false,
                        _ => return Err(Error::runtime("Expected ratio or cells")),
                    };
                    Leaf::Split {
                        key,
                        horizontal,
                        initial,
                        ratio,
                        minimum: [
                            node.get::<Option<u16>>("min_first")?.unwrap_or(1),
                            node.get::<Option<u16>>("min_second")?.unwrap_or(1),
                        ],
                        children: Box::new([
                            parse_node(app, node.raw_get(1)?, seen, depth + 1)?,
                            parse_node(app, node.raw_get(2)?, seen, depth + 1)?,
                        ]),
                    }
                }
                "windows" => {
                    let resource = node.get::<AnyUserData>("resource")?;
                    let root = resource.borrow::<Resource>()?.id;
                    Leaf::Windows {
                        resource,
                        key,
                        title: if title.is_empty() {
                            if matches!(root, ResourceId::Terminal(_)) {
                                "Terminal".into()
                            } else {
                                "Transcript".into()
                            }
                        } else {
                            title
                        },
                        follow: node.get("follow")?,
                        reveal: node.get("reveal")?,
                        scope: node.get("scope")?,
                        render: node.get("render")?,
                        projection: match node.get::<Value>("projection")? {
                            Value::Nil => None,
                            value @ (Value::Function(_) | Value::Table(_)) => Some(value),
                            _ => {
                                return Err(Error::runtime(
                                    "Expected a transcript projection function or table",
                                ));
                            }
                        },
                    }
                }
                "document" => Leaf::Document(key, title, node.clone()),
                "input" => Leaf::Input(Box::new(InputSpec::parse(&node, key, title, app)?)),
                _ => Leaf::Text {
                    key,
                    title,
                    text: node.get("text")?,
                    scroll: node.get("scroll")?,
                    context: node.get("context")?,
                    dim_with: node
                        .get::<Option<String>>("dim_with")?
                        .map(|key| PanelKey::parse(&key)),
                },
            })
        }
        _ => return Err(Error::runtime(format!("Unknown workspace view: {kind}"))),
    };
    Ok(Node {
        width: node_extent(&node, "width")?,
        height: node_extent(&node, "height")?,
        view,
    })
}
