//! A projection borrows source items by identity. No body crosses the Lua boundary.
use super::*;
use naive_client::{Anchor, Turn};
use naive_ui::{TranscriptBlock, TranscriptText};
use std::{collections::HashMap, rc::Rc};

/// Where the blocks that Lua adds came from, by display ID. A plugin sees the
/// key it chose instead of the hash.
#[derive(Default)]
struct Keys(HashMap<usize, (Option<usize>, String)>);

/// The source item and key of a position. A block of a projection has no item.
pub(super) fn anchor(lua: &Lua, anchor: Anchor) -> (Option<usize>, Option<String>) {
    if !anchor.is_display() {
        return (Some(anchor.item), None);
    }
    let keys = lua.app_data_ref::<Keys>();
    let known = keys.and_then(|keys| keys.0.get(&anchor.item).cloned());
    known.map_or((None, None), |(item, key)| (item, Some(key)))
}

pub(super) fn prompt(lua: &Lua, turn: &Turn) -> Result<Table> {
    let prompt = lua.create_table()?;
    prompt.set("kind", "prompt")?;
    prompt.set("title", "")?;
    prompt.set("id", "")?;
    prompt.set("foldable", false)?;
    prompt.set("status", super::item_status(turn.prompt_status))?;
    if turn.origin.is_some() || turn.provider_change.is_some() {
        let data = lua.create_table()?;
        if let Some(origin) = &turn.origin {
            data.set("origin", lua.to_value(&origin.0)?)?;
        }
        if let Some((from, to)) = &turn.provider_change {
            data.set("previous_provider", from.as_str())?;
            data.set("provider", to.as_str())?;
        }
        prompt.set("data", data)?;
    }
    Ok(prompt)
}

/// Show the original items below the reason that Lua could not.
pub(super) fn fallback(
    key: &str,
    error: &Error,
    items: std::ops::RangeInclusive<usize>,
) -> Vec<TranscriptBlock> {
    let error = error.to_string();
    let reason = error.lines().next().unwrap_or("Invalid transcript");
    let warning = TranscriptBlock::Text(Rc::new(TranscriptText {
        id: Anchor::display_item(key),
        text: format!("Lua · {reason}"),
        format: ToolBody::Text(TextFormat::Plain),
        guide: None,
    }));
    std::iter::once(warning)
        .chain(items.map(TranscriptBlock::Item))
        .collect()
}

pub(super) fn status(spec: &Table, turn: &Turn) -> Result<()> {
    let (status, error) = match &turn.status {
        Status::Queued => ("queued", None),
        Status::Sending => ("sending", None),
        Status::Running => ("working", None),
        Status::Finished(Outcome::Completed) => ("done", None),
        Status::Finished(Outcome::Interrupted) => ("interrupted", None),
        Status::Finished(Outcome::Failed(reason)) => ("error", Some(reason.as_str())),
    };
    spec.set("status", status)?;
    spec.set("progress", turn.progress.as_deref())?;
    spec.set("activity", turn.activity.as_deref())?;
    spec.set("error", error)
}

// Both a window footer and standalone text can inspect the current turn.
// Bind the actions and item reader at draw time, even on a cached layout.
pub(super) struct TurnView<'a> {
    pub lua: &'a Lua,
    pub lent: &'a Table,
    pub app: &'a App,
    pub window: PanelId,
    pub vim: bool,
    pub visible_run: &'a mut Option<(RunId, std::time::Instant)>,
}

impl TurnView<'_> {
    pub fn draw(
        self,
        render: &Function,
        width: u16,
        height: u16,
        actions: &mut Vec<Option<Function>>,
    ) -> Result<naive_ui::StyledText> {
        let app = self.app;
        let window = self.window;
        let Some(turn) = app
            .window_session(window)
            .filter(|s| app.current().is_some_and(|active| active.id == s.id))
            .and_then(Session::latest)
        else {
            return Ok(Default::default());
        };
        let ctx = self.lua.create_table()?;
        status(&ctx, turn)?;
        ctx.set("window", window.get())?;
        ctx.set("session", turn.id.session.index() + 1)?;
        // A dialog or timer can outlive the draw. Enable its fixed targets
        // only once the footer and all its visible spans have rendered.
        let draw = self.lua.create_table()?;
        if app.reading(window, turn.id.session) {
            let target = self.lua.create_any_userdata((window, turn.id.session))?;
            let follow = self
                .lent
                .get::<Function>("follow")?
                .call::<Function>((target, &draw))?;
            ctx.set("follow", follow)?;
        }
        ctx.set("width", width)?;
        ctx.set("height", height)?;
        ctx.set("waiting", !turn.requests.is_empty())?;
        ctx.set("vim", self.vim)?;
        ctx.set(
            "mode",
            match app.mode() {
                naive_client::Mode::Normal => "normal",
                naive_client::Mode::Insert => "insert",
                naive_client::Mode::Terminal => "terminal",
            },
        )?;
        let (id, start) = self
            .visible_run
            .get_or_insert_with(|| (turn.id, std::time::Instant::now()));
        if *id != turn.id {
            *id = turn.id;
            *start = std::time::Instant::now();
        }
        ctx.set("elapsed_ms", start.elapsed().as_millis() as u64)?;
        if let Some(run) = app.interrupt_target() {
            let interrupt = self.lent.get::<Function>("interrupt")?.call::<Function>((
                run.session.index() + 1,
                run.index,
                &draw,
            ))?;
            ctx.set("interrupt", interrupt)?;
        }
        let (rows, delay): (Option<Table>, Option<u32>) = self.lua.scope(|scope| {
            // Inspect streaming output without copying item bodies into every frame.
            let latest = scope.create_function(|_, kind: String| {
                let item = turn.items.iter().rev().find(|item| item.info.kind == kind);
                Ok((
                    turn.id.index,
                    item.map(|i| i.id.clone()),
                    item.map(|i| i.text.len()),
                ))
            })?;
            ctx.set("latest_item", latest)?;
            render.call(ctx)
        })?;
        let Some(rows) = rows else {
            return Ok(Default::default());
        };
        let mut text = text::styled_text(rows, height, actions)?;
        if !text.lines.is_empty() {
            draw.raw_set("published", true)?;
            text.redraw_after = delay.map(|ms| std::time::Duration::from_millis(ms.max(1).into()));
        }
        Ok(text)
    }
}

impl Runtime {
    pub(super) fn footer(
        &mut self,
        app: &App,
        window: PanelId,
        width: u16,
        height: u16,
    ) -> Result<naive_ui::StyledText> {
        self.scene.span_actions.remove(&window);
        let render = match self
            .scene
            .sources
            .iter()
            .find(|s| s.id == window)
            .map(|s| &s.view.footer)
        {
            Some(Value::Boolean(false)) => return Ok(Default::default()),
            Some(Value::Function(render)) => render.clone(),
            None | Some(Value::Nil) => {
                let api: Table = self
                    .lua
                    .globals()
                    .get::<Table>("naive")?
                    .get("transcript")?;
                let Some(render) = api.get::<Option<Function>>("footer")? else {
                    return Ok(Default::default());
                };
                render
            }
            _ => return Err(Error::runtime("Expected a footer function or false")),
        };
        let mut actions = Vec::new();
        let text = TurnView {
            lua: &self.lua,
            lent: &self.lent,
            app,
            window,
            vim: self.scene.modal_input(app.panel()),
            visible_run: &mut self.scene.visible_run,
        }
        .draw(&render, width, height, &mut actions)?;
        self.scene.span_actions.insert(window, actions);
        Ok(text)
    }

    pub(super) fn projection(&self, window: PanelId) -> Result<(Table, Function)> {
        let api: Table = self
            .lua
            .globals()
            .get::<Table>("naive")?
            .get("transcript")?;
        let custom = self
            .scene
            .sources
            .iter()
            .find(|s| s.id == window)
            .and_then(|s| s.view.projection.clone());
        let render = match custom {
            Some(render) => render,
            None => api.get("render")?,
        };
        Ok((api, render))
    }

    pub(super) fn project_turn(
        &self,
        window: PanelId,
        turn: &Turn,
        index: usize,
        width: u16,
    ) -> Result<Vec<TranscriptBlock>> {
        let lua = &self.lua;
        let (_, render) = self.projection(window)?;
        let spec = lua.create_table()?;
        spec.set("index", index + 1)?;
        spec.set("session", turn.id.session.index() + 1)?;
        status(&spec, turn)?;
        if turn.active() {
            spec.set("requests", request_list(lua, turn, index + 1)?)?;
        }
        let sources = lua.create_table()?;
        let prompt = prompt(lua, turn)?;
        sources.raw_set(&prompt, 0)?;
        spec.set("prompt", prompt)?;
        let items = lua.create_table()?;
        for (i, item) in turn.items.iter().enumerate() {
            let entry = transcript_item(lua, item)?;
            sources.raw_set(&entry, i + 1)?;
            items.raw_push(entry)?;
        }
        spec.set("items", items)?;
        let view = lua.create_table()?;
        view.set("window", window.get())?;
        view.set("width", width)?;
        let nodes = render.call::<Table>((spec, view))?;
        self.parse_blocks(nodes, &sources, None)
    }

    /// Let Lua compose an item from blocks. The text stays here until it asks.
    pub(super) fn compose_item(
        &self,
        turn: &Turn,
        source: usize,
        width: u16,
    ) -> Result<Option<Vec<TranscriptBlock>>> {
        let lua = &self.lua;
        let item = source.checked_sub(1).map(|index| &turn.items[index]);
        let kind = item.map_or("prompt", |item| item.info.kind.as_str());
        let api: Table = lua.globals().get::<Table>("naive")?.get("transcript")?;
        let Some(render) = api.get::<Table>("items")?.get::<Option<Function>>(kind)? else {
            return Ok(None);
        };
        let (spec, text) = match item {
            Some(item) => (transcript_item(lua, item)?, &item.text),
            None => (prompt(lua, turn)?, &turn.prompt),
        };
        let nodes: Option<Table> = lua.scope(|scope| {
            let view = lua.create_table()?;
            view.set("width", width)?;
            view.set("session", turn.id.session.index() + 1)?;
            let read = scope.create_function(|_, ()| Ok(text.as_str().to_owned()))?;
            view.set("text", read)?;
            render.call((&spec, view))
        })?;
        let Some(nodes) = nodes else {
            return Ok(None);
        };
        let sources = lua.create_table()?;
        sources.raw_set(spec, source)?;
        self.parse_blocks(nodes, &sources, Some(source)).map(Some)
    }

    fn parse_blocks(
        &self,
        nodes: Table,
        sources: &Table,
        scope: Option<usize>,
    ) -> Result<Vec<TranscriptBlock>> {
        let mut keys = self.lua.remove_app_data::<Keys>().unwrap_or_default();
        let blocks = parse(nodes, sources, scope, &mut keys, &mut HashSet::new(), 0);
        self.lua.set_app_data(keys);
        blocks
    }
}

fn parse(
    nodes: Table,
    sources: &Table,
    scope: Option<usize>,
    keys: &mut Keys,
    seen: &mut HashSet<usize>,
    depth: u8,
) -> Result<Vec<TranscriptBlock>> {
    if depth > 32 {
        return Err(Error::runtime("Transcript exceeds 32 levels"));
    }
    let count = nodes.raw_len();
    if count == 0 && !nodes.is_empty() {
        return Err(Error::runtime("Expected an array of transcript blocks"));
    }
    let mut blocks = Vec::new();
    for node in nodes.sequence_values::<Table>() {
        let node = node?;
        let kind = node.get::<String>("kind")?;
        let id = if kind == "item" {
            sources
                .raw_get::<Option<usize>>(node.get::<Table>("source")?)?
                .ok_or_else(|| Error::runtime("Expected an item from this turn"))?
        } else {
            let key = node.get::<String>("key")?;
            if key.is_empty() {
                return Err(Error::runtime("Expected a nonempty block key"));
            }
            // Two items of a turn can use the same key.
            let id = match scope {
                Some(item) => Anchor::display_item(&format!("{item}\0{key}")),
                None => Anchor::display_item(&key),
            };
            keys.0.entry(id).or_insert((scope, key));
            id
        };
        if !seen.insert(id) {
            return Err(Error::runtime("Duplicate transcript item or block key"));
        }
        blocks.push(match kind.as_str() {
            "item" => TranscriptBlock::Item(id),
            "text" => {
                let text = node.get::<mlua::Value>("text")?;
                let format: Option<String> = node.get("format")?;
                let guide: Option<String> = node.get("guide")?;
                if text.is_table() {
                    if format.is_some() || guide.is_some() {
                        return Err(Error::runtime(
                            "Preformatted lines cannot use format or guide",
                        ));
                    }
                    let lines = list::lines(text, u16::MAX)?;
                    if lines.is_empty() || lines.iter().any(|line| !line.graphics.is_empty()) {
                        return Err(Error::runtime("Expected one or more transcript text lines"));
                    }
                    TranscriptBlock::Lines {
                        id,
                        lines: lines.into(),
                    }
                } else {
                    TranscriptBlock::Text(Rc::new(TranscriptText {
                        id,
                        text: node.get("text")?,
                        format: super::text_body(format.as_deref().unwrap_or("text"), &node)?,
                        guide,
                    }))
                }
            }
            "fold" => TranscriptBlock::Fold {
                id,
                summary: list::line(node.get("summary")?)?.into(),
                children: parse(node.get("children")?, sources, scope, keys, seen, depth + 1)?,
            },
            _ => return Err(Error::runtime("Unknown transcript block")),
        });
    }
    if blocks.len() != count {
        return Err(Error::runtime("Missing transcript block in array"));
    }
    Ok(blocks)
}
