use super::frame::{
    FrameClock, Neighbors, Render, direction, image_rows, outside_render, truncate,
};
use super::{FrameState, Runtime, Terminals, Timer};
use crate::role::Role;
use crate::workspace::{Resource, Scene, lend, styled_rows};
use mlua::{Function, Lua, Table, Value};
use naive_client::{App, ItemId, Panels};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Install the same bundled modules for the UI and standalone Lua clients.
pub fn install_modules(lua: &Lua) -> mlua::Result<()> {
    #[cfg(feature = "live-lua")]
    lua.load(include_str!("../live.lua"))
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

impl Runtime {
    /// Load both sides of the workspace in one Lua state.
    pub fn load(lua: Lua) -> mlua::Result<Self> {
        Self::load_as(lua, Role::Combined)
    }

    /// Load the bundled modules of one side. The rest of the API either ignores
    /// what the other side registers or says where the call belongs.
    pub fn load_as(lua: Lua, role: Role) -> mlua::Result<Self> {
        let lent = lua.create_table()?;
        Self::load_scoped(lua, role, false, lent)
    }
    pub(crate) fn load_scoped(
        lua: Lua,
        role: Role,
        remote: bool,
        lent: Table,
    ) -> mlua::Result<Self> {
        install_modules(&lua)?;
        let api: Table = lua.globals().get("naive")?;
        api.set("role", role.name())?;
        lent.set("remote_host", remote)?;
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
                    let lines = naive_ui::markdown_lines_with_actions(&text, &actions);
                    let start = lines.len().saturating_sub(tail.unwrap_or(usize::MAX));
                    crate::workspace::project_rows(lua, &lines[start..], None)
                } else {
                    let width =
                        width.ok_or_else(|| mlua::Error::runtime("expected a Markdown width"))?;
                    let rows = naive_ui::markdown_tail(&text, width, tail);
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
                    Some(key) => {
                        let target = naive_client::PanelKey::parse(key);
                        state
                            .panes
                            .iter()
                            .find(|entry| entry.key.as_ref() == Some(&target))
                    }
                    None => state.panes.iter().find(|entry| entry.focused),
                };
                let Some(entry) = entry else {
                    return Ok(None);
                };
                let bounds = lua.create_table_with_capacity(0, 8)?;
                if let Some(key) = entry.key.as_ref() {
                    bounds.raw_set("key", key.to_string())?;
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
                    Some(key) => panels.list_id(&naive_client::PanelKey::parse(&key)),
                    None => Some(panels.focused()),
                };
                let Some(panel) = id.and_then(|id| panels.get(id)) else {
                    return Ok(None);
                };
                let Some(list) = &panel.list else {
                    return Ok(None);
                };
                let item = lua.create_table()?;
                item.set("list", panel.key.as_ref().map(ToString::to_string))?;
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
        let started = Instant::now();
        lua.set_app_data(FrameClock {
            started,
            frozen: None,
        });
        api.set(
            "now_ms",
            lua.create_function(|lua, ()| {
                Ok(lua
                    .app_data_ref::<FrameClock>()
                    .map_or(0, |clock| clock.now_ms()))
            })?,
        )?;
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
            "frames_image",
            lua.create_function(naive_backend::frames_image)?,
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
            .load(include_str!("../runtime.lua"))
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
            started,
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

    pub(super) fn picker(&self, name: &str) -> mlua::Result<Function> {
        self.pickers
            .as_ref()
            .ok_or_else(|| mlua::Error::runtime("Pickers are only available in a client"))?
            .get(name)
    }

    pub fn storage_ready(&self) -> mlua::Result<()> {
        self.hooks.get::<Function>("route")?.call("storage.ready")
    }

    pub fn workspace_start(&self, socket: &std::path::Path) -> mlua::Result<()> {
        let api: Table = self.lua.globals().get("naive")?;
        api.set("socket", socket.to_str())?;
        self.hooks.get::<Function>("route")?.call("workspace.start")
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

    pub fn pack_resources(&self, app: &App) -> mlua::Result<Option<String>> {
        let pack: Function = self.lent.get::<Table>("resources")?.get("pack")?;
        lend(&self.lua, &self.lent, app, || pack.call(()))
    }

    pub fn unpack_resources(&self, data: String) -> mlua::Result<Option<String>> {
        let unpack: Function = self.lent.get::<Table>("resources")?.get("unpack")?;
        unpack.call(data)
    }

    pub fn restarted(&self, data: String) -> mlua::Result<()> {
        if let Some(handler) = self.hooks.get::<Option<Function>>("restart")? {
            let api: Table = self.lua.globals().get("naive")?;
            api.get::<Function>("defer")?
                .call::<()>((0, handler.bind(data)?, true))?;
        }
        Ok(())
    }
}
