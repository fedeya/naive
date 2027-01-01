use std::collections::HashMap;

use mlua::{Function, Lua, LuaSerdeExt, Result, Table, UserData};
use naive_client::{
    AdvertisedTurn, App, History, LastResult, LiveTerminal, OptionSpec, Outcome, PanelId,
    ResourceId, RunId, Session, Setup, Status, Turn,
};
use unicode_segmentation::UnicodeSegmentation;

use super::Resource;

/// Keep the reply destination independent of mutable Lua presentation fields.
pub(crate) struct RequestTarget {
    pub run: RunId,
    pub id: String,
}

impl UserData for RequestTarget {}

pub(super) fn window_snapshot(
    lua: &Lua,
    app: &App,
    id: PanelId,
    view: &naive_client::ViewState,
) -> Result<Table> {
    let snapshot = lua.create_table()?;
    snapshot.set("id", id.get())?;
    snapshot.set("resource", Resource::get(lua, app, view.resource)?)?;
    if matches!(view.resource, ResourceId::Conversation(_)) {
        snapshot.set("following", view.anchor.is_none())?;
        snapshot.set("saved_turn", view.anchor.map(|a| a.turn + 1))?;
    }
    snapshot.set("floating", view.floating)?;
    Ok(snapshot)
}

/// The pending requests of a turn. The index matches the one Lua sees.
pub(super) fn request_list(lua: &Lua, turn: &Turn, index: usize) -> Result<Table> {
    let items = lua.create_table()?;
    for request in &turn.requests {
        let item = lua.create_table()?;
        item.set(
            "handle",
            RequestTarget {
                run: turn.id,
                id: request.id.clone(),
            },
        )?;
        item.set("id", request.id.as_str())?;
        item.set("session", turn.id.session.index() + 1)?;
        item.set("turn", index)?;
        item.set("kind", request.kind.as_str())?;
        if !request.data.is_null() {
            item.set("data", lua.to_value(&request.data)?)?;
        }
        item.set("title", request.title.as_str())?;
        item.set("description", request.description.as_str())?;
        item.set("responding", request.responding)?;
        let actions = lua.create_table()?;
        for action in &request.actions {
            let choice = lua.create_table()?;
            choice.set("id", action.id.as_str())?;
            choice.set("label", action.label.as_str())?;
            choice.set("detail", action.detail.as_deref())?;
            actions.raw_push(choice)?;
        }
        item.set("actions", actions)?;
        items.raw_push(item)?;
    }
    Ok(items)
}
pub(crate) fn terminal_list(lua: &Lua, live: &[LiveTerminal]) -> Result<Table> {
    let items = lua.create_table()?;
    for terminal in live {
        items.raw_push(terminal_item(lua, terminal)?)?;
    }
    Ok(items)
}

pub(crate) fn terminal_item(lua: &Lua, terminal: &LiveTerminal) -> Result<Table> {
    let item = lua.create_table()?;
    item.set("host", terminal.spec.host.as_deref())?;
    item.set("cwd", terminal.spec.cwd.as_path())?;
    item.set("command", terminal.spec.argv.clone())?;
    item.set("resource", Resource::terminal(lua, terminal.resource)?)?;
    if let ResourceId::Terminal(id) = terminal.resource {
        item.set("id", id)?;
    }
    item.set("process", terminal.process())?;
    Ok(item)
}

/// The options that apply to a session, each with its current value.
pub(crate) fn option_list<'a>(
    lua: &Lua,
    options: impl IntoIterator<Item = (&'a OptionSpec, &'a str)>,
) -> Result<Table> {
    let items = lua.create_table()?;
    for (spec, value) in options {
        let item = lua.create_table_with_capacity(0, 5)?;
        item.set("id", spec.id.as_str())?;
        item.set("name", spec.name.as_str())?;
        item.set("value", value)?;
        let choices = lua.create_table_with_capacity(spec.choices.len(), 0)?;
        for choice in &spec.choices {
            let entry = lua.create_table_with_capacity(0, 3)?;
            entry.set("id", choice.id.as_str())?;
            entry.set("label", choice.label.as_str())?;
            entry.set("detail", choice.detail.as_str())?;
            if choice.id == value {
                item.set("label", choice.label.as_str())?;
            }
            choices.raw_push(entry)?;
        }
        item.set("choices", choices)?;
        items.raw_push(item)?;
    }
    Ok(items)
}

/// Scoped to one list, so catalog changes and new defaults take effect
/// on the next read without invalidating snapshots held by callbacks.
#[derive(Default)]
pub(super) struct OptionSnapshots<'a>(
    HashMap<(Option<&'a str>, &'a str, &'a naive_client::Settings), Table>,
);

impl<'a> OptionSnapshots<'a> {
    pub(super) fn item(
        &mut self,
        lua: &Lua,
        app: &'a App,
        s: &'a Session,
        project: &str,
    ) -> Result<Table> {
        let item = session_fields(lua, app, s, project)?;
        let meta = match self
            .0
            .entry((s.host.as_deref(), app.backend(s.id), &s.meta.options))
        {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let build: Function = lua.named_registry_value("naive.option_snapshot")?;
                entry.insert(build.call(session_options(lua, app, s)?)?)
            }
        };
        item.set_metatable(Some(meta.clone()))?;
        Ok(item)
    }
}

fn session_options(lua: &Lua, app: &App, s: &Session) -> Result<Table> {
    let options = app.options(s.id);
    option_list(lua, options.iter().map(|(o, c)| (*o, c.id.as_str())))
}

/// Outlives a frame in Lua, so it only has plain values and stable handles.
pub(crate) fn session_item(lua: &Lua, app: &App, s: &Session, project: &str) -> Result<Table> {
    let item = session_fields(lua, app, s, project)?;
    item.set("options", session_options(lua, app, s)?)?;
    Ok(item)
}

fn turn_summary(lua: &Lua, app: &App, turn: &Turn) -> Result<Table> {
    let latest = lua.create_table_with_capacity(0, 9)?;
    let status = match &turn.status {
        Status::Queued => "queued",
        Status::Sending => "sending",
        Status::Running => "running",
        Status::Finished(Outcome::Completed) => "completed",
        Status::Finished(Outcome::Interrupted) => "interrupted",
        Status::Finished(Outcome::Failed(reason)) => {
            latest.raw_set("error", reason.as_str())?;
            "failed"
        }
    };
    latest.raw_set("status", status)?;
    latest.raw_set("requests", !turn.requests.is_empty())?;
    latest.raw_set("index", turn.id.index)?;
    latest.raw_set("progress", turn.progress.as_deref())?;
    latest.raw_set("activity", turn.activity.as_deref())?;
    latest.raw_set("duration_ms", turn.duration_ms)?;
    latest.raw_set(
        "interruptible",
        app.interruptible(turn.id.session).is_some(),
    )?;
    let items = lua.create_table()?;
    for item in turn.items.iter().rev() {
        let kind = item.info.kind.as_str();
        if !items.contains_key(kind)? {
            let entry = lua.create_table_with_capacity(0, 2)?;
            entry.raw_set("id", item.id.as_str())?;
            entry.raw_set("bytes", item.text.len())?;
            items.raw_set(kind, entry)?;
        }
    }
    latest.raw_set("items", items)?;
    Ok(latest)
}

fn session_fields(lua: &Lua, app: &App, s: &Session, project: &str) -> Result<Table> {
    let active = app.current().is_some_and(|current| current.id == s.id);
    let item = lua.create_table_with_capacity(0, 32)?;
    item.raw_set("id", s.id.index() + 1)?;
    item.raw_set("host", s.host.as_deref())?;
    item.raw_set("uuid", s.uuid.to_string())?;
    if let Some(parent) = s.parent {
        item.raw_set("parent", parent.index() + 1)?;
    }
    if let Some(conv) = &s.meta.conversation {
        item.raw_set("native_id", conv.native_id.as_str())?;
        item.raw_set("conversation_provider", conv.provider.as_str())?;
    }
    if !s.previous_conversations.is_empty() {
        let previous = lua.create_table_with_capacity(s.previous_conversations.len(), 0)?;
        for segment in &s.previous_conversations {
            let entry = lua.create_table_with_capacity(0, 2)?;
            entry.raw_set("provider", segment.conversation.provider.as_str())?;
            entry.raw_set("native_id", segment.conversation.native_id.as_str())?;
            previous.raw_push(entry)?;
        }
        item.raw_set("previous_conversations", previous)?;
    }
    item.raw_set("active", active)?;
    item.raw_set("visited", app.visited(s.id))?;
    item.raw_set("updated_at", s.updated_at)?;
    item.raw_set(
        "conversation",
        Resource::get(lua, app, ResourceId::Conversation(s.id))?,
    )?;
    item.raw_set(
        "draft_resource",
        Resource::get(lua, app, ResourceId::Draft(s.id))?,
    )?;
    let requests = match s.active_turn() {
        Some(turn) => request_list(lua, turn, s.turns.len())?,
        None => lua.create_table()?,
    };
    item.raw_set("requests", requests)?;
    if let Some(title) = s.meta.title.as_deref() {
        item.raw_set("title", title)?;
    }
    item.raw_set("project", project)?;
    item.raw_set("root", s.project())?;
    item.raw_set("cwd", s.directory.as_path())?;
    let backend = app.backend(s.id);
    item.raw_set("provider", backend)?;
    item.raw_set("send_failed", s.send_failed)?;
    item.raw_set("loaded_turns", s.turns.len())?;
    item.raw_set("has_older", s.has_older())?;
    item.raw_set("older_failed", s.pagination.older_failed)?;
    item.raw_set("unseen_turns", s.unseen_turns())?;
    item.raw_set("ready", s.setup.is_none())?;
    item.raw_set("queued", s.queued())?;
    if let Some(setup) = &s.setup {
        let info = lua.create_table_with_capacity(0, 3)?;
        match setup {
            Setup::Deferred => info.raw_set("state", "deferred")?,
            Setup::Running { since, step } => {
                let seconds = since.elapsed().unwrap_or_default().as_secs();
                info.raw_set("state", "running")?;
                info.raw_set("seconds", seconds)?;
                item.raw_set("setup_seconds", seconds)?;
                if let Some(step) = step.as_deref() {
                    info.raw_set("step", step)?;
                    item.raw_set("setup_step", step)?;
                }
            }
            Setup::Failed(reason) => {
                info.raw_set("state", "failed")?;
                info.raw_set("error", reason.as_str())?;
            }
        }
        item.raw_set("setup", info)?;
    }
    item.raw_set(
        "history",
        match &s.pagination.history {
            History::Unloaded => "unloaded",
            History::Loading => "loading",
            History::Ready => "ready",
            History::Failed(_) => "failed",
        },
    )?;
    if let Some(advertised) = s.advertised {
        item.raw_set(
            "advertised",
            match advertised {
                AdvertisedTurn::Queued => "queued",
                AdvertisedTurn::Sending => "sending",
                AdvertisedTurn::Running => "running",
                AdvertisedTurn::NeedsInput => "needs_input",
            },
        )?;
    }
    if let Some(result) = s.summary.result {
        item.raw_set(
            "last_result",
            match result {
                LastResult::Completed => "completed",
                LastResult::Interrupted => "interrupted",
                LastResult::Failed => "failed",
            },
        )?;
    }
    item.raw_set("active_turn", s.active_turn().is_some())?;
    if let Some(turn) = s.latest() {
        item.raw_set("latest_turn", turn_summary(lua, app, turn)?)?;
    }
    let status: String = lua
        .named_registry_value::<Function>("naive.session_status")?
        .call(&item)?;
    item.raw_set("status", status)?;
    item.raw_set("unread", s.advertised.is_none() && s.summary.unread())?;
    item.raw_set(
        "finished",
        s.summary.result.is_some()
            && s.setup.is_none()
            && s.active_turn().is_none()
            && s.advertised.is_none()
            && !matches!(s.pagination.history, History::Failed(_)),
    )?;
    item.raw_set("saved", s.meta.conversation.is_some())?;
    if let Some(stage) = s.meta.stage.as_deref() {
        item.raw_set("stage", stage)?;
    }
    let links = lua.create_table_with_capacity(0, s.meta.links.len())?;
    for (k, v) in &s.meta.links {
        links.raw_set(k.as_str(), v.as_str())?;
    }
    item.raw_set("links", links)?;
    item.raw_set("busy", s.busy())?;
    item.raw_set("steerable", app.steerable(s.id))?;
    item.raw_set("background", s.background())?;
    if let Some(context) = s.context
        && s.meta
            .conversation
            .as_ref()
            .is_some_and(|r| r.provider == backend)
    {
        let window = lua.create_table_with_capacity(0, 2)?;
        window.raw_set("used", context.used)?;
        window.raw_set("limit", context.limit)?;
        item.raw_set("context", window)?;
    }
    item.raw_set("has_draft", !s.draft.is_empty())?;
    let text = s
        .latest()
        .filter(|turn| !matches!(turn.status, Status::Finished(_)))
        .map_or(&s.draft, |turn| &turn.prompt);
    if !text.is_empty() {
        let preview: String = text
            .graphemes(true)
            .take(80)
            .take_while(|g| !g.contains(['\r', '\n']))
            .collect();
        let trimmed = preview.trim();
        if !trimmed.is_empty() {
            item.raw_set("preview", trimmed)?;
        }
    }
    Ok(item)
}

pub(super) fn context(
    lua: &Lua,
    app: &App,
    projects: &[String],
    width: u16,
    height: u16,
) -> Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("width", width)?;
    ctx.set("terminals", terminal_list(lua, app.terminals())?)?;
    let windows = lua.create_table()?;
    for (key, resource) in app.terminal_windows().chain(app.resource_tabs()) {
        windows.set(key, Resource::get(lua, app, resource)?)?;
    }
    ctx.set("windows", windows)?;
    let selected = lua.create_table()?;
    for (key, resource) in app.selected_resources() {
        selected.set(key, Resource::get(lua, app, resource)?)?;
    }
    ctx.set("selected", selected)?;
    ctx.set("focused_group", app.focused_group())?;
    if let Some(id) = app.last_conversation_window()
        && let Some(view) = app.panels.window(id)
    {
        ctx.set("last_conversation", id.get())?;
        ctx.set("conversation_window", window_snapshot(lua, app, id, view)?)?;
    }
    ctx.set("height", height)?;
    let active = app.current().map(|s| s.id);
    ctx.set("active", active.map(|id| id.index() + 1))?;
    let sessions = lua.create_table_with_capacity(projects.len(), 0)?;
    let mut options = OptionSnapshots::default();
    let slots = app.sessions().iter().zip(projects);
    for (s, project) in slots.filter(|(s, _)| !s.deleted) {
        let item = options.item(lua, app, s, project)?;
        if Some(s.id) == active {
            ctx.set("session", item.clone())?;
        }
        sessions.raw_push(item)?;
    }
    ctx.set("sessions", sessions)?;

    if let Some(session) = active {
        ctx.set(
            "draft",
            Resource::get(lua, app, ResourceId::Draft(session))?,
        )?;
        ctx.set("draft_text", app.sessions()[session.index()].draft.as_str())?;
        ctx.set("following", app.anchor(session).is_none())?;
    }
    Ok(ctx)
}
