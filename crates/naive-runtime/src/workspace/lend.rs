use super::lazy::shared_value_to_lua;
use super::snapshot::{OptionSnapshots, request_list, window_snapshot};
use super::{Resource, option_list, session_item, transcript};
use mlua::{Error, Lua, Result, Table, Value};
use naive_client::{App, History, Item, ItemStatus, LiveTerminal, ResourceId, Session, SplitSize};

fn transcript_item(lua: &Lua, item: &Item) -> Result<Table> {
    let spec = lua.create_table_with_capacity(0, 6)?;
    spec.raw_set("id", item.id.as_str())?;
    spec.raw_set("kind", item.info.kind.as_str())?;
    spec.raw_set("title", item.info.title.as_str())?;
    spec.raw_set("foldable", item.is_foldable())?;
    let data = shared_value_to_lua(lua, &item.info.data)?;
    if !data.is_nil() {
        spec.raw_set("data", data)?;
    }
    spec.raw_set("status", item_status(item.info.status))?;
    Ok(spec)
}

pub(super) fn item_status(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Running => "running",
        ItemStatus::Completed => "completed",
        ItemStatus::Failed => "failed",
        ItemStatus::Declined => "declined",
        ItemStatus::Interrupted => "interrupted",
    }
}

/// Let Lua read any session during a call. Nothing is copied until it asks.
pub(crate) fn lend<R>(
    lua: &Lua,
    lent: &Table,
    app: &App,
    call: impl FnOnce() -> Result<R>,
) -> Result<R> {
    let session = |id: usize| {
        let session = id.checked_sub(1).and_then(|i| app.sessions().get(i));
        session.ok_or_else(|| Error::runtime("Unknown session"))
    };
    lua.scope(|scope| {
        let sessions = scope.create_function(
            |lua,
             (writable, prefix, id, active, uuid): (
                bool,
                Option<String>,
                Option<usize>,
                bool,
                Option<String>,
            )| {
                let uuid = match uuid.map(|s| s.parse::<naive_client::Uuid>()).transpose() {
                    Ok(uuid) => uuid,
                    Err(_) => return Ok(Vec::new()),
                };
                let id = if active {
                    let Some(current) = app.current() else {
                        return Ok(Vec::new());
                    };
                    let active_id = current.id.index() + 1;
                    if id.is_some_and(|id| id != active_id) {
                        return Ok(Vec::new());
                    }
                    Some(active_id)
                } else {
                    id
                };
                let mut options = OptionSnapshots::default();
                let mut labels = None;
                let slots = match id {
                    None => app.sessions(),
                    Some(0) => &[],
                    Some(id) => app.sessions().get(id - 1..id).unwrap_or_default(),
                };
                slots
                    .iter()
                    .filter(|s| !s.deleted && uuid.is_none_or(|value| s.uuid == value))
                    .filter(|s| {
                        prefix
                            .as_ref()
                            .is_none_or(|p| s.links.keys().any(|k| k.starts_with(p)))
                    })
                    .filter(|s| !writable || !app.read_only(s.id))
                    .map(|s| {
                        if id.is_some() || uuid.is_some() {
                            return session_item(lua, app, s, &app.label(s));
                        }
                        let labels = labels.get_or_insert_with(|| app.project_labels());
                        options.item(lua, app, s, &labels[&(s.host.as_deref(), s.project())])
                    })
                    .collect::<Result<Vec<_>>>()
            },
        )?;
        lent.set("sessions", sessions)?;
        lent.set(
            "terminal_id",
            scope.create_function(|_, resource: mlua::AnyUserData| {
                let id = resource.borrow::<Resource>()?.id;
                Ok(match id {
                    ResourceId::Terminal(n) if app.terminals().iter().any(|t| t.resource == id) => {
                        Some(n)
                    }
                    _ => None,
                })
            })?,
        )?;
        lent.set(
            "terminal_text",
            scope.create_function(
                |lua, (resource, limit): (mlua::AnyUserData, Option<usize>)| {
                    let id = resource.borrow::<Resource>()?.id;
                    let Some(text) = app
                        .terminals()
                        .iter()
                        .find(|t| t.resource == id)
                        .and_then(LiveTerminal::text)
                    else {
                        return Ok(None);
                    };
                    let text = text.trim_end();
                    let tail = match limit {
                        Some(0) => "",
                        Some(n) => text
                            .rmatch_indices('\n')
                            .nth(n - 1)
                            .map_or(text, |(i, _)| &text[i + 1..]),
                        None => text,
                    };
                    lua.create_string(tail).map(Some)
                },
            )?,
        )?;
        lent.set(
            "options",
            scope.create_function(
                |lua,
                 (backend, overrides, id, host): (
                    Option<String>,
                    Option<naive_client::Settings>,
                    Option<usize>,
                    Option<String>,
                )| {
                    let (name, id) = match backend.as_deref() {
                        Some(name) => (name, id.map(session).transpose()?.map(|s| s.id)),
                        None => {
                            let Some(current) = app.current() else {
                                return lua.create_table();
                            };
                            (app.backend(current.id), Some(current.id))
                        }
                    };
                    let overrides = overrides.unwrap_or_default();
                    let choices = match (id, host) {
                        (None, Some(host)) => app.preview_options_on(&host, name, &overrides),
                        _ => app.preview_options(name, id, &overrides),
                    };
                    option_list(
                        lua,
                        choices
                            .into_iter()
                            .map(|(spec, choice)| (spec, choice.id.as_str())),
                    )
                },
            )?,
        )?;
        lent.set(
            "layout_split",
            scope.create_function(|lua, ()| {
                Ok(lua
                    .app_data_ref::<naive_client::Panels>()
                    .is_some_and(|p| app.has_layout_split(p.focused())))
            })?,
        )?;
        lent.set(
            "windows",
            scope.create_function(|lua, current_only: bool| {
                let items = lua.create_table()?;
                let Some(panels) = lua.app_data_ref::<naive_client::Panels>() else {
                    return Ok(items);
                };
                let focused = panels.owner(panels.focused());
                for leaf in app.window_leaves() {
                    let id = leaf.id;
                    if current_only && id != focused {
                        continue;
                    }
                    let Some(view) = panels.window(id) else {
                        continue;
                    };
                    let snapshot = window_snapshot(lua, app, id, view)?;
                    snapshot.set("anchor_turn", view.anchor.map(|a| a.turn + 1))?;
                    snapshot.set(
                        "anchor_item",
                        view.anchor.filter(|a| !a.is_display()).map(|a| a.item),
                    )?;
                    snapshot.set("group", leaf.group)?;
                    snapshot.set("independent", leaf.independent)?;
                    snapshot.set("visible", leaf.visible)?;
                    snapshot.set("focused", focused == id)?;
                    items.raw_push(snapshot)?;
                }
                Ok(items)
            })?,
        )?;
        lent.set(
            "split_size",
            scope.create_function(|_, key: String| {
                Ok(match app.split_size(&format!("@divider:{key}")) {
                    Some(SplitSize::Percent(n)) => (Some(n / 100.0), Some("ratio")),
                    Some(SplitSize::Cells(n)) => (Some(f64::from(n)), Some("cells")),
                    None => (None, None),
                })
            })?,
        )?;
        lent.set(
            "window_resource",
            scope.create_function(|lua, key: String| {
                app.window_root(&key)
                    .map(|id| Resource::get(lua, app, id))
                    .transpose()
            })?,
        )?;
        lent.set(
            "draft",
            scope.create_function(|lua, id: usize| lua.create_string(&session(id)?.draft))?,
        )?;
        lent.set(
            "conversation",
            app.current()
                .map(|s| Resource::get(lua, app, ResourceId::Conversation(s.id)))
                .transpose()?,
        )?;
        lent.set("session", app.current().map_or(0, |s| s.id.index() + 1))?;
        lent.set(
            "interruptible",
            scope.create_function(|_, id: usize| {
                Ok(app.interruptible(session(id)?.id).map(|run| run.index))
            })?,
        )?;
        lent.set(
            "turns",
            scope.create_function(
                |lua,
                 (id, last, items, output, through, offsets): (
                    usize,
                    usize,
                    usize,
                    bool,
                    usize,
                    Option<Table>,
                )| {
                    turns(
                        lua,
                        session(id)?,
                        last,
                        items,
                        output,
                        through,
                        offsets.as_ref(),
                    )
                },
            )?,
        )?;
        lent.set(
            "revision",
            scope.create_function(|_, id: usize| {
                let s = session(id)?;
                Ok((s.revision, s.history_revision))
            })?,
        )?;
        let result = call();
        lent.set("sessions", Value::Nil)?;
        lent.set("terminal_id", Value::Nil)?;
        lent.set("terminal_text", Value::Nil)?;
        lent.set("options", Value::Nil)?;
        lent.set("draft", Value::Nil)?;
        lent.set("conversation", Value::Nil)?;
        lent.set("session", Value::Nil)?;
        lent.set("window_resource", Value::Nil)?;
        lent.set("split_size", Value::Nil)?;
        lent.set("windows", Value::Nil)?;
        lent.set("layout_split", Value::Nil)?;
        lent.set("interruptible", Value::Nil)?;
        lent.set("turns", Value::Nil)?;
        lent.set("revision", Value::Nil)?;
        result
    })
}

/// The latest turns with their latest items, or the reason why there are none yet.
fn turns(
    lua: &Lua,
    session: &Session,
    last: usize,
    items: usize,
    output: bool,
    through: usize,
    offsets: Option<&Table>,
) -> Result<(Option<Table>, Option<String>)> {
    if session.turns.is_empty() {
        match &session.history {
            History::Ready => {}
            History::Unloaded => return Ok((None, None)),
            History::Loading => return Ok((None, Some("loading".into()))),
            History::Failed(reason) => return Ok((None, Some(reason.clone()))),
        }
    }
    let list = lua.create_table()?;
    let end = through.min(session.turns.len());
    let latest = &session.turns[end.saturating_sub(last)..end];
    let total: usize = latest.iter().map(|turn| turn.items.len()).sum();
    let mut skip = total.saturating_sub(items);
    for (index, turn) in latest.iter().enumerate() {
        let spec = lua.create_table()?;
        spec.set("index", end - latest.len() + index + 1)?;
        let run = if turn.key != 0 {
            turn.key
        } else {
            (turn.id.index + 1) as u64
        };
        spec.set("run", run)?;
        spec.set("structure", turn.structure_revision)?;
        spec.set("active", turn.active())?;
        let previous = offsets
            .map(|t| t.raw_get::<Option<Table>>(run))
            .transpose()?
            .flatten();
        let same_structure = previous.as_ref().is_some_and(|p| {
            p.raw_get::<Option<u64>>(1).ok().flatten() == Some(turn.structure_revision)
        });
        let cache = previous
            .as_ref()
            .map(|p| p.raw_get::<Option<Table>>(2))
            .transpose()?
            .flatten();
        let revision = turn
            .items
            .iter()
            .fold(0u64, |sum, item| sum.wrapping_add(item.revision));
        if same_structure
            && let Some(p) = &cache
            && p.raw_get::<Option<mlua::LuaString>>("prompt")?
                .is_some_and(|s| *s.as_bytes() == *turn.prompt.as_bytes())
            && p.raw_get::<Option<usize>>("count")? == Some(turn.items.len())
            && p.raw_get::<Option<bool>>("active")? == Some(turn.active())
            && p.raw_get::<Option<u64>>("revision")? == Some(revision)
        {
            list.raw_push(run)?;
            continue;
        }
        spec.set("uuid", turn.uuid.to_string())?;
        spec.set("revision", revision)?;
        spec.set("notice", turn.notice.as_deref())?;
        spec.set("prompt", turn.prompt.as_str())?;
        spec.set("prompt_item", transcript::prompt(lua, turn)?)?;
        spec.set("accepted", turn.prompt_status == ItemStatus::Completed)?;
        transcript::status(&spec, turn)?;
        let items = lua.create_table()?;
        let skipped = skip.min(turn.items.len());
        skip -= skipped;
        for (n, item) in turn.items[skipped..].iter().enumerate() {
            let entry = transcript_item(lua, item)?;
            if output || !item.info.is_tool() {
                let pos = skipped + n;
                let from = previous
                    .as_ref()
                    .filter(|_| {
                        same_structure
                            || cache.as_ref().is_some_and(|p| {
                                p.raw_get::<Option<u64>>(2 * pos + 1).ok().flatten()
                                    == Some(item.revision)
                                    && p.raw_get::<String>(2 * pos + 2)
                                        .is_ok_and(|id| id == item.id)
                            })
                    })
                    .map(|p| p.raw_get::<Option<usize>>(item.id.as_str()))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default();
                entry.set("offset", from)?;
                entry.set(
                    "text",
                    item.text
                        .get(from..)
                        .ok_or_else(|| Error::runtime("invalid item offset"))?,
                )?;
                entry.set("revision", item.revision)?;
            }
            items.raw_push(entry)?;
        }
        spec.set("items", items)?;
        if turn.active() {
            let index = end - latest.len() + index + 1;
            spec.set("requests", request_list(lua, turn, index)?)?;
        }
        list.raw_push(spec)?;
    }
    Ok((Some(list), None))
}
