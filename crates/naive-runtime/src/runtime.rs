//! UI callbacks stay on the UI thread. Workers exchange ordinary Rust values with the client.
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::agent::ToolStep;
use crate::float::FloatSpec;
use crate::role::Role;
use crate::workspace::{RequestTarget, Resource, Scene, lend, styled_rows};
use mlua::{Function, IntoLua, IntoLuaMulti, Lua, LuaSerdeExt, Table, Value};
use naive_client::{
    App, Binding, Command, Direction, Effect, History, HttpHead, HttpSpec, InputBuffer,
    InsertAction, ItemId, Keymap, LastResult, LiveTerminal, Msg, NetAddress, NetEvent, NetRequest,
    NetSpec, OpenIntent, Panels, ProcessEvent, ProcessInput, ProcessRequest, ProcessSpec, Response,
    SessionId, SetupEvent, Stream, TerminalAlert, TerminalEvent, TerminalPlacement, TerminalSplit,
    UdpSpec, UiEvent, Update, WindowAction, project_name,
};
use naive_ui::TextFormat;

mod bridge;
pub use bridge::OutboundPlugin;
mod submission;

#[derive(Default)]
struct ProcessCallbacks {
    binary: bool,
    stdout: Option<Function>,
    stderr: Option<Function>,
    exit: Option<Function>,
}

/// Shorter than the timeout of the MCP server, so that the agent gets a reason.
const TOOL_DEADLINE: Duration = Duration::from_secs(48);

struct ToolReader {
    run: naive_client::RunId,
    deadline: Instant,
    reply: Box<dyn FnOnce(Result<serde_json::Value, String>)>,
}

impl ToolReader {
    fn expired(&self, app: &App) -> bool {
        crate::agent::tool_run(app, self.run.session) != Some(self.run)
            || Instant::now() >= self.deadline
    }
}

struct ToolWait {
    due: Instant,
    done: Function,
    tool: ToolReader,
}

struct HistoryLoad {
    tool: Option<ToolReader>,
    session: SessionId,
    done: Function,
    /// For pagination, only a new history page counts as progress.
    older_revision: Option<u64>,
}

#[derive(Default)]
struct Render(Vec<(Function, Value, Value)>);

pub(crate) fn rendering<T>(lua: &Lua, draw: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
    if lua.app_data_ref::<Render>().is_some() {
        return draw();
    }
    lua.set_app_data(Render::default());
    let result = draw();
    let requests = lua
        .remove_app_data::<Render>()
        .ok_or_else(|| mlua::Error::runtime("missing render state"))?;
    let output = result?;
    for (publish, key, value) in requests.0 {
        publish.call::<()>((key, value))?;
    }
    Ok(output)
}

fn outside_render(lua: &Lua, operation: &str) -> mlua::Result<()> {
    if lua.app_data_ref::<Render>().is_some() {
        return Err(mlua::Error::runtime(format!(
            "{operation} is unavailable during render. Use an action or a data loader"
        )));
    }
    Ok(())
}

struct Timer {
    due: Instant,
    callback: Function,
    keep_alive: bool,
}

pub struct Runtime {
    role: Role,
    bridge: Option<bridge::Bridge>,
    pub(crate) modal: std::rc::Rc<crate::modal::Grammar>,
    pub(crate) expressions: std::rc::Rc<crate::expression::Expressions>,
    pub(crate) started: Instant,
    pub(crate) theme: std::rc::Rc<std::cell::RefCell<std::rc::Rc<naive_ui::Theme>>>,
    pub(crate) lua: Lua,
    pub(crate) scene: Scene,
    /// Private host state shared with the Lua runtime.
    pub(crate) lent: Table,
    run: Function,
    session_event: Function,
    hooks: Table,
    /// Only a client chooses projects and agents.
    pickers: Option<Table>,
    checkouts: Table,
    callbacks: HashMap<usize, Function>,
    next_callback: usize,
    pub(crate) float: Option<FloatSpec>,
    pub(crate) passive_targets: Vec<Vec<crate::float::Target>>,
    /// Pixels per cell of the terminal in use.
    pub(crate) cell: Option<(u16, u16)>,
    pub(crate) had_pending_graphics: bool,
    discovery: Option<Function>,
    discoveries: HashMap<u64, Function>,
    lookups: HashMap<naive_client::Uuid, (Function, Option<ToolReader>)>,
    syncing: HashMap<SessionId, Function>,
    backfill: Option<Function>,
    /// Creation callbacks for conversations waiting for their directory.
    launching: HashMap<u64, Function>,
    moving: HashMap<u64, Function>,
    processes: HashMap<u64, ProcessCallbacks>,
    requested: Vec<ProcessRequest>,
    sockets: Vec<NetRequest>,
    clipboard: Option<String>,
    /// Requests from callbacks that ran after an update with its own effect.
    deferred: VecDeque<Effect>,
    /// Callbacks waiting for a conversation to load.
    loads: Vec<HistoryLoad>,
    /// Children requested by tools, created during the next update.
    children: VecDeque<(Table, ToolReader)>,
    waits: Vec<ToolWait>,
    submissions: Vec<submission::Pending>,
    local_completions: VecDeque<naive_client::AgentEvent>,
}

/// Install the same bundled modules for the UI and standalone Lua clients.
pub fn install_modules(lua: &Lua) -> mlua::Result<()> {
    #[cfg(feature = "live-lua")]
    lua.load(include_str!("live.lua"))
        .call::<()>(concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/lua"))?;
    #[cfg(not(feature = "live-lua"))]
    {
        let preload: Table = lua.globals().get::<Table>("package")?.get("preload")?;
        for (name, source) in include!(concat!(env!("OUT_DIR"), "/modules.rs")) {
            preload.set(name, lua.load(source).set_name(name).into_function()?)?;
        }
        const OPTIONAL: &[(&str, &str)] =
            &include!(concat!(env!("OUT_DIR"), "/optional_modules.rs"));
        for &(name, source) in OPTIONAL {
            preload.set(
                name,
                lua.create_function(move |lua, args: mlua::MultiValue| {
                    lua.load(source)
                        .set_name(name)
                        .call::<mlua::MultiValue>(args)
                })?,
            )?;
        }
    }
    Ok(())
}

fn optional_index(lua: &Lua) -> mlua::Result<Table> {
    #[cfg(feature = "live-lua")]
    let entries = crate::optional::entries(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime"
    )))?;
    #[cfg(not(feature = "live-lua"))]
    let entries = {
        const INDEX: &[(&str, (&str, &str))] = &include!(concat!(env!("OUT_DIR"), "/optional.rs"));
        INDEX.iter().copied()
    };
    let index = lua.create_table()?;
    for (name, (line, readme)) in entries {
        let entry = lua.create_table()?;
        entry.set("line", line)?;
        entry.set("readme", readme)?;
        index.set(name, entry)?;
    }
    Ok(index)
}

/// Changes applied to the local session projection outside Runtime::update.
pub enum SessionEvent<'a> {
    Create,
    Enter,
    Start {
        turn: naive_client::Uuid,
        untitled: bool,
    },
    Finish {
        turn: naive_client::Uuid,
        result: LastResult,
    },
    Synced,
    Request(String),
    Signal(&'a serde_json::Value),
    Background,
    Directory(&'a str),
    BackendChanged(&'a str),
    Moved {
        from: &'a std::path::Path,
        from_root: &'a std::path::Path,
        followed: bool,
    },
}

fn turn_event(app: &App, msg: &Msg) -> Option<(SessionId, SessionEvent<'static>)> {
    use naive_client::{AgentEvent, Change};
    let Msg::Agent(AgentEvent::Turn { run, change, .. }) = msg else {
        return None;
    };
    let index = run.session.index();
    let active = || {
        let session = app.sessions().get(index)?;
        let run = session.local_run(*run);
        session.active_turn().filter(|turn| turn.id == run)
    };
    match change {
        Change::Finished(outcome) => {
            let event = SessionEvent::Finish {
                turn: active()?.uuid,
                result: outcome.into(),
            };
            Some((run.session, event))
        }
        Change::Started(_) => {
            let turn = active()?;
            if turn.status != naive_client::Status::Sending {
                return None;
            }
            let turn = turn.uuid;
            let session = &app.sessions()[index];
            let untitled = session.conversation.is_none() && session.title.is_none();
            Some((run.session, SessionEvent::Start { turn, untitled }))
        }
        Change::Requested(request) => {
            if active()?.requests.iter().any(|r| r.id == request.id) {
                return None;
            }
            Some((run.session, SessionEvent::Request(request.id.clone())))
        }
        _ => None,
    }
}

impl Runtime {
    /// Load both sides of the workspace in one Lua state.
    pub fn load(lua: Lua) -> mlua::Result<Self> {
        Self::load_as(lua, Role::Combined)
    }

    /// Load the bundled modules of one side. The rest of the API either ignores
    /// what the other side registers or says where the call belongs.
    pub fn load_as(lua: Lua, role: Role) -> mlua::Result<Self> {
        Self::load_scoped(lua, role, false)
    }
    pub(crate) fn load_scoped(lua: Lua, role: Role, remote: bool) -> mlua::Result<Self> {
        install_modules(&lua)?;
        let api: Table = lua.globals().get("naive")?;
        api.set("role", role.name())?;
        api.set("remote_host", remote)?;
        let modal = crate::modal::install(&lua, &api)?;
        api.set(
            "executable",
            std::env::current_exe()
                .ok()
                .and_then(|p| p.into_os_string().into_string().ok()),
        )?;
        api.set("keeps_agents", false)?;
        let strings = lua.create_table()?;
        strings.set(
            "lower",
            lua.create_function(|_, text: mlua::BorrowedStr| {
                if text.is_ascii() && !text.bytes().any(|b| b.is_ascii_uppercase()) {
                    return Ok(text.to_string());
                }
                Ok(text.to_lowercase())
            })?,
        )?;
        strings.set(
            "width",
            lua.create_function(|_, text: mlua::BorrowedStr| {
                Ok(unicode_width::UnicodeWidthStr::width(&*text))
            })?,
        )?;
        strings.set(
            "truncate",
            lua.create_function(
                |_, (text, width, from): (mlua::BorrowedStr, usize, Option<mlua::BorrowedStr>)| {
                    Ok(truncate(&text, width, from.as_deref() == Some("start")))
                },
            )?,
        )?;
        api.set("str", strings)?;
        api.set("json", naive_backend::json_api(&lua)?)?;
        api.set("fs", naive_backend::fs_api(&lua)?)?;
        api.set("runtimepath", naive_backend::runtimepath::api(&lua)?)?;
        api.set(
            "traceback",
            lua.create_function(|lua, message: String| lua.traceback(Some(&message), 1))?,
        )?;
        lua.set_app_data(Vec::<Timer>::new());
        api.set(
            "defer",
            lua.create_function(
                |lua, (ms, callback, keep_alive): (u32, Function, Option<bool>)| {
                    outside_render(lua, "naive.defer")?;
                    let due = Instant::now() + Duration::from_millis(ms.into());
                    let mut timers = lua.app_data_mut::<Vec<Timer>>().unwrap();
                    timers.retain(|t| t.callback != callback);
                    let index = timers.partition_point(|t| t.due > due);
                    timers.insert(
                        index,
                        Timer {
                            due,
                            callback,
                            keep_alive: keep_alive.unwrap_or(false),
                        },
                    );
                    Ok(())
                },
            )?,
        )?;
        api.set(
            "cancel_timer",
            lua.create_function(|lua, callback: Function| {
                outside_render(lua, "naive.cancel_timer")?;
                lua.app_data_mut::<Vec<Timer>>()
                    .unwrap()
                    .retain(|t| t.callback != callback);
                Ok(())
            })?,
        )?;
        let ui = lua.create_table()?;
        ui.set(
            "cells",
            lua.create_function(|_, (value, available): (f64, u16)| {
                Ok(crate::workspace::extent(value)?.resolve(available))
            })?,
        )?;
        ui.set(
            "panel",
            lua.create_function(|lua, spec: Table| {
                let title = spec.get::<String>("title")?;
                if title.trim().is_empty() || title.chars().any(char::is_control) {
                    return Err(mlua::Error::runtime(
                        "Panel titles must be nonempty single lines",
                    ));
                }
                let text = spec.get::<String>("text")?;
                let mut panels = lua
                    .app_data_mut::<Panels>()
                    .ok_or_else(|| mlua::Error::runtime("Panel registration unavailable"))?;
                Ok(panels.add_text(title, text).get())
            })?,
        )?;
        ui.set(
            "ansi",
            lua.create_function(|lua, (text, width): (mlua::BorrowedStr, Option<usize>)| {
                let width = width.unwrap_or(usize::MAX).max(1);
                let parsed = naive_ui::ansi_rows(&text, width);
                let rows: Vec<_> = parsed.iter().map(|(_, row)| row).collect();
                let out = crate::workspace::project_rows(lua, &rows, None)?;
                for (i, (line, _)) in parsed.iter().enumerate() {
                    if let Ok(entry) = out.raw_get::<Table>(i + 1) {
                        entry.raw_set("line", *line)?;
                    }
                }
                Ok(out)
            })?,
        )?;
        ui.set(
            "html",
            lua.create_function(
                |lua, (html, width, opts): (String, Option<usize>, Option<Table>)| {
                    let logical = opts.is_some_and(|opts| opts.get("logical").unwrap_or(false));
                    let (lines, images) = if logical {
                        use unicode_segmentation::UnicodeSegmentation;
                        use unicode_width::UnicodeWidthStr;
                        let html = naive_ui::html_lines(&html);
                        let lines = crate::workspace::project_rows(lua, &html.rows, None)?;
                        for (&index, urls) in &html.images {
                            let row = &html.rows[index];
                            let labels = lua.create_table()?;
                            let mut column = 0;
                            let mut glyphs = row.text.graphemes(true);
                            let mut next = 0;
                            for action in &row.actions {
                                if urls.get(next).is_none_or(|url| url != &*action.value) {
                                    continue;
                                }
                                let mut label = String::new();
                                while column < action.range.end {
                                    let Some(g) = glyphs.next() else { break };
                                    if column >= action.range.start {
                                        label.push_str(g);
                                    }
                                    column += g.width();
                                }
                                labels.raw_push(label)?;
                                next += 1;
                            }
                            lines
                                .raw_get::<Table>(index + 1)?
                                .set("image_alts", labels)?;
                        }
                        (lines, html.images)
                    } else {
                        let width =
                            width.ok_or_else(|| mlua::Error::runtime("expected HTML width"))?;
                        let html = naive_ui::html_rows(&html, width);
                        (
                            crate::workspace::html_lines(lua, html.rows, width)?,
                            html.images,
                        )
                    };
                    for (index, images) in images {
                        lines.raw_get::<Table>(index + 1)?.set("images", images)?;
                    }
                    Ok(lines)
                },
            )?,
        )?;
        ui.set("image_rows", lua.create_function(image_rows)?)?;
        let diff = lua.create_table()?;
        diff.set(
            "parse",
            lua.create_function(|lua, text: String| {
                let lines = lua.create_table()?;
                for source in naive_ui::parse_diff(&text) {
                    let line = lua.create_table()?;
                    line.set("kind", source.kind)?;
                    line.set("text", source.text)?;
                    line.set("path", source.path)?;
                    line.set("old_line", source.old_line)?;
                    line.set("new_line", source.new_line)?;
                    lines.raw_push(line)?;
                }
                Ok(lines)
            })?,
        )?;
        api.set("diff", diff)?;
        let syntax = lua.create_table()?;
        syntax.set(
            "highlight",
            lua.create_function(
                |lua, (text, language, width): (String, String, Option<usize>)| {
                    let width = width.unwrap_or(usize::MAX);
                    let highlighted = naive_ui::highlight_rows(&text, &language, width);
                    let rows: Vec<_> = highlighted.iter().map(|(_, row)| row).collect();
                    let out = styled_rows(lua, &rows, width)?;
                    for (i, (line, _)) in highlighted.iter().enumerate() {
                        if let Ok(entry) = out.raw_get::<Table>(i + 1) {
                            entry.raw_set("line", *line)?;
                        }
                    }
                    Ok(out)
                },
            )?,
        )?;
        api.set("syntax", syntax)?;
        api.set("fuzzy", crate::fuzzy::api(&lua)?)?;
        type MarkdownArgs = (
            mlua::BorrowedStr,
            Option<usize>,
            Option<usize>,
            Option<bool>,
            Option<Vec<Table>>,
        );
        let markdown = lua.create_table()?;
        markdown.set(
            "layout",
            lua.create_function(|lua, (text, width, tail, logical, actions): MarkdownArgs| {
                if logical.unwrap_or(false) {
                    let actions =
                        crate::document::stream::read_actions(actions, 0)?.unwrap_or_default();
                    let lines = TextFormat::markdown_lines_with_actions(&text, &actions);
                    let start = lines.len().saturating_sub(tail.unwrap_or(usize::MAX));
                    crate::workspace::project_rows(lua, &lines[start..], None)
                } else {
                    let width =
                        width.ok_or_else(|| mlua::Error::runtime("expected a Markdown width"))?;
                    let rows = TextFormat::markdown_tail(&text, width, tail);
                    styled_rows(lua, &rows, width)
                }
            })?,
        )?;
        markdown.set("links", lua.create_function(naive_backend::markdown_links)?)?;
        api.set("markdown", markdown)?;
        ui.set(
            "pane_bounds",
            lua.create_function(|lua, key: Option<String>| {
                let Some(state) = lua.app_data_ref::<FrameState>() else {
                    return Ok(None);
                };
                let entry = match key.as_deref() {
                    Some(key) => state
                        .panes
                        .iter()
                        .find(|entry| entry.key.as_deref() == Some(key)),
                    None => state.panes.iter().find(|entry| entry.focused),
                };
                let Some(entry) = entry else {
                    return Ok(None);
                };
                let bounds = lua.create_table_with_capacity(0, 8)?;
                if let Some(key) = entry.key.as_deref() {
                    bounds.raw_set("key", key)?;
                }
                bounds.raw_set("x", entry.bounds.x)?;
                bounds.raw_set("y", entry.bounds.y)?;
                bounds.raw_set("width", entry.bounds.width)?;
                bounds.raw_set("height", entry.bounds.height)?;
                bounds.raw_set("focused", entry.focused)?;
                bounds.raw_set("margin_top", entry.margin_top)?;
                bounds.raw_set("inset", entry.inset)?;
                Ok(Some(bounds))
            })?,
        )?;
        ui.set(
            "draft_cursor",
            lua.create_function(|lua, ()| {
                let Some(state) = lua.app_data_ref::<FrameState>() else {
                    return Ok(None);
                };
                Ok(match state.draft_cursor {
                    naive_ui::DraftCursor::At(at) => Some(at),
                    naive_ui::DraftCursor::Inactive | naive_ui::DraftCursor::Selecting(_) => None,
                })
            })?,
        )?;
        ui.set(
            "cursor",
            lua.create_function(|lua, key: Option<String>| {
                let Some(panels) = lua.app_data_ref::<Panels>() else {
                    return Ok(None);
                };
                let id = match key {
                    Some(key) => panels.list_id(&key),
                    None => Some(panels.focused()),
                };
                let Some(panel) = id.and_then(|id| panels.get(id)) else {
                    return Ok(None);
                };
                let Some(list) = &panel.list else {
                    return Ok(None);
                };
                let item = lua.create_table()?;
                item.set("list", panel.key.as_deref())?;
                for (name, id) in [("id", &list.cursor), ("anchor", &list.anchor)] {
                    match id {
                        Some(ItemId::Integer(id)) => item.set(name, *id)?,
                        Some(ItemId::Text(id)) => item.set(name, id.as_str())?,
                        None => {}
                    }
                }
                Ok(Some(item))
            })?,
        )?;
        api.set("ui", ui)?;
        let terminals = lua.create_table()?;
        terminals.set(
            "list",
            lua.create_function(|lua, ()| match lua.app_data_ref::<Terminals>() {
                Some(terminals) => crate::workspace::terminal_list(lua, &terminals.live),
                None => lua.create_table(),
            })?,
        )?;
        terminals.set(
            "current",
            lua.create_function(|lua, ()| {
                let Some(terminals) = lua.app_data_ref::<Terminals>() else {
                    return Ok(None);
                };
                let live = terminals.focused.map(|i| &terminals.live[i]);
                live.map(|live| crate::workspace::terminal_item(lua, live))
                    .transpose()
            })?,
        )?;
        api.set("terminals", terminals)?;
        api.set(
            "mode",
            lua.create_function(|lua, ()| {
                use naive_client::modal::Shape;
                use naive_ui::EffectiveMode::*;
                Ok(
                    match lua.app_data_ref::<FrameState>().map_or(Normal, |s| s.mode) {
                        Normal => "normal",
                        Insert => "insert",
                        Terminal => "terminal",
                        Replace => "replace",
                        Visual(Shape::Character) => "visual",
                        Visual(Shape::Line) => "visual_line",
                        Visual(Shape::Block) => "visual_block",
                    },
                )
            })?,
        )?;
        api.set(
            "notice",
            lua.create_function(|lua, ()| {
                lua.app_data_ref::<FrameState>()
                    .and_then(|s| s.notice.as_deref().map(|n| lua.create_string(n)))
                    .transpose()
            })?,
        )?;
        let panels = lua.create_table()?;
        panels.set(
            "current",
            lua.create_function(|lua, ()| {
                let Some(state) = lua.app_data_ref::<FrameState>() else {
                    return Ok(None);
                };
                let panel = lua.create_table()?;
                panel.set("title", state.title.as_str())?;
                panel.set("terminal_id", state.terminal)?;
                Ok(Some(panel))
            })?,
        )?;
        panels.set(
            "neighbor",
            lua.create_function(|lua, name: String| {
                let index = direction(&name)? as usize;
                let neighbors = lua
                    .app_data_ref::<Neighbors>()
                    .ok_or_else(|| mlua::Error::runtime("call from an action callback"))?;
                Ok(neighbors.0[index])
            })?,
        )?;
        api.set("panels", panels)?;
        for namespace in ["projects", "windows", "requests", "sessions"] {
            api.set(namespace, lua.create_table()?)?;
        }
        let lent = lua.create_table()?;
        lent.set(
            "outside_render",
            lua.create_function(|lua, name: String| outside_render(lua, &name))?,
        )?;
        lent.set(
            "load",
            lua.create_function(|lua, (publish, key, value): (Function, Value, Value)| {
                if let Some(mut render) = lua.app_data_mut::<Render>() {
                    render.0.push((publish, key, value));
                    return Ok(());
                }
                publish.call::<()>((key, value))
            })?,
        )?;
        lent.set("optional", optional_index(&lua)?)?;
        lent.set(
            "image_cached",
            lua.create_function(|_, key: mlua::LuaString| {
                Ok(naive_backend::image_cached(&key.to_str()?))
            })?,
        )?;
        lent.set(
            "decode_image",
            lua.create_function(naive_backend::decode_image)?,
        )?;
        lent.set(
            "original_image",
            lua.create_function(naive_backend::original_image)?,
        )?;
        lent.set(
            "image_resolution",
            lua.create_function(|_, thumbnail: Table| {
                let graphic = crate::workspace::thumbnail_graphic(&thumbnail)?;
                Ok(graphic.map(|g| (g.width, g.height)).unzip())
            })?,
        )?;
        Resource::initialize(&lua)?;
        let mut next_resource = 0u64;
        lent.set(
            "new_resource",
            lua.create_function_mut(
                move |lua, (uri, scope): (Option<String>, Option<mlua::AnyUserData>)| {
                    next_resource += 1;
                    Resource::allocate(lua, next_resource, uri, scope)
                },
            )?,
        )?;
        lent.set("draft_keys", modal.draft_keys())?;
        modal.lent.replace(Some(lent.clone()));
        crate::document::install(&lua, &lent, modal.clone())?;
        lent.set("file_index", lua.create_function(crate::files::index)?)?;
        let (run, session_event, hooks) = lua
            .load(include_str!("runtime.lua"))
            .set_name("naive.runtime")
            .call(&lent)?;
        lua.set_named_registry_value(
            "naive.option_snapshot",
            lent.get::<Function>("option_snapshot")?,
        )?;
        lua.set_named_registry_value(
            "naive.session_status",
            lent.get::<Function>("session_status")?,
        )?;
        api.get::<Table>("projects")?.set(
            "current",
            lua.create_function(|lua, ()| {
                Ok(lua.app_data_ref::<PathBuf>().map(|path| path.clone()))
            })?,
        )?;
        lua.load("require('naive.roles').install()").exec()?;
        if role.has_client() {
            lua.load("require('naive.markdown')").exec()?;
            api.set(
                "transcript",
                lua.load("return require('naive.transcript')")
                    .eval::<Table>()?,
            )?;
        }
        let checkouts = lua.load("return require('naive.checkouts')").eval()?;
        let pickers = role
            .has_client()
            .then(|| lua.load("return require('naive.pickers')").eval())
            .transpose()?;
        if role.has_daemon() {
            lua.load("require('naive.defaults.instructions')").exec()?;
            lua.load("require('naive.defaults.tools')").exec()?;
        }
        if role.has_client() {
            lua.load("require('naive.defaults.commands')").exec()?;
            lua.load("require('naive.defaults.keymaps')").exec()?;
            lua.load("require('naive.defaults').setup()").exec()?;
        } else {
            lua.load("require('naive.defaults.daemon')").exec()?;
        }
        let expressions = crate::expression::Expressions::new(lua.clone(), lent.clone());
        Ok(Self {
            role,
            bridge: None,
            modal,
            expressions: expressions.into(),
            started: Instant::now(),
            scene: Scene::default(),
            theme: Default::default(),
            lua,
            lent,
            run,
            session_event,
            hooks,
            pickers,
            checkouts,
            callbacks: HashMap::new(),
            next_callback: 0,
            float: None,
            passive_targets: Vec::new(),
            cell: None,
            had_pending_graphics: false,
            discovery: None,
            discoveries: HashMap::new(),
            lookups: HashMap::new(),
            syncing: HashMap::new(),
            backfill: None,
            launching: HashMap::new(),
            moving: HashMap::new(),
            processes: HashMap::new(),
            sockets: Vec::new(),
            requested: vec![],
            clipboard: None,
            deferred: VecDeque::new(),
            children: VecDeque::new(),
            waits: vec![],
            loads: vec![],
            submissions: vec![],
            local_completions: VecDeque::new(),
        })
    }

    pub fn role(&self) -> Role {
        self.role
    }

    fn picker(&self, name: &str) -> mlua::Result<Function> {
        self.pickers
            .as_ref()
            .ok_or_else(|| mlua::Error::runtime("Pickers are only available in a client"))?
            .get(name)
    }

    pub fn storage_ready(&self) -> mlua::Result<()> {
        let api: Table = self.lua.globals().get("naive")?;
        api.get::<Function>("_route")?.call("storage.ready")
    }

    pub fn workspace_start(&self, socket: &std::path::Path) -> mlua::Result<()> {
        let api: Table = self.lua.globals().get("naive")?;
        api.set("socket", socket.to_str())?;
        api.get::<Function>("_route")?.call("workspace.start")
    }
    /// Agents run in another process, so `naive.restart` leaves them working.
    pub fn keep_agents(&self) -> mlua::Result<()> {
        let api: Table = self.lua.globals().get("naive")?;
        api.set("keeps_agents", true)
    }

    /// Bundled UI modules that a file in the runtimepath replaces.
    pub fn replacements(
        &self,
    ) -> mlua::Result<std::collections::BTreeMap<String, naive_backend::runtimepath::Replacement>>
    {
        naive_backend::runtimepath::replacements(&self.lua)
    }

    pub fn restarted(&self, data: String) -> mlua::Result<()> {
        if let Some(handler) = self.hooks.get::<Option<Function>>("restart")? {
            let api: Table = self.lua.globals().get("naive")?;
            api.get::<Function>("defer")?
                .call::<()>((0, handler.bind(data)?, true))?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn expire_next_timer(&self) {
        if let Some(timer) = self.lua.app_data_mut::<Vec<Timer>>().unwrap().last_mut() {
            timer.due = timer.due.min(Instant::now());
        }
    }

    pub fn next_timer(&self) -> Option<Instant> {
        if !self.deferred.is_empty() || self.submissions.iter().any(submission::Pending::ready) {
            return Some(Instant::now());
        }
        let timers = self.lua.app_data_ref::<Vec<Timer>>().unwrap();
        let waits = self.waits.iter().map(|wait| wait.due);
        timers.last().map(|t| t.due).into_iter().chain(waits).min()
    }

    pub fn keep_alive(&self) -> bool {
        self.lua
            .app_data_ref::<Vec<Timer>>()
            .unwrap()
            .iter()
            .any(|t| t.keep_alive)
    }

    /// Processes to start or stop after an update.
    pub fn process_requests(&mut self) -> Vec<ProcessRequest> {
        std::mem::take(&mut self.requested)
    }

    /// Sockets to open, use or close after an update.
    pub fn net_requests(&mut self) -> Vec<NetRequest> {
        std::mem::take(&mut self.sockets)
    }

    /// Text that an action wants in the user's clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    /// Validate the whole batch before replacing the live bindings and hints.
    pub(crate) fn apply_keymaps(&mut self, map: &mut Keymap, edits: Table) -> mlua::Result<()> {
        if !self.role.has_client() {
            return Ok(());
        }
        let mut updated = map.clone();
        let mut added = HashMap::new();
        let projects = self.picker("projects")?;
        let new_session = self.picker("new_session")?;
        for edit in edits.sequence_values::<Table>() {
            let edit = edit?;
            let keys = edit.get::<String>(1)?;
            let mode = edit.get::<String>("mode")?;
            if matches!(mode.as_str(), "x" | "o")
                || edit.get::<bool>("motion")? && edit.get::<bool>("default")?
            {
                continue;
            }
            let action = match edit.get::<Value>(2)? {
                Value::Function(_)
                    if mode == "n"
                        && (edit.get::<bool>("expr")? || edit.get::<bool>("motion")?) =>
                {
                    None
                }
                Value::Function(callback) if edit.get::<bool>("expr")? => {
                    let id = self.next_callback + added.len();
                    added.insert(id, callback);
                    Some(Binding::Expression(id))
                }
                Value::Function(callback) => {
                    let binding = if callback == projects {
                        Binding::Pick
                    } else if callback == new_session {
                        Binding::NewSession
                    } else {
                        let id = self.next_callback + added.len();
                        added.insert(id, callback);
                        Binding::Callback(id)
                    };
                    Some(binding)
                }
                Value::String(_) if mode == "i" => {
                    updated
                        .set_insert(&keys, Some(InsertAction::Escape))
                        .map_err(mlua::Error::runtime)?;
                    continue;
                }
                Value::String(command) => {
                    let rhs = command.to_str()?;
                    if mode == "t" && !rhs.starts_with("<Cmd>") {
                        Some(Binding::named(&rhs).map_err(mlua::Error::runtime)?)
                    } else if let Some(name) = rhs
                        .strip_prefix("<Cmd>")
                        .and_then(|s| s.strip_suffix("<CR>"))
                    {
                        if let Ok(binding) = Binding::named(name) {
                            Some(binding)
                        } else {
                            let id = self.next_callback + added.len();
                            added.insert(
                                id,
                                self.lent
                                    .get::<Function>("run_command")?
                                    .bind(name.to_string())?,
                            );
                            Some(Binding::Callback(id))
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            };
            match mode.as_str() {
                "i" => updated.set_insert(&keys, action.map(InsertAction::Run)),
                "t" => updated.set_terminal(&keys, action),
                _ => updated.set_layer(
                    &keys,
                    action,
                    edit.get("default")?,
                    edit.get(3)?,
                    edit.get("repeat_ms")?,
                ),
            }
            .map_err(mlua::Error::runtime)?;
        }

        let mut callbacks = HashMap::new();
        for id in updated.callback_ids() {
            let function = self
                .callbacks
                .get(&id)
                .or_else(|| added.get(&id))
                .ok_or_else(|| mlua::Error::runtime("Unknown callback"))?;
            callbacks.insert(id, function.clone());
        }
        let hints = self.lua.create_table()?;
        for (binding, hint) in updated.hints() {
            let function = match binding {
                Binding::NewSession => &new_session,
                Binding::Pick => &projects,
                Binding::Callback(id) => &callbacks[&id],
                _ => continue,
            };
            hints.set(function, hint)?;
        }
        for (name, hint) in updated.command_hints() {
            hints.set(name, hint)?;
        }
        self.modal.apply_maps(edits, updated.leader())?;
        self.lent.set("hints", hints)?;
        self.next_callback += added.len();
        self.expressions.replace(
            updated
                .expression_ids()
                .map(|id| (id, callbacks[&id].clone())),
        );
        self.callbacks = callbacks;
        *map = updated;
        Ok(())
    }

    pub fn try_zoom(&mut self, app: &mut App) -> Result<(), &'static str> {
        let zoom = self
            .hooks
            .get::<Function>("zoom")
            .map_err(|_| "Zoom unavailable")?;
        let pending = self
            .invoke(app, zoom, false, ())
            .map_err(|_| "Cannot zoom window")?;
        self.apply(app, pending).map_err(|_| "Cannot zoom window")?;
        self.scene.refresh();
        Ok(())
    }

    pub fn try_window_action(
        &mut self,
        app: &mut App,
        action: WindowAction,
    ) -> Result<(), &'static str> {
        app.window_action(action)?;
        self.scene
            .invalidate(app, &Msg::Command(Command::Window(action)));
        Ok(())
    }

    pub fn bind_hooks(&self, app: &mut App) {
        app.keymap.modal.get_or_insert_with(|| self.modal.clone());
        app.keymap
            .expressions
            .get_or_insert_with(|| self.expressions.clone());
        if app.listener.is_some() {
            return;
        }
        let lua = self.lua.clone();
        let hooks = self.hooks.clone();
        app.on_enter = Some(Box::new(move |session| {
            session_start(&lua, &hooks, session).map_err(|err| format!("Lua · {err}"))
        }));
        let hooks = self.hooks.clone();
        app.handles_split = Some(Box::new(move |key, candidate| {
            hooks
                .get::<Function>("handles_split")
                .and_then(|handler| handler.call((key, candidate)))
                .unwrap_or(false)
        }));
        let hooks = self.hooks.clone();
        app.listener = Some(Box::new(move |event| {
            use naive_client::Event::*;
            let id = |session: Option<SessionId>| session.map_or(0, |s| s.index() + 1);
            let hook = |name| hooks.get::<Function>(name);
            match event {
                WindowOpened {
                    session,
                    key,
                    startup,
                    split,
                } => hook("open").and_then(|f| {
                    let (target, direction) = split
                        .map(|(key, right)| (Some(key), Some(if right { "right" } else { "down" })))
                        .unwrap_or_default();
                    f.call::<()>((id(session), key, startup, target, direction))
                }),
                WindowClosed(key) => hook("close").and_then(|f| f.call(key)),
                TerminalToggle(session) => hook("toggle").and_then(|f| f.call(id(session))),
                SessionClosed(session) => {
                    return hook("delete")
                        .and_then(|f| f.call::<Option<Vec<String>>>(id(Some(session))))
                        .map(Option::unwrap_or_default)
                        .map_err(|err| format!("Lua · {err}"));
                }
            }
            .map(|()| Vec::new())
            .map_err(|err| format!("Lua · {err}"))
        }));
    }

    /// Run a one-shot UI action through the same update as a mapped key.
    /// The caller and the client can have separate Lua states.
    pub fn run_action(
        &mut self,
        app: &mut App,
        module: &str,
        method: &str,
        argument: &str,
    ) -> mlua::Result<(Update, String)> {
        let (update, output) = self.start_action(app, module, method, argument)?;
        let value = output.get::<Option<String>>("value")?.ok_or_else(|| {
            mlua::Error::runtime(
                app.notice()
                    .unwrap_or("Expected a string from UI action")
                    .to_owned(),
            )
        })?;
        Ok((update, value))
    }

    pub fn start_action(
        &mut self,
        app: &mut App,
        module: &str,
        method: &str,
        argument: &str,
    ) -> mlua::Result<(Update, Table)> {
        let output = self.lua.create_table()?;
        let action = self
            .lua
            .load(
                r#"
                local module, method, arg, out = ...
                return function() out.value = require(module)[method](arg) end
                "#,
            )
            .call((module, method, argument, &output))?;
        let id = self.next_callback;
        self.next_callback += 1;
        self.callbacks.insert(id, action);
        let update = self.update(app, Msg::Command(Command::Callback(id)));
        self.callbacks.remove(&id);
        Ok((update, output))
    }

    /// Emit once after resolving a daemon UUID to a local session. Updates
    /// handled by Runtime::update already emit their own events.
    pub fn emit_session(&self, app: &mut App, id: SessionId, event: SessionEvent<'_>) {
        if let Err(error) = self.dispatch_session(app, id, event) {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn dispatch_session(
        &self,
        app: &App,
        id: SessionId,
        event: SessionEvent<'_>,
    ) -> mlua::Result<()> {
        let session = app
            .sessions()
            .get(id.index())
            .ok_or_else(|| mlua::Error::runtime("unknown session"))?;
        let item = crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
        let emit = &self.session_event;
        match event {
            SessionEvent::Create => emit.call(("session.create", item)),
            SessionEvent::Enter => emit.call(("session.enter", item)),
            SessionEvent::Start { turn, untitled } => {
                emit.call(("session.start", item, untitled, turn.to_string()))
            }
            SessionEvent::Synced => emit.call(("session.synced", item)),
            SessionEvent::Finish { turn, result } => {
                let outcome = match result {
                    LastResult::Completed => "completed",
                    LastResult::Interrupted => "interrupted",
                    LastResult::Failed => "failed",
                };
                emit.call(("session.finish", item, outcome, turn.to_string()))
            }
            SessionEvent::Request(request) => emit.call(("session.request", item, request)),
            SessionEvent::Signal(data) => {
                emit.call(("session.signal", item, self.lua.to_value(data)?))
            }
            SessionEvent::Background => emit.call(("session.background", item)),
            SessionEvent::Directory(path) => emit.call(("session.directory", item, path)),
            SessionEvent::BackendChanged(from) => {
                emit.call(("session.backend_changed", item, from))
            }
            SessionEvent::Moved {
                from,
                from_root,
                followed,
            } => emit.call(("session.moved", item, from, followed, from_root)),
        }
    }

    fn emit_terminal(&self, app: &App, event: &TerminalEvent) -> mlua::Result<()> {
        let live = app
            .terminals()
            .iter()
            .find(|t| t.resource == event.terminal);
        let Some(live) = live else {
            return Ok(());
        };
        let terminal = crate::workspace::terminal_item(&self.lua, live)?;
        terminal.set("visible", event.visible)?;
        terminal.set("focused", event.focused)?;
        let table = self.lua.create_table()?;
        table.set("terminal", terminal)?;
        let name = match &event.alert {
            TerminalAlert::Bell => "terminal.bell",
            TerminalAlert::Notification { title, body } => {
                table.set("title", title.as_str())?;
                table.set("body", body.as_str())?;
                "terminal.notification"
            }
        };
        let api: Table = self.lua.globals().get("naive")?;
        api.get::<Function>("_route")?.call((name, table))
    }

    pub fn projection_changed(&mut self) {
        self.scene.refresh();
    }
    pub fn enqueue(&mut self, effect: Effect) {
        if effect != Effect::None {
            self.deferred.push_back(effect);
        }
    }
    fn candidates(&self, app: &App, rows: &[(naive_client::Uuid, String)]) -> mlua::Result<Table> {
        let list = self.lua.create_table()?;
        let providers: HashMap<_, _> = rows.iter().map(|(uuid, p)| (*uuid, p)).collect();
        for s in app.live_sessions() {
            if s.host.is_none()
                && let Some(provider) = providers.get(&s.uuid)
            {
                let id = s.id;
                let item = self.lua.create_table()?;
                item.raw_set("id", id.index() + 1)?;
                item.raw_set("updated_at", s.updated_at)?;
                item.raw_set("provider", provider.as_str())?;
                item.raw_set("offline", app.history_available(provider).is_err())?;
                list.raw_push(item)?;
            }
        }
        Ok(list)
    }

    fn queue_search(
        &mut self,
        app: &mut App,
        query: naive_client::TurnSearch,
        done: Function,
        tool: Option<ToolReader>,
    ) {
        if app.storage_failed() {
            self.lookup_reply(
                app,
                done,
                tool,
                Err("Local history storage is unavailable".into()),
            );
        } else {
            let token = naive_client::Uuid::now_v7();
            self.lookups.insert(token, (done, tool));
            self.enqueue(Effect::Search(token, query));
        }
    }

    fn queue_relations(
        &mut self,
        app: &mut App,
        request: naive_client::RelationRequest,
        done: Function,
        tool: Option<ToolReader>,
    ) {
        let refusal = if app.storage_failed() {
            Some("Local history storage is unavailable".into())
        } else if mounted(app, &request) {
            Some("Turn relations are only available for local sessions".into())
        } else if let naive_client::RelationRequest::Save(relation) = &request {
            relation.data_json().err()
        } else {
            None
        };
        if let Some(reason) = refusal {
            self.lookup_reply(app, done, tool, Err(reason));
        } else {
            let token = naive_client::Uuid::now_v7();
            self.lookups.insert(token, (done, tool));
            self.enqueue(Effect::Relations(token, request));
        }
    }

    fn relation_list(
        &self,
        app: &App,
        relations: &[naive_client::TurnRelation],
    ) -> mlua::Result<Table> {
        let list = self.lua.create_table()?;
        for relation in relations {
            let row = self.lua.create_table()?;
            for (turn, turn_uuid, session, session_uuid, uuid) in [
                (
                    relation.from_turn,
                    "from_turn_uuid",
                    "from_session",
                    "from_session_uuid",
                    relation.from_session,
                ),
                (
                    relation.to_turn,
                    "to_turn_uuid",
                    "to_session",
                    "to_session_uuid",
                    relation.to_session,
                ),
            ] {
                row.set(turn_uuid, turn.to_string())?;
                row.set(session_uuid, uuid.to_string())?;
                row.set(session, app.session_by_uuid(uuid).map(|id| id.index() + 1))?;
            }
            row.set("kind", relation.kind.as_str())?;
            if let Some(data) = &relation.data {
                row.set("data", self.lua.to_value(data)?)?;
            }
            row.set("created_at", relation.created_at)?;
            list.raw_push(row)?;
        }
        Ok(list)
    }

    fn lookup_reply(
        &mut self,
        app: &mut App,
        done: Function,
        tool: Option<ToolReader>,
        reply: Result<Table, String>,
    ) {
        let Some(tool) = tool else {
            return self.history_reply(app, done, reply);
        };
        if tool.expired(app) {
            return (tool.reply)(Err("The calling turn has ended".into()));
        }
        let args = match reply {
            Ok(page) => (Some(page), None),
            Err(reason) => (None, Some(reason)),
        };
        let pending = self.invoke(app, done, true, args);
        self.continue_tool(app, pending, tool);
    }

    fn search_page(&self, app: &App, page: &naive_client::SearchPage) -> mlua::Result<Table> {
        let reply = self.lua.create_table()?;
        let matches = self.lua.create_table()?;
        for hit in &page.matches {
            let row = self.lua.create_table()?;
            row.set("uuid", hit.uuid.to_string())?;
            row.set(
                "session",
                app.session_by_uuid(hit.uuid).map(|id| id.index() + 1),
            )?;
            row.set("turn_uuid", hit.turn_uuid.to_string())?;
            row.set("seq", hit.seq)?;
            row.set("offset", hit.offset)?;
            row.set("match_in", hit.match_in.as_str())?;
            row.set("snippet", hit.snippet.as_str())?;
            row.set("history_complete", hit.history_complete)?;
            matches.raw_push(row)?;
        }
        reply.set("matches", matches)?;
        reply.set("has_more", page.has_more)?;
        Ok(reply)
    }

    fn history_reply(
        &mut self,
        app: &mut App,
        done: Function,
        result: Result<impl mlua::IntoLua, String>,
    ) {
        let args = match result {
            Ok(value) => (Some(value), None),
            Err(e) => (None, Some(e)),
        };
        match self.call(app, done, args) {
            Ok(effect) => self.enqueue(effect),
            Err(e) => app.notify(format!("Lua · {e}")),
        }
    }

    pub fn update(&mut self, app: &mut App, msg: Msg) -> Update {
        self.bind_hooks(app);
        let background_callback = matches!(
            msg,
            Msg::Timer | Msg::Process(..) | Msg::Net(..) | Msg::Incomplete(_) | Msg::Backfilled(_)
        );
        let revision = self.scene.revision;
        if !background_callback {
            self.scene.invalidate(app, &msg);
        }
        let version = |app: &App| {
            let current = app.current().map(|s| {
                (
                    s.id,
                    s.draft_revision(),
                    s.options_revision,
                    app.anchor(s.id),
                )
            });
            (current, app.organized())
        };
        let previous = version(app);
        let created_from = Some(app.sessions().len());
        if let Msg::Terminal(events) = &msg {
            for event in events {
                if let Err(error) = self.emit_terminal(app, event) {
                    app.notify(format!("Lua · {error}"));
                }
            }
        }
        if let Msg::BackendOptions(name, _) = &msg {
            let emit = || -> mlua::Result<()> {
                let event = self.lua.create_table()?;
                event.set("backend", name.as_str())?;
                let api: Table = self.lua.globals().get("naive")?;
                api.get::<Function>("_route")?
                    .call(("backend.options", event))
            };
            if let Err(error) = emit() {
                app.notify(format!("Lua · {error}"));
            }
        }
        let event = turn_event(app, &msg);
        if let Msg::Agent(naive_client::AgentEvent::Signal { run, data }) = &msg
            && app
                .sessions()
                .get(run.session.index())
                .is_some_and(|s| !s.deleted && s.is_latest_run(*run))
        {
            self.emit_session(app, run.session, SessionEvent::Signal(data));
        }
        let reported = match &msg {
            Msg::Agent(naive_client::AgentEvent::Directory { run, path }) => app
                .sessions()
                .get(run.session.index())
                .filter(|s| s.is_latest_run(*run) && s.setup.is_none() && !s.deleted)
                .filter(|s| s.directory != std::path::Path::new(path))
                .map(|s| (s.id, path.clone())),
            _ => None,
        };
        let background = match &msg {
            Msg::Agent(naive_client::AgentEvent::Background { run, .. }) => {
                let index = run.session.index();
                app.sessions().get(index).map(|s| (s.id, s.background()))
            }
            _ => None,
        };
        if let Msg::Searched(token, result) = &msg
            && let Some((done, tool)) = self.lookups.remove(token)
        {
            let reply = result
                .as_ref()
                .map_err(String::clone)
                .and_then(|page| self.search_page(app, page).map_err(|e| e.to_string()));
            self.lookup_reply(app, done, tool, reply);
        }
        if let Msg::Related(token, result) = &msg
            && let Some((done, tool)) = self.lookups.remove(token)
        {
            let reply = result
                .as_ref()
                .map_err(String::clone)
                .and_then(|found| self.relation_list(app, found).map_err(|e| e.to_string()));
            self.lookup_reply(app, done, tool, reply);
        }
        let mut syncs = Vec::new();
        match &msg {
            Msg::HistorySynced(id, result) => syncs.push((*id, result.clone())),
            Msg::StorageFailed => {
                self.deferred.retain(|e| {
                    !matches!(
                        e,
                        Effect::Search(..)
                            | Effect::Relations(..)
                            | Effect::Sync(_)
                            | Effect::Backfill(_)
                    )
                });
                for (_, (done, tool)) in std::mem::take(&mut self.lookups) {
                    self.lookup_reply(
                        app,
                        done,
                        tool,
                        Err::<Table, _>("Local history storage is unavailable".into()),
                    );
                }
                for s in app
                    .sessions()
                    .iter()
                    .filter(|s| s.syncing || self.syncing.contains_key(&s.id))
                {
                    syncs.push((s.id, Err("Local history storage is unavailable".into())));
                }
            }
            _ => {}
        }
        let reply = match &msg {
            Msg::Backfilled(result) => Some(result.clone().map(Value::Boolean)),
            Msg::Incomplete(Ok(rows)) => Some(
                self.candidates(app, rows)
                    .map(Value::Table)
                    .map_err(|e| e.to_string()),
            ),
            Msg::Incomplete(Err(e)) => Some(Err(e.clone())),
            Msg::StorageFailed => Some(Err("Local history storage is unavailable".into())),
            _ => None,
        };
        let mut update = app.update(msg);
        if let Some(reply) = reply
            && let Some(done) = self.backfill.take()
        {
            self.history_reply(app, done, reply);
        }
        for (id, result) in syncs {
            self.emit_session(app, id, SessionEvent::Synced);
            if let Some(done) = self.syncing.remove(&id) {
                self.history_reply(app, done, result);
            }
        }
        if background_callback {
            update.redraw = false;
        }
        if let Some((id, before)) = background
            && app.sessions()[id.index()].background() != before
        {
            self.emit_session(app, id, SessionEvent::Background);
        }
        if let Some((id, path)) = reported {
            self.emit_session(app, id, SessionEvent::Directory(&path));
        }
        for (token, result) in app.take_moves() {
            if let Ok(Some(moved)) = &result {
                self.emit_session(
                    app,
                    moved.session,
                    SessionEvent::Moved {
                        from: &moved.from,
                        from_root: &moved.from_root,
                        followed: moved.followed,
                    },
                );
            }
            match self.finish_move(app, token, result.err()) {
                Ok(Effect::None) => {}
                Ok(effect) => self.deferred.push_back(effect),
                Err(error) => app.notify(format!("Lua · {error}")),
            }
        }
        if let Some((id, event)) = event {
            self.emit_session(app, id, event);
        }
        loop {
            for event in app.take_setup_events() {
                if !self.role.has_daemon() {
                    continue;
                }
                let (id, result) = match event {
                    SetupEvent::Created(id) => {
                        let args = (id.index() + 1, app.awaiting_terminal(id));
                        (id, self.checkout_hook(app, "created", args))
                    }
                    SetupEvent::Submitted(id) => {
                        (id, self.checkout_hook(app, "on_submit", id.index() + 1))
                    }
                };
                match result {
                    Ok(Effect::None) => {}
                    Ok(effect) if update.effect == Effect::None => update.effect = effect,
                    Ok(effect) => self.deferred.push_back(effect),
                    Err(error) => app.fail_setup(id, error.to_string()),
                }
            }
            for (token, result) in app.take_launched() {
                match self.finish_launch(app, token, result) {
                    Ok(Effect::None) => {}
                    Ok(effect) => self.deferred.push_back(effect),
                    Err(error) => app.notify(format!("Lua · {error}")),
                }
            }
            let (result, background) = match update.effect {
                Effect::Ui(event) => {
                    let background = matches!(
                        event,
                        UiEvent::Process(..) | UiEvent::Net(..) | UiEvent::Timer
                    );
                    (self.handle(app, event), background)
                }
                Effect::Agent(naive_client::Action::Submit(submit)) if self.role.has_daemon() => {
                    let run = submit.run;
                    update.effect = Effect::None;
                    match self.begin_submit(app, submit) {
                        Ok(effect) => {
                            update.effect = effect;
                            continue;
                        }
                        Err(error) => return self.finish_locally(app, update, run, Some(error)),
                    }
                }
                Effect::None => match self.tool_ready(app) {
                    Some(result) => (result, true),
                    None => match self.deferred.pop_front() {
                        Some(effect) => {
                            update.effect = effect;
                            continue;
                        }
                        None => break,
                    },
                },
                _ => break,
            };
            update.effect = result.unwrap_or_else(|err| {
                update.redraw = true;
                if !background {
                    app.close_float();
                }
                app.notify(format!("Lua · {err}"));
                Effect::None
            });
        }
        if app.float().is_none() {
            self.float = None;
        }
        if let Some(start) = created_from {
            for index in start..app.sessions().len() {
                self.emit_session(app, app.sessions()[index].id, SessionEvent::Create);
            }
        }
        if let Some(id) = app.current().map(|s| s.id)
            && previous.0.as_ref().map(|s| s.0) != Some(id)
        {
            self.emit_session(app, id, SessionEvent::Enter);
        }
        update = self.process_submissions(app, update);
        update.persist |= previous != version(app);
        if background_callback {
            update.redraw |= update.persist || update.effect != Effect::None;
            if self.scene.revision != revision {
                update.redraw = true;
            } else if update.redraw {
                self.scene.refresh();
            }
        }
        update
    }

    /// Without a callback, only a failure needs reporting.
    fn finish_launch(
        &mut self,
        app: &mut App,
        token: u64,
        result: Result<SessionId, String>,
    ) -> mlua::Result<Effect> {
        let Some(done) = self.launching.remove(&token) else {
            if let Err(reason) = result {
                app.notify(reason);
            }
            return Ok(Effect::None);
        };
        match result {
            Ok(id) => {
                let session = &app.sessions()[id.index()];
                let item =
                    crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
                self.call(app, done, item)
            }
            Err(reason) => self.call(app, done, (mlua::Value::Nil, reason)),
        }
    }

    /// Without a callback, only a failure needs reporting.
    fn finish_move(
        &mut self,
        app: &mut App,
        token: u64,
        failure: Option<String>,
    ) -> mlua::Result<Effect> {
        match (self.moving.remove(&token), failure) {
            (Some(done), failure) => self.call(app, done, (failure.is_none(), failure)),
            (None, Some(reason)) => {
                app.notify(format!("Could not move session · {reason}"));
                Ok(Effect::None)
            }
            (None, None) => Ok(Effect::None),
        }
    }

    fn checkout_hook(
        &mut self,
        app: &mut App,
        hook: &str,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let Some(callback) = self.checkouts.get::<Option<Function>>(hook)? else {
            return Ok(Effect::None);
        };
        self.call(app, callback, args)
    }

    pub fn prepare(&mut self, app: &mut App, id: SessionId) -> mlua::Result<Effect> {
        let project = app.sessions()[id.index()].project().to_owned();
        let callback = self.checkouts.get("prepare")?;
        self.call(app, callback, (id.index() + 1, project))
    }

    /// Answer a tool once its history, child or delay is ready.
    pub fn finish_tool(
        &mut self,
        app: &mut App,
        request: crate::ToolRequest,
        reply: impl FnOnce(Result<serde_json::Value, String>) + 'static,
    ) {
        let tool = ToolReader {
            run: request.run,
            deadline: Instant::now() + TOOL_DEADLINE,
            reply: Box::new(reply),
        };
        self.tool_step(app, request.step, tool);
    }

    fn tool_step(&mut self, app: &mut App, step: ToolStep, tool: ToolReader) {
        match step {
            ToolStep::Search(query, done) => self.queue_search(app, query, done, Some(tool)),
            ToolStep::Relations(query, done) => {
                let find = naive_client::RelationRequest::Find(query);
                self.queue_relations(app, find, done, Some(tool));
            }
            ToolStep::History {
                session,
                older,
                done,
            } => {
                let load = (session, done, older);
                let effect = self.queue_history(app, load, Some(tool), Effect::None);
                self.deferred.push_back(effect);
            }
            ToolStep::Wait { ms, done } => {
                let due = Instant::now() + Duration::from_millis(ms);
                self.waits.push(ToolWait { due, done, tool });
            }
            ToolStep::Child(open) => self.children.push_back((open, tool)),
        }
    }

    /// One finished request at a time, because each can stage an effect.
    fn tool_ready(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        self.loaded(app)
            .or_else(|| self.tool_child(app))
            .or_else(|| self.tool_wait(app))
    }

    /// Continue with what a read-only callback staged or returned.
    fn continue_tool(&mut self, app: &mut App, pending: mlua::Result<Table>, tool: ToolReader) {
        let result = pending.and_then(|pending| self.read_reply(app, tool.run, pending));
        match result {
            Ok(crate::ToolReply::Later(next)) => self.tool_step(app, next.step, tool),
            Ok(crate::ToolReply::Value(value)) => (tool.reply)(Ok(value)),
            Ok(crate::ToolReply::Program(_)) => unreachable!(),
            Err(error) => (tool.reply)(Err(error.to_string())),
        }
    }

    fn wait_due(&self) -> bool {
        let now = Instant::now();
        self.waits.iter().any(|wait| wait.due <= now)
    }

    fn tool_wait(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let now = Instant::now();
        let index = self
            .waits
            .iter()
            .position(|wait| wait.due <= now || wait.tool.expired(app))?;
        let wait = self.waits.remove(index);
        if wait.tool.expired(app) {
            (wait.tool.reply)(Err("The calling turn has ended".into()));
        } else {
            let pending = self.invoke(app, wait.done, true, ());
            self.continue_tool(app, pending, wait.tool);
        }
        Some(Ok(Effect::None))
    }

    /// Create the child inside an update, so that it runs the same events and
    /// saves as one created from the keyboard.
    fn tool_child(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let (open, tool) = self.children.pop_front()?;
        if tool.expired(app) {
            (tool.reply)(Err("The calling turn has ended".into()));
            return Some(Ok(Effect::None));
        }
        let result = self.create_child(app, &open).and_then(|(result, effect)| {
            self.deferred.push_back(effect);
            let pending = self.invoke(app, open.get("done")?, true, result)?;
            self.tool_value(pending)
        });
        (tool.reply)(result.map_err(|error| error.to_string()));
        Some(Ok(Effect::None))
    }

    /// Returns the arguments for the creation callback.
    #[allow(
        clippy::type_complexity,
        reason = "The tuple matches the Lua session creation callback"
    )]
    fn create_child(
        &self,
        app: &mut App,
        open: &Table,
    ) -> mlua::Result<((Option<Table>, Option<String>), Effect)> {
        let parent = session_id(app, open.get("inherit")?)?;
        let opts = naive_client::ChildOptions {
            backend: open.get("backend")?,
            options: open.get::<Option<_>>("options")?.unwrap_or_default(),
            native_id: open.get("native_id")?,
            title: open.get("title")?,
            links: open.get::<Option<_>>("links")?.unwrap_or_default(),
            prompt: open.get("prompt")?,
            consume: open.get("consume")?,
            background: open.get("background")?,
            prepare: open.get("prepare")?,
            detached: open.get("detached")?,
        };
        Ok(match app.create_child(parent, opts) {
            Ok((id, effect)) => {
                let session = &app.sessions()[id.index()];
                let item =
                    crate::workspace::session_item(&self.lua, app, session, &app.label(session))?;
                ((Some(item), None), effect)
            }
            Err(reason) => ((None, Some(reason)), Effect::None),
        })
    }

    /// The host resolves the directory first. Only a session that asks for
    /// nothing but focus gives way to further input.
    fn create_session(&mut self, app: &mut App, open: &Table) -> mlua::Result<Effect> {
        let backend = open.get::<Option<String>>("backend")?;
        let new = naive_client::NewSession {
            host: open.get("host")?,
            conversation: open.get::<Option<_>>("native_id")?.map(|native_id| {
                naive_client::ConversationRef {
                    provider: backend.clone().unwrap_or_default(),
                    native_id,
                }
            }),
            stage: None,
            title: open.get("title")?,
            links: open.get::<Option<_>>("links")?.unwrap_or_default(),
            parent: open
                .get::<Option<usize>>("parent")?
                .map(|id| session_id(app, id))
                .transpose()?,
            project: project_path(open)?,
            backend,
            options: open.get::<Option<_>>("options")?.unwrap_or_default(),
            prompt: open.get("prompt")?,
            prepare: open.get::<Option<_>>("prepare")?.unwrap_or_default(),
            background: open.get::<Option<_>>("background")?.unwrap_or_default(),
        };
        let path = open.get("path")?;
        if !open.get::<bool>("launch")? {
            return Ok(app.resolve(path, OpenIntent::Create(new)));
        }
        let done = open.get::<Option<Function>>("done")?;
        match (app.launch(path, new), done) {
            (Ok((token, effect)), done) => {
                if let Some(done) = done {
                    self.launching.insert(token, done);
                }
                Ok(effect)
            }
            (Err(reason), Some(done)) => self.call(app, done, (mlua::Value::Nil, reason)),
            (Err(reason), None) => {
                app.notify(reason);
                Ok(Effect::None)
            }
        }
    }

    fn queue_history(
        &mut self,
        app: &mut App,
        (session, done, older): (SessionId, Function, Option<usize>),
        tool: Option<ToolReader>,
        effect: Effect,
    ) -> Effect {
        self.loads.push(HistoryLoad {
            session,
            done,
            tool,
            older_revision: older.map(|_| app.sessions()[session.index()].history_revision),
        });
        if effect != Effect::None {
            return effect;
        }
        match older {
            Some(limit) => app.load_older(session, limit),
            None => app.load_history(session),
        }
    }

    /// Resume one history reader at a time. Each callback can request another page.
    fn loaded(&mut self, app: &mut App) -> Option<mlua::Result<Effect>> {
        let index = self.loads.iter().position(|load| {
            let session = &app.sessions()[load.session.index()];
            if load
                .tool
                .as_ref()
                .is_some_and(|t| session.deleted || t.expired(app))
            {
                return true;
            }
            if load.older_revision.is_some() {
                !session.loading_older
            } else {
                session.history != History::Loading
            }
        })?;
        let mut load = self.loads.remove(index);
        let session = &app.sessions()[load.session.index()];
        let args = load.older_revision.map(|before| {
            (
                session.history_revision != before && !session.older_failed,
                session.has_older(),
            )
        });
        if let Some(tool) = load
            .tool
            .take_if(|tool| session.deleted || tool.expired(app))
        {
            (tool.reply)(Err("Session history request expired".into()));
            return Some(Ok(Effect::None));
        }
        let pending = match args {
            Some(args) => self.invoke(app, load.done, load.tool.is_some(), args),
            None => self.invoke(app, load.done, load.tool.is_some(), ()),
        };
        let Some(tool) = load.tool else {
            return Some(pending.and_then(|pending| self.apply(app, pending)));
        };
        self.continue_tool(app, pending, tool);
        Some(Ok(Effect::None))
    }

    fn handle(&mut self, app: &mut App, event: UiEvent) -> mlua::Result<Effect> {
        match event {
            UiEvent::Input(panel, action) => {
                let Some(handler) = self.scene.input_handler(panel, action) else {
                    return Ok(Effect::None);
                };
                let Some(buffer) = app.panels.get(panel).and_then(|p| p.input.as_ref()) else {
                    return Ok(Effect::None);
                };
                let id = match buffer {
                    InputBuffer::Local(text) => return self.call(app, handler, text.clone()),
                    InputBuffer::Draft(id) => *id,
                };
                let Some(session) = app.current().filter(|s| s.id == id) else {
                    return Ok(Effect::None);
                };
                let pending = self.invoke(app, handler, false, session.draft.clone())?;
                if action == naive_client::InputAction::Submit
                    && let mlua::Value::String(result) = pending.get("value")?
                    && result == "consume"
                {
                    app.dispatch(Command::SetDraft {
                        session: id,
                        text: String::new(),
                    });
                    if app.current().is_none_or(|s| !s.draft.is_empty()) {
                        return Ok(Effect::None);
                    }
                }
                self.apply(app, pending)
            }
            UiEvent::Selected(text) => {
                let event = self.lua.create_table()?;
                event.set("text", text)?;
                let api: Table = self.lua.globals().get("naive")?;
                api.get::<Function>("_route")?
                    .call::<()>(("selection.finish", event))?;
                Ok(Effect::None)
            }
            UiEvent::SelectDocument(panel, range) => {
                let Some(doc) = self.scene.document(panel) else {
                    return Ok(Effect::None);
                };
                let Some((callback, motion)) = doc.drag(&self.lua, &range)? else {
                    return Ok(Effect::None);
                };
                app.dispatch(Command::FocusPanel(panel));
                self.call(app, callback, motion)
            }
            UiEvent::ReaderAction(id) => {
                let run = self.modal.take_action(id)?;
                self.call(app, run, ())
            }
            UiEvent::ListKey(panel, keys) => {
                let Some((callback, item)) = self.scene.document_key(app, panel, &keys) else {
                    return Ok(Effect::None);
                };
                self.list_action(app, panel, callback, item)
            }
            UiEvent::Activate(panel, key, column) => {
                let window = app.panels.home_window(panel);
                if column.is_some()
                    && app.panels.window(window).is_some()
                    && window != app.panels.home_window(app.panel())
                    && self
                        .scene
                        .document(panel)
                        .is_some_and(|doc| doc.takes_clicks())
                {
                    app.dispatch(Command::FocusPanel(panel));
                }
                let Some((callback, item)) = self.scene.action(panel, key.as_ref()) else {
                    return Ok(Effect::None);
                };
                if item.is_some() {
                    self.list_action(app, panel, callback, (item, column))
                } else {
                    self.call(app, callback, item)
                }
            }
            UiEvent::Projects => self.call(app, self.picker("projects")?, ()),
            UiEvent::NewSession => self.call(app, self.picker("new_session")?, ()),
            UiEvent::Modal(cmd, selection) => {
                if let Some(ticket) = cmd.callback {
                    let run = self.modal.take_action(ticket)?;
                    let value = selection
                        .map(|v| crate::modal::snapshot(&self.lua, v))
                        .transpose()?;
                    if let (Some(value), Some((start, end))) = (&value, cmd.span) {
                        let range = self.lua.create_table()?;
                        range.set("start", start)?;
                        range.set("end", end)?;
                        value.set("range", range)?;
                        value.set("count", cmd.count.max(1))?;
                        value.set("count_given", cmd.count != 0)?;
                    }
                    return self.call(app, run, value);
                }
                let args = crate::modal::Invocation { cmd, selection };
                self.call(app, self.modal.dispatch.clone(), args)
            }
            UiEvent::Callback(id) => {
                let callback = self
                    .expressions
                    .take(id)
                    .or_else(|| self.callbacks.get(&id).cloned())
                    .ok_or_else(|| mlua::Error::runtime("Unknown callback"))?;
                self.call(app, callback, ())
            }
            UiEvent::Float(action) => {
                let mode = app.float().map(|float| float.mode).unwrap_or_default();
                let float = self.float.as_ref();
                let handler = float.map(|f| f.handler(&self.lua, &action, mode));
                match handler.transpose()?.flatten() {
                    None => Ok(Effect::None),
                    Some((callback, arguments)) => self.call(app, callback, arguments),
                }
            }
            UiEvent::PassiveFloat(index, action) => {
                let Some(targets) = self.passive_targets.get(index) else {
                    return Ok(Effect::None);
                };
                match crate::float::pointer_handler(&self.lua, targets, &action)? {
                    None => Ok(Effect::None),
                    Some((callback, arguments)) => self.call(app, callback, arguments),
                }
            }
            UiEvent::Timer if self.submissions.iter().any(submission::Pending::ready) => {
                Ok(Effect::None)
            }
            UiEvent::Timer if self.wait_due() => Ok(Effect::None),
            UiEvent::Timer => {
                let timer = self
                    .lua
                    .app_data_mut::<Vec<Timer>>()
                    .unwrap()
                    .pop_if(|timer| timer.due <= Instant::now());
                match timer {
                    Some(timer) => self.call(app, timer.callback, ()),
                    None => Ok(Effect::None),
                }
            }
            UiEvent::Process(id, event) => self.process(app, id, event),
            UiEvent::Net(id, event) => self.net(app, id, event),
            UiEvent::ProjectResolved(host, path) => {
                let resume = self
                    .lua
                    .globals()
                    .get::<Table>("naive")?
                    .get::<Table>("projects")?
                    .get("resume")?;
                self.call(app, resume, (host, path))
            }
            UiEvent::HostDiscovered(id, mut paths) => {
                let Some(done) = self.discoveries.remove(&id) else {
                    return Ok(Effect::None);
                };
                paths.sort_by_cached_key(|p| project_name(p).to_lowercase());
                self.call(app, done, paths)
            }
            UiEvent::Discovered(mut paths) => {
                let Some(done) = self.discovery.take() else {
                    return Ok(Effect::None);
                };
                paths.sort_by_cached_key(|p| project_name(p).to_lowercase());
                self.call(app, done, paths)
            }
        }
    }

    /// Lua keeps the handlers of each socket and decides which one runs.
    fn net(&mut self, app: &mut App, id: u64, event: NetEvent) -> mlua::Result<Effect> {
        let mut peer = None;
        let (kind, value) = match event {
            NetEvent::Opened(address) => {
                let table = self.lua.create_table()?;
                match address {
                    NetAddress::Inet(host, port) => {
                        table.set("host", host)?;
                        table.set("port", port)?;
                    }
                    NetAddress::Unix(path) => table.set("path", path)?,
                }
                ("open", Value::Table(table))
            }
            NetEvent::Accepted(child) => ("accept", child.into_lua(&self.lua)?),
            NetEvent::Data(data) => ("data", Value::String(self.lua.create_string(data)?)),
            NetEvent::Datagram(data, host, port) => {
                let from = self.lua.create_table()?;
                from.set("host", host)?;
                from.set("port", port)?;
                peer = Some(from);
                ("message", Value::String(self.lua.create_string(data)?))
            }
            NetEvent::Failed(reason) => ("error", reason.into_lua(&self.lua)?),
            NetEvent::Ended => ("end", Value::Nil),
            NetEvent::Head(head) => ("head", Value::Table(self.response(Some(head))?)),
            NetEvent::Done(result) => {
                let table = self.response(result.head)?;
                table.set("body", self.lua.create_string(result.body)?)?;
                table.set("error", result.error)?;
                ("done", Value::Table(table))
            }
            NetEvent::Closed(reason) => ("close", reason.into_lua(&self.lua)?),
        };
        let hook = self.hooks.get::<Function>("net")?;
        self.call(app, hook, (id, kind, value, peer))
    }

    fn response(&self, head: Option<HttpHead>) -> mlua::Result<Table> {
        let table = self.lua.create_table()?;
        let headers = self.lua.create_table()?;
        if let Some(head) = head {
            table.set("status", head.status)?;
            table.set("url", head.url)?;
            for (name, value) in head.headers {
                headers.set(name, self.lua.create_string(value)?)?;
            }
        }
        table.set("headers", headers)?;
        Ok(table)
    }

    fn process(&mut self, app: &mut App, id: u64, event: ProcessEvent) -> mlua::Result<Effect> {
        match event {
            ProcessEvent::Output(stream, lines) => {
                let callback = self.processes.get(&id).and_then(|c| match stream {
                    Stream::Stdout => c.stdout.clone(),
                    Stream::Stderr => c.stderr.clone(),
                });
                match callback {
                    Some(callback) => self.call(app, callback, lines),
                    None => Ok(Effect::None),
                }
            }
            ProcessEvent::Data(data) => {
                match self.processes.get(&id).and_then(|c| c.stdout.clone()) {
                    Some(callback) => {
                        let data = self.lua.create_string(data)?;
                        self.call(app, callback, data)
                    }
                    None => Ok(Effect::None),
                }
            }
            ProcessEvent::Exited(result) => {
                let Some(ProcessCallbacks {
                    exit: Some(callback),
                    binary,
                    ..
                }) = self.processes.remove(&id)
                else {
                    return Ok(Effect::None);
                };
                let exit = self.lua.create_table()?;
                exit.set("code", result.code)?;
                exit.set("signal", result.signal)?;
                if binary {
                    exit.set("stdout", self.lua.create_string(&result.stdout)?)?;
                } else {
                    exit.set("stdout", String::from_utf8_lossy(&result.stdout).as_ref())?;
                }
                exit.set("stderr", result.stderr)?;
                exit.set("error", result.error)?;
                self.call(app, callback, exit)
            }
        }
    }

    pub(crate) fn invoke(
        &self,
        app: &mut App,
        callback: Function,
        tool: bool,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Table> {
        let float = self.float.as_ref().filter(|_| app.float().is_some());
        let float = float.map(|float| float.spec.clone());
        with_client(&self.lua, &self.lent, app, || {
            let requests = self.scene.requests.clone();
            self.run.call((callback, requests, float, tool, args))
        })
    }

    fn list_action(
        &mut self,
        app: &mut App,
        panel: naive_client::PanelId,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let pending = self.invoke(app, callback, false, args)?;
        let target = pending
            .get::<Option<Value>>("value")?
            .map(crate::workspace::item_key)
            .transpose()?;
        let effect = self.apply(app, pending)?;
        if let Some(target) = target
            && app.panel_available(panel)
        {
            app.dispatch(Command::FocusPanel(panel));
            app.panels.select(panel, Some(target));
        }
        Ok(effect)
    }

    fn call(
        &mut self,
        app: &mut App,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let pending = self.invoke(app, callback, false, args)?;
        self.apply(app, pending)
    }

    fn apply(&mut self, app: &mut App, pending: Table) -> mlua::Result<Effect> {
        let float = pending.get::<Option<Table>>("float")?;
        let discover = pending.get::<Option<Vec<Table>>>("discover")?;
        let open = pending.get::<Option<Table>>("open")?;
        let focus = pending.get::<Option<usize>>("focus")?;
        let draft = pending.get::<Option<Table>>("draft")?;
        let window = pending.get::<Option<Table>>("window")?;
        let options = pending.get::<Option<Vec<Table>>>("options")?;
        let backend = pending.get::<Option<Table>>("backend")?;
        let float = float.map(|spec| FloatSpec::parse(&spec)).transpose()?;
        let load = pending
            .get::<Option<Table>>("load")?
            .map(|spec| {
                mlua::Result::Ok((
                    session_id(app, spec.get("id")?)?,
                    spec.get("done")?,
                    spec.get::<Option<usize>>("older")?,
                ))
            })
            .transpose()?;
        let processes = pending
            .get::<Option<Vec<Table>>>("processes")?
            .unwrap_or_default()
            .iter()
            .map(parse_process)
            .collect::<mlua::Result<Vec<_>>>()?;
        let sockets = pending
            .get::<Option<Vec<Table>>>("net")?
            .unwrap_or_default()
            .iter()
            .map(parse_net)
            .collect::<mlua::Result<Vec<_>>>()?;
        if let Some(setup) = pending.get::<Option<Table>>("setup")? {
            self.scene.refresh();
            let id = session_id(app, setup.get("id")?)?;
            match setup.get::<Option<String>>("reason")? {
                Some(reason) => app.fail_setup(id, reason),
                None => app.report_setup(id, setup.get("step")?),
            }
        }
        let links = pending
            .get::<Option<Vec<Table>>>("links")?
            .unwrap_or_default()
            .iter()
            .map(|spec| {
                Ok((
                    session_id(app, spec.get("id")?)?,
                    spec.get("key")?,
                    spec.get("state")?,
                ))
            })
            .collect::<mlua::Result<Vec<_>>>()?;
        let stages = pending
            .get::<Option<Vec<Table>>>("stages")?
            .unwrap_or_default()
            .iter()
            .map(|spec| Ok((session_id(app, spec.get("id")?)?, spec.get("name")?)))
            .collect::<mlua::Result<Vec<_>>>()?;
        let titles = pending
            .get::<Option<Vec<Table>>>("titles")?
            .unwrap_or_default()
            .iter()
            .map(|spec| Ok((session_id(app, spec.get("id")?)?, spec.get("title")?)))
            .collect::<mlua::Result<Vec<(_, String)>>>()?;
        let deleted = pending
            .get::<Option<Vec<usize>>>("deleted")?
            .unwrap_or_default()
            .into_iter()
            .map(|id| session_id(app, id))
            .collect::<mlua::Result<Vec<_>>>()?;
        let focus = focus.map(|id| session_id(app, id)).transpose()?;
        if let Some(edits) = pending.get::<Option<Table>>("edits")? {
            self.apply_keymaps(&mut app.keymap, edits)?;
            self.scene.refresh();
        }
        if let Some(text) = pending.get("clipboard")? {
            self.clipboard = Some(text);
        }
        let mut acted = true;
        if pending.contains_key("close")? {
            self.scene.refresh();
            app.close_float();
        }
        if let Some(opts) = pending.get::<Option<Table>>("restart")? {
            return Ok(Effect::Restart {
                force: matches!(
                    opts.get::<mlua::Value>("force")?,
                    mlua::Value::Boolean(true)
                ),
                data: opts.get("data")?,
            });
        }
        if pending.contains_key("quit")? {
            return Ok(app.dispatch(Command::Quit));
        }
        let promote = pending.get::<Option<usize>>("promote")?;
        let organized = promote.is_some()
            || !links.is_empty()
            || !stages.is_empty()
            || !deleted.is_empty()
            || !titles.is_empty();
        if organized {
            self.scene.refresh();
        }
        if let Some(id) = promote
            && !app.promote(session_id(app, id)?)
        {
            return Ok(Effect::None);
        }
        for (id, key, state) in links {
            if !app.set_link(id, key, state) {
                return Ok(Effect::None);
            }
        }
        for (id, stage) in stages {
            if !app.set_stage(id, stage) {
                return Ok(Effect::None);
            }
        }
        for (id, title) in titles {
            let Some(title) = naive_client::valid_title(&title) else {
                continue;
            };
            if !app.set_title(id, title) {
                return Ok(Effect::None);
            }
        }
        let opened = app.current().is_some();
        let refused = deleted.into_iter().any(|id| !app.delete(id));
        let closed = opened && app.current().is_none();
        if refused || (closed && focus.is_none()) {
            let notice = app.notice().map(str::to_owned);
            let effect = if closed {
                app.focus_recent()
            } else {
                Effect::None
            };
            if let Some(notice) = notice {
                app.notify(notice);
            }
            return Ok(effect);
        }
        if let Some(releases) = pending.get::<Option<Table>>("releases")? {
            for release in releases.sequence_values::<Table>() {
                let release = release?;
                let key = release.get::<String>("key")?;
                if release.get::<bool>("split")? {
                    app.release_split(&format!("@divider:{key}"));
                } else {
                    app.release_window(&key).map_err(mlua::Error::runtime)?;
                }
                self.scene.refresh();
            }
        }
        if let Some(key) = pending.get::<Option<String>>("focus_group")? {
            app.focus_group(key);
            self.scene.refresh();
        }
        if let Some(name) = pending.get::<Option<String>>("panel")?
            && let Some(command) = app.navigate(direction(&name)?)
        {
            app.dispatch(command);
            self.scene.refresh();
        }
        let effect = if pending.get::<bool>("edit")? {
            app.edit_session()
        } else if let Some(spec) = backend {
            let session = session_id(app, spec.get("id")?)?;
            let from: String = spec.get("from")?;
            if app.current().map(|s| s.id) != Some(session) || app.backend(session) != from {
                return Err(mlua::Error::runtime(
                    "Session changed before switching agents",
                ));
            }
            let effect = app.dispatch(Command::SetBackend {
                session,
                backend: spec.get("name")?,
                remember: spec.get("remember")?,
                options: spec.get("options")?,
            });
            if app.backend(session) != from {
                self.emit_session(app, session, SessionEvent::BackendChanged(&from));
            }
            effect
        } else if let Some(choices) = options {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || discover.is_some()
                || pending.contains_key("response")?
            {
                return Err(mlua::Error::runtime(
                    "Session options must change on their own",
                ));
            }
            let session = app
                .current()
                .ok_or_else(|| mlua::Error::runtime("Open a session first"))?
                .id;
            let choices = choices
                .iter()
                .map(|spec| Ok((spec.get("id")?, spec.get("value")?)))
                .collect::<mlua::Result<Vec<_>>>()?;
            for (option, value) in choices {
                app.dispatch(Command::SetOption {
                    session,
                    option,
                    value,
                });
            }
            Effect::None
        } else if let Some(spec) = pending.get::<Option<Table>>("interrupt")? {
            app.dispatch(Command::Interrupt(naive_client::RunId {
                session: session_id(app, spec.get("id")?)?,
                index: spec.get("index")?,
            }))
        } else if let Some(spec) = pending.get::<Option<Table>>("response")? {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || float.is_some()
                || discover.is_some()
            {
                return Err(mlua::Error::runtime(
                    "A request response must run on its own",
                ));
            }
            let handle = spec.get::<mlua::AnyUserData>("handle")?;
            let target = handle.borrow::<RequestTarget>()?;
            let response = Response {
                run: target.run,
                request: target.id.clone(),
                action: spec.get("action")?,
                text: spec.get("text")?,
            };
            app.dispatch(Command::Respond(response))
        } else if let Some(spec) = window {
            if draft.is_some()
                || focus.is_some()
                || open.is_some()
                || float.is_some()
                || discover.is_some()
            {
                return Err(mlua::Error::runtime("A window action must run on its own"));
            }
            let action = spec.get::<String>("action")?;
            if action == "set_resource" {
                let resource = spec
                    .get::<mlua::AnyUserData>("resource")?
                    .borrow::<Resource>()?
                    .id;
                let id = app
                    .set_window_resource(spec.get("id")?, resource)
                    .map_err(mlua::Error::runtime)?;
                if let Some(mounted) = spec.get::<Option<Function>>("mounted")? {
                    mounted.call::<()>(id.get())?;
                }
                if let naive_client::ResourceId::Conversation(session) = resource {
                    app.connect_agent(session)
                } else {
                    Effect::None
                }
            } else if action == "focus_window" {
                app.focus_window(spec.get("id")?)
                    .map_err(mlua::Error::runtime)?;
                Effect::None
            } else if action == "follow" {
                let target = spec.get::<mlua::AnyUserData>("target")?;
                let (window, session) = *target.borrow::<(naive_client::PanelId, SessionId)>()?;
                if self.scene.visible_panels().any(|id| id == window) {
                    app.dispatch(Command::Read {
                        window,
                        session,
                        anchor: None,
                    })
                } else {
                    Effect::None
                }
            } else {
                app.dispatch(Command::Window(match action.as_str() {
                    "resize" => WindowAction::Resize(spec.get("amount")?),
                    "resize_cells" => WindowAction::ResizeCells(
                        direction(&spec.get::<String>("direction")?)?,
                        spec.get("amount")?,
                    ),
                    _ => return Err(mlua::Error::runtime("Unknown window action")),
                }))
            }
        } else if let Some(draft) = draft {
            if focus.is_some() || open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot edit or submit a draft and navigate together",
                ));
            }
            let id = draft.get::<usize>("id")?;
            let origin = match draft.get::<Option<Table>>("origin")? {
                Some(origin) => Some(naive_client::Origin(
                    self.lua.from_value(mlua::Value::Table(origin))?,
                )),
                None => None,
            };
            if let Some(text) = draft.get::<Option<String>>("follow_up")? {
                let effect = app.follow_up(session_id(app, id)?, text, origin);
                if effect == Effect::None {
                    return Err(mlua::Error::runtime(
                        "Cannot send follow-up to this session",
                    ));
                }
                effect
            } else if let Some(text) = draft.get::<Option<String>>("steer")? {
                let effect = app.steer(session_id(app, id)?, text, origin);
                if effect == Effect::None {
                    return Err(mlua::Error::runtime("Cannot add to this session's turn"));
                }
                effect
            } else {
                let session = app
                    .current()
                    .filter(|s| s.id.index() + 1 == id)
                    .ok_or_else(|| mlua::Error::runtime("Draft requires the active session"))?
                    .id;
                if draft.get::<bool>("submit")? {
                    app.dispatch(Command::SubmitDraft(session))
                } else {
                    let multiline = self.scene.modal_input(app.panels.prompt());
                    let text = draft.get::<String>("text")?.replace("\r\n", "\n").replace(
                        |c: char| c.is_control() && !(multiline && matches!(c, '\n' | '\t')),
                        " ",
                    );
                    if multiline && draft.get::<bool>("undo")? {
                        app.edit_draft(session, text)
                    } else {
                        app.dispatch(Command::SetDraft { session, text })
                    }
                }
            }
        } else if let Some(id) = focus {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot focus a session and open another view together",
                ));
            }
            if pending.get::<bool>("follow")? {
                app.focus_live(id)
            } else {
                app.dispatch(Command::Focus(id))
            }
        } else if let Some(id) = pending.get::<Option<usize>>("prepare")? {
            let id = session_id(app, id)?;
            if self.role.has_daemon() && app.begin_setup(id) {
                self.prepare(app, id).unwrap_or_else(|error| {
                    app.fail_setup(id, error.to_string());
                    Effect::None
                })
            } else {
                Effect::None
            }
        } else if let Some(place) = pending.get::<Option<Table>>("place")? {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot place a session and open another view together",
                ));
            }
            let id = session_id(app, place.get("id")?)?;
            app.place(id, place.get("cwd")?, project_path(&place)?)
        } else if let Some(to) = pending.get::<Option<Table>>("move")? {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot move a session and open another view together",
                ));
            }
            let id = session_id(app, to.get("id")?)?;
            let project = move_project(&to)?;
            let done = to.get::<Option<Function>>("done")?;
            match (
                app.relocate(id, to.get("cwd")?, project, to.get("followed")?),
                done,
            ) {
                (Ok((token, effect)), done) => {
                    if let Some(done) = done {
                        self.moving.insert(token, done);
                    }
                    effect
                }
                (Err(reason), Some(done)) => self.call(app, done, (false, reason))?,
                (Err(reason), None) => {
                    app.notify(format!("Could not move session · {reason}"));
                    Effect::None
                }
            }
        } else if let Some(open) = open {
            if float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot open a directory and a dialog together",
                ));
            }
            if let Some(handle) = open.get::<Option<mlua::AnyUserData>>("resource")? {
                let id = handle.borrow::<Resource>()?.id;
                let terminal = app
                    .terminals()
                    .iter()
                    .find(|t| t.resource == id)
                    .ok_or_else(|| mlua::Error::runtime("Terminal has exited"))?;
                let split = open
                    .get::<Option<String>>("split")?
                    .map(|direction| TerminalSplit {
                        target: app.panels.owner(app.panel()),
                        side_by_side: direction == "right",
                    });
                Effect::Terminal(terminal.spec.clone(), TerminalPlacement::Resume(id, split))
            } else if open.contains_key("inherit")? {
                let (result, effect) = self.create_child(app, &open)?;
                match open.get::<Option<Function>>("done")? {
                    Some(done) => {
                        self.deferred.push_back(effect);
                        self.call(app, done, result)?
                    }
                    None => {
                        if let Some(reason) = result.1 {
                            app.notify(reason);
                        }
                        effect
                    }
                }
            } else if open.contains_key("create")? {
                self.create_session(app, &open)?
            } else {
                let intent = if let Some(argv) = open.get::<Option<Vec<String>>>("argv")? {
                    validate_terminal(&argv)?;
                    let placement = if open.get::<bool>("window")? {
                        TerminalPlacement::Window
                    } else if let Some(direction) = open.get::<Option<String>>("split")? {
                        let fresh = open.get::<bool>("fresh")?;
                        let focused = app.panels.owner(app.panel());
                        let target = if fresh && app.panels.window(focused).is_none() {
                            app.panels.transcript()
                        } else {
                            focused
                        };
                        let split = TerminalSplit {
                            target,
                            side_by_side: direction == "right",
                        };
                        if fresh {
                            TerminalPlacement::NewSplit(split)
                        } else {
                            TerminalPlacement::Split(split)
                        }
                    } else {
                        TerminalPlacement::Reuse
                    };
                    OpenIntent::Terminal(argv, placement)
                } else {
                    OpenIntent::Resume
                };
                app.resolve_on_host(open.get("path")?, intent, open.get("host")?)
            }
        } else {
            acted = false;
            Effect::None
        };
        if let Some(cursor) = pending.get::<Option<Table>>("list_cursor")?
            && let Some(panel) = app.panels.list_id(&cursor.get::<String>("list")?)
            && app.panel_available(panel)
        {
            let target = crate::workspace::item_key(cursor.get("id")?)?;
            let anchor = cursor.get::<Option<Value>>("anchor")?;
            let anchor = anchor.map(crate::workspace::item_key).transpose()?;
            app.dispatch(Command::FocusPanel(panel));
            app.panels.select(panel, Some(target));
            app.panels.set_anchor(panel, anchor);
            acted = true;
        }
        if acted || float.is_some() || pending.contains_key("redraw")? {
            self.scene.refresh();
        }
        if let Some((spec, float)) = float {
            app.open_float(float);
            self.float = Some(spec);
        }
        if let Some(id) = pending.get::<Option<usize>>("prefetch")? {
            app.set_prefetch(if id == 0 {
                None
            } else {
                Some(session_id(app, id)?)
            });
        }
        if let Some(connect) = pending.get::<Option<Table>>("connect")? {
            self.deferred
                .push_back(Effect::Connect(connect.get("name")?, connect.get("host")?));
        }
        if let Some(scans) = discover {
            for spec in scans {
                let done = spec.get("done")?;
                let scan = if let Some(host) = spec.get::<Option<String>>("host")? {
                    let (id, effect) = app.discover_on(host);
                    self.discoveries.insert(id, done);
                    effect
                } else {
                    self.discovery = Some(done);
                    app.discover()
                };
                self.enqueue(scan);
            }
        }
        if let Some(spec) = pending.get::<Option<Table>>("search")? {
            let query = turn_search(app, &spec)?;
            self.queue_search(app, query, spec.get("done")?, None);
        }
        for spec in pending
            .get::<Option<Vec<Table>>>("relations")?
            .unwrap_or_default()
        {
            let request = relation_request(&self.lua, app, &spec)?;
            self.queue_relations(app, request, spec.get("done")?, None);
        }
        if let Some(spec) = pending.get::<Option<Table>>("backfill")? {
            let id = spec
                .get::<Option<usize>>("id")?
                .map(|id| session_id(app, id))
                .transpose()?;
            let done = spec.get("done")?;
            if self.backfill.is_some() || app.storage_failed() {
                let reason = if app.storage_failed() {
                    "Local history storage is unavailable"
                } else {
                    "History backfill is busy"
                };
                let reply = self.call(app, done, (Value::Nil, reason))?;
                self.enqueue(reply);
            } else {
                self.backfill = Some(done);
                self.enqueue(Effect::Backfill(id));
            }
        }
        if let Some(spec) = pending.get::<Option<Table>>("sync")? {
            let id = session_id(app, spec.get("id")?)?;
            let done = spec.get("done")?;
            let check = app.sync_target(id).and_then(|_| {
                if self.syncing.contains_key(&id) {
                    Err("Session is busy".into())
                } else {
                    Ok(())
                }
            });
            if let Err(reason) = check {
                let reply = self.call(app, done, (Value::Nil, reason))?;
                self.enqueue(reply);
            } else {
                self.syncing.insert(id, done);
                self.enqueue(Effect::Sync(id));
            }
        }
        let effect = match load {
            Some(load) => self.queue_history(app, load, None, effect),
            None => effect,
        };
        for (request, callbacks) in processes {
            if let ProcessRequest::Start(id, _) = request {
                self.processes.insert(id, callbacks);
            }
            self.requested.push(request);
        }
        if let Some(ids) = pending.get::<Option<Vec<u64>>>("close_terminals")? {
            for id in ids {
                self.enqueue(Effect::CloseTerminal(id));
            }
        }
        self.sockets.extend(sockets);
        Ok(effect)
    }
}

/// The live terminals as Lua sees them during a call.
pub(crate) struct Terminals {
    live: Vec<LiveTerminal>,
    focused: Option<usize>,
}

impl Terminals {
    pub fn new(app: &App) -> Self {
        let focused = app.focused_terminal().map(|t| t.resource);
        Self {
            live: app.terminals().to_vec(),
            focused: app
                .terminals()
                .iter()
                .position(|t| Some(t.resource) == focused),
        }
    }
}

/// Whether there is a panel on each side, indexed by direction.
struct Neighbors([bool; 4]);

impl Neighbors {
    fn new(app: &App) -> Self {
        use Direction::*;
        let mut sides = [false; 4];
        for side in [Left, Down, Up, Right] {
            sides[side as usize] = app.neighbor(side).is_some();
        }
        Self(sides)
    }
}

fn direction(name: &str) -> mlua::Result<Direction> {
    Ok(match name {
        "left" => Direction::Left,
        "down" => Direction::Down,
        "up" => Direction::Up,
        "right" => Direction::Right,
        _ => return Err(mlua::Error::runtime("expected left, down, up or right")),
    })
}

pub(crate) struct PaneBoundsEntry {
    pub key: Option<String>,
    pub bounds: naive_ui::Bounds,
    pub focused: bool,
    pub margin_top: u8,
    pub inset: u16,
}

pub(crate) struct FrameState {
    panel: naive_client::PanelId,
    float: Option<naive_client::FloatId>,
    base: naive_ui::EffectiveMode,
    mode: naive_ui::EffectiveMode,
    title: String,
    terminal: Option<u64>,
    notice: Option<String>,
    draft_cursor: naive_ui::DraftCursor,
    panes: Vec<PaneBoundsEntry>,
}

impl FrameState {
    pub fn sync(lua: &Lua, app: &App, editor: Option<naive_ui::EffectiveMode>) {
        let panel = app.panel();
        let float = app.float().map(|f| f.id());
        let base = naive_ui::EffectiveMode::current(app);
        let mut state = lua.remove_app_data::<Self>().unwrap_or(Self {
            panel,
            float,
            base,
            mode: base,
            title: String::new(),
            terminal: None,
            notice: None,
            draft_cursor: naive_ui::DraftCursor::Inactive,
            panes: Vec::new(),
        });
        if (state.panel, state.float, state.base) != (panel, float, base) {
            state.panel = panel;
            state.float = float;
            state.base = base;
            state.mode = base;
        }
        if let Some(mode) = editor {
            state.mode = mode;
        }
        state.title.clear();
        if let Some(panel) = app.panels.get(panel) {
            state.title.push_str(&panel.title);
        }
        state.terminal = app.focused_terminal().and_then(|t| match t.resource {
            naive_client::ResourceId::Terminal(id) => Some(id),
            _ => None,
        });
        if state.notice.as_deref() != app.notice() {
            state.notice = app.notice().map(str::to_owned);
        }
        lua.set_app_data(state);
    }

    pub fn sync_cursor(lua: &Lua, cursor: naive_ui::DraftCursor) {
        if let Some(mut state) = lua.app_data_mut::<Self>() {
            state.draft_cursor = cursor;
        }
    }

    pub fn sync_panes(lua: &Lua, app: &App, panes: &[naive_ui::Pane]) {
        if let Some(mut state) = lua.app_data_mut::<Self>() {
            let focused = app.panel();
            state.panes.clear();
            state.panes.extend(panes.iter().map(|pane| {
                let (margin_top, inset) = pane
                    .input
                    .as_ref()
                    .map_or((0, 0), |input| (input.margin_top, input.inset()));
                PaneBoundsEntry {
                    key: app.panels.get(pane.id).and_then(|p| p.key.clone()),
                    bounds: pane.bounds,
                    focused: pane.id == focused,
                    margin_top,
                    inset,
                }
            }));
        }
    }
}

/// Let Lua read the client until the call returns.
pub(crate) fn with_client<R>(
    lua: &Lua,
    lent: &Table,
    app: &mut App,
    call: impl FnOnce() -> mlua::Result<R>,
) -> mlua::Result<R> {
    if let Some(current) = app.current() {
        lua.set_app_data(current.directory.clone());
    }
    FrameState::sync(lua, app, None);
    lua.set_app_data(Terminals::new(app));
    lua.set_app_data(Neighbors::new(app));
    lua.set_app_data(std::mem::take(&mut app.panels));
    let result = lend(lua, lent, app, call);
    lua.remove_app_data::<PathBuf>();
    lua.remove_app_data::<Terminals>();
    lua.remove_app_data::<Neighbors>();
    app.panels = lua.remove_app_data::<Panels>().unwrap();
    result
}

fn validate_terminal(argv: &[String]) -> mlua::Result<()> {
    if argv.iter().any(|s| s.contains('\0')) || argv.first().is_some_and(String::is_empty) {
        return Err(mlua::Error::runtime("Invalid terminal command"));
    }
    Ok(())
}

fn session_start(
    lua: &Lua,
    hooks: &Table,
    s: &naive_client::Session,
) -> mlua::Result<naive_client::SessionStart> {
    use naive_client::SessionStart;
    let data = lua.create_table()?;
    data.set("id", s.id.index() + 1)?;
    data.set("parent", s.parent.map(|p| p.index() + 1))?;
    data.set("saved", s.conversation.is_some())?;
    data.set("turns", s.turns.len())?;
    data.set("has_draft", !s.draft.is_empty())?;
    data.set("backend", s.backend.as_deref())?;
    match hooks.get::<Function>("enter")?.call::<mlua::Value>(data)? {
        mlua::Value::Boolean(false) => Ok(SessionStart::Idle),
        mlua::Value::Boolean(true) | mlua::Value::Nil => Ok(SessionStart::Connect),
        mlua::Value::Table(command) => {
            let argv = command
                .sequence_values()
                .collect::<mlua::Result<Vec<String>>>()?;
            validate_terminal(&argv)?;
            Ok(SessionStart::Terminal(argv))
        }
        _ => Err(mlua::Error::runtime(
            "Expected a boolean or a terminal command",
        )),
    }
}

fn project_path(spec: &Table) -> mlua::Result<Option<PathBuf>> {
    let project = spec.get::<Option<PathBuf>>("project")?;
    if project.as_ref().is_some_and(|path| !path.is_absolute()) {
        return Err(mlua::Error::runtime("A project needs an absolute path"));
    }
    Ok(project)
}

fn move_project(spec: &Table) -> mlua::Result<naive_client::MoveProject> {
    match spec.get::<Value>("project")? {
        Value::Nil | Value::Boolean(false) => Ok(naive_client::MoveProject::Keep),
        Value::Boolean(true) => Ok(naive_client::MoveProject::Directory),
        Value::String(value) => {
            let path = PathBuf::from(value.to_str()?.as_ref());
            if !path.is_absolute() {
                return Err(mlua::Error::runtime("A project needs an absolute path"));
            }
            Ok(naive_client::MoveProject::Path(path))
        }
        _ => Err(mlua::Error::runtime(
            "Expected a boolean or an absolute project path",
        )),
    }
}

/// Sessions given by ID or UUID.
fn session_uuids(app: &App, ids: &Table) -> mlua::Result<Vec<naive_client::Uuid>> {
    ids.sequence_values::<Value>()
        .map(|value| match value? {
            Value::Integer(id) => Ok(app.sessions()[session_id(app, id as usize)?.index()].uuid),
            Value::String(uuid) => uuid.to_str()?.parse().map_err(mlua::Error::external),
            _ => Err(mlua::Error::runtime("Expected a session ID or UUID")),
        })
        .collect()
}

pub(crate) fn turn_search(app: &App, spec: &Table) -> mlua::Result<naive_client::TurnSearch> {
    let sessions = spec
        .get::<Option<Table>>("sessions")?
        .map(|ids| session_uuids(app, &ids))
        .transpose()?;
    Ok(naive_client::TurnSearch {
        query: spec.get("query")?,
        sessions,
        limit: spec.get("limit")?,
        offset: spec.get("offset")?,
    })
}

pub(crate) fn relation_request(
    lua: &Lua,
    app: &App,
    spec: &Table,
) -> mlua::Result<naive_client::RelationRequest> {
    use naive_client::{NewRelation, RelationQuery, RelationRequest};
    let turn = |uuid: String| {
        uuid.parse::<naive_client::Uuid>()
            .map_err(|_| mlua::Error::runtime("Expected a turn UUID"))
    };
    if let Some(from) = spec.get::<Option<String>>("from")? {
        return Ok(RelationRequest::Save(NewRelation {
            from: turn(from)?,
            to: turn(spec.get("to")?)?,
            kind: spec.get("kind")?,
            data: lua.from_value(spec.get("data")?)?,
        }));
    }
    Ok(RelationRequest::Find(RelationQuery {
        turns: spec
            .get::<Option<Vec<String>>>("turns")?
            .unwrap_or_default()
            .into_iter()
            .map(turn)
            .collect::<mlua::Result<_>>()?,
        sessions: spec
            .get::<Option<Table>>("sessions")?
            .map(|ids| session_uuids(app, &ids))
            .transpose()?
            .unwrap_or_default(),
        direction: lua.from_value(spec.get("direction")?)?,
        kind: spec.get("kind")?,
        limit: spec
            .get::<Option<_>>("limit")?
            .unwrap_or(RelationQuery::default().limit),
        offset: spec.get::<Option<_>>("offset")?.unwrap_or(0),
    }))
}

/// Whether a request names a session of another computer, or one of its loaded turns.
fn mounted(app: &App, request: &naive_client::RelationRequest) -> bool {
    use naive_client::{RelationQuery, RelationRequest};
    let (turns, sessions) = match request {
        RelationRequest::Save(relation) => (&[relation.from, relation.to][..], &[][..]),
        RelationRequest::Find(RelationQuery {
            turns, sessions, ..
        }) => (&turns[..], &sessions[..]),
    };
    app.sessions().iter().any(|s| {
        s.host.is_some()
            && (sessions.contains(&s.uuid) || s.turns.iter().any(|t| turns.contains(&t.uuid)))
    })
}

/// Lua counts sessions from one.
pub(crate) fn session_id(app: &App, id: usize) -> mlua::Result<SessionId> {
    id.checked_sub(1)
        .and_then(|i| app.sessions().get(i))
        .filter(|session| !session.deleted)
        .map(|session| session.id)
        .ok_or_else(|| mlua::Error::runtime("Unknown session"))
}

fn parse_process(spec: &Table) -> mlua::Result<(ProcessRequest, ProcessCallbacks)> {
    let id = spec.get("id")?;
    if spec.contains_key("kill")? {
        return Ok((ProcessRequest::Kill(id), ProcessCallbacks::default()));
    }
    if let Some(text) = spec.get::<Option<mlua::LuaString>>("write")? {
        let data = text.as_bytes().to_vec();
        return Ok((ProcessRequest::Write(id, data), ProcessCallbacks::default()));
    }
    if spec.contains_key("close_stdin")? {
        return Ok((ProcessRequest::CloseStdin(id), ProcessCallbacks::default()));
    }
    let callbacks = ProcessCallbacks {
        binary: spec.get("binary")?,
        stdout: spec.get("on_stdout")?,
        stderr: spec.get("on_stderr")?,
        exit: spec.get("on_exit")?,
    };
    let env = spec.get::<Option<BTreeMap<String, String>>>("env")?;
    let process = ProcessSpec {
        argv: spec.get("command")?,
        cwd: spec.get("cwd")?,
        env: env.unwrap_or_default().into_iter().collect(),
        stdin: match spec.get::<Value>("stdin")? {
            Value::Nil => spec
                .get::<Option<PathBuf>>("stdin_path")?
                .map(ProcessInput::File),
            Value::Boolean(true) => Some(ProcessInput::Pipe),
            Value::String(text) => Some(ProcessInput::Text(text.to_str()?.to_owned())),
            _ => return Err(mlua::Error::runtime("expected stdin to be text or true")),
        },
        timeout: spec
            .get::<Option<u64>>("timeout")?
            .map(Duration::from_millis),
        stream_stdout: callbacks.stdout.is_some(),
        stream_stderr: callbacks.stderr.is_some(),
        binary: callbacks.binary,
        foreground: spec.get("foreground")?,
        service: spec.get("service")?,
    };
    Ok((ProcessRequest::Start(id, process), callbacks))
}

fn parse_net(spec: &Table) -> mlua::Result<NetRequest> {
    let id = spec.get("id")?;
    let action = spec.get::<String>("action")?;
    Ok(match action.as_str() {
        "read" => NetRequest::Read(id),
        "close" => NetRequest::Close(id),
        "http" => {
            let bytes = |text: mlua::LuaString| text.as_bytes().to_vec();
            let headers = spec.get::<BTreeMap<String, mlua::LuaString>>("headers")?;
            NetRequest::Http(
                id,
                HttpSpec {
                    method: spec.get("method")?,
                    url: spec.get("url")?,
                    headers: headers.into_iter().map(|(k, v)| (k, bytes(v))).collect(),
                    body: spec.get::<Option<mlua::LuaString>>("body")?.map(bytes),
                    timeout: Duration::from_millis(spec.get("timeout")?),
                    redirect: spec.get("redirect")?,
                    stream: spec.get("stream")?,
                    max_bytes: spec.get("max_bytes")?,
                    keep_alive: spec.get("keep_alive")?,
                },
            )
        }
        "write" => {
            let data = spec.get::<mlua::LuaString>("data")?;
            NetRequest::Write(id, data.as_bytes().to_vec())
        }
        "send" => {
            let data = spec.get::<mlua::LuaString>("data")?;
            let peer = (spec.get("host")?, spec.get("port")?);
            NetRequest::Send(id, peer, data.as_bytes().to_vec())
        }
        "udp" => NetRequest::Bind(
            id,
            UdpSpec {
                host: spec.get("host")?,
                port: spec.get("port")?,
                broadcast: spec.get("broadcast")?,
                keep_alive: spec.get("keep_alive")?,
            },
        ),
        _ => {
            let address = match spec.get::<Option<PathBuf>>("path")? {
                Some(path) => NetAddress::Unix(path),
                None => NetAddress::Inet(spec.get("host")?, spec.get("port")?),
            };
            let spec = NetSpec {
                address,
                timeout: Duration::from_millis(spec.get("timeout")?),
                tls: spec.get("tls")?,
                keep_alive: spec.get("keep_alive")?,
            };
            if action == "listen" {
                NetRequest::Listen(id, spec)
            } else {
                NetRequest::Connect(id, spec)
            }
        }
    })
}

fn image_rows(
    lua: &Lua,
    (source, bounds, rows, cell): (Table, Value, Value, Option<Table>),
) -> mlua::Result<Table> {
    use mlua::FromLua;
    let exact = matches!(bounds, Value::Table(_));
    let (columns, rows, cell) = if let Value::Table(slot) = bounds {
        let dimension = |key| match slot.get(key)? {
            Value::Integer(n @ 1..=1000) => Ok(n as u32),
            _ => Err(mlua::Error::runtime(
                "expected slot dimensions from 1 to 1000",
            )),
        };
        (
            dimension("width")?,
            dimension("height")?,
            Option::<Table>::from_lua(rows, lua)?,
        )
    } else {
        (u32::from_lua(bounds, lua)?, u32::from_lua(rows, lua)?, cell)
    };
    if columns == 0 || rows == 0 {
        return Err(mlua::Error::runtime("Invalid image body"));
    }
    let mut image = crate::workspace::parse_thumbnail(&source)?;
    if let Some(cell) = cell {
        let dimension = |name: &str| {
            cell.get::<Value>(name)?
                .as_integer()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "Expected cell.{name} to be an integer from 1 to 65535"
                    ))
                })
        };
        image.cell = (dimension("width")?, dimension("height")?);
    }
    let lines = lua.create_table()?;
    let strips = if exact {
        image.exact(columns as u16, rows as u16)
    } else {
        image.fit(columns, rows)
    };
    for pixels in strips {
        let line = lua.create_table()?;
        line.set("width", pixels.cells.len())?;
        line.set(
            "pixels",
            lua.create_any_userdata(std::sync::Arc::new(pixels))?,
        )?;
        lines.raw_push(line)?;
    }
    Ok(lines)
}

/// Shorten by whole graphemes. The end of a path identifies it, so that side
/// can stay.
fn truncate(text: &str, width: usize, from_start: bool) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    if text.width() <= width {
        return text.into();
    }
    let mut left = width.saturating_sub(1);
    let mut fits = |part: &&str| {
        let cells = part.width();
        let fits = cells <= left;
        left = if fits { left - cells } else { 0 };
        fits
    };
    if width == 0 {
        String::new()
    } else if from_start {
        let mut kept: Vec<_> = text.graphemes(true).rev().take_while(&mut fits).collect();
        kept.push("…");
        kept.into_iter().rev().collect()
    } else {
        let mut kept: String = text.graphemes(true).take_while(&mut fits).collect();
        kept.push('…');
        kept
    }
}
