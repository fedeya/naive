//! A projection borrows source items by identity. No body crosses the Lua boundary.
use super::*;
use naive_client::{Anchor, Turn};
use naive_ui::TranscriptBlock;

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
    spec.set("error", error)
}

impl Runtime {
    pub(super) fn footer(
        &mut self,
        app: &App,
        window: PanelId,
        width: u16,
        height: u16,
    ) -> Result<naive_ui::StyledText> {
        let api: Table = self
            .lua
            .globals()
            .get::<Table>("naive")?
            .get("transcript")?;
        let Some(render) = api.get::<Option<Function>>("footer")? else {
            return Ok(Default::default());
        };
        let Some(turn) = app.current().and_then(Session::latest) else {
            return Ok(Default::default());
        };
        let ctx = self.lua.create_table()?;
        status(&ctx, turn)?;
        ctx.set("window", window.get())?;
        ctx.set("session", turn.id.session.index() + 1)?;
        if app.view_anchor(window, turn.id.session).is_some() {
            let target = self.lua.create_any_userdata((window, turn.id.session))?;
            let follow = self
                .lent
                .get::<Function>("follow")?
                .call::<Function>(target)?;
            ctx.set("follow", follow)?;
        }
        ctx.set("width", width)?;
        ctx.set("height", height)?;
        ctx.set("waiting", !turn.requests.is_empty())?;
        ctx.set("vim", self.scene.modal_input(app.panel()))?;
        ctx.set(
            "mode",
            match app.mode() {
                naive_client::Mode::Normal => "normal",
                naive_client::Mode::Insert => "insert",
                naive_client::Mode::Terminal => "terminal",
            },
        )?;
        let (id, start) = self
            .scene
            .visible_run
            .get_or_insert_with(|| (turn.id, std::time::Instant::now()));
        if *id != turn.id {
            *id = turn.id;
            *start = std::time::Instant::now();
        }
        ctx.set("elapsed_ms", start.elapsed().as_millis() as u64)?;
        if let Some(run) = app.interrupt_target() {
            let interrupt = self
                .lent
                .get::<Function>("interrupt")?
                .call::<Function>((run.session.index() + 1, run.index))?;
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
        let mut actions = Vec::new();
        let mut text = text::styled_text(rows, height, &mut actions)?;
        if !text.lines.is_empty() {
            text.redraw_after = delay.map(|ms| std::time::Duration::from_millis(ms.max(1).into()));
        }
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
            .and_then(|s| s.render.clone());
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
        let prompt = lua.create_table()?;
        prompt.set("kind", "prompt")?;
        prompt.set("title", "")?;
        prompt.set("id", "")?;
        prompt.set("foldable", false)?;
        prompt.set("status", super::item_status(turn.prompt_status))?;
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
        parse(nodes, &sources, &mut HashSet::new(), 0)
    }
}

fn parse(
    nodes: Table,
    sources: &Table,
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
            Anchor::display_item(&key)
        };
        if !seen.insert(id) {
            return Err(Error::runtime("Duplicate transcript item or block key"));
        }
        blocks.push(match kind.as_str() {
            "item" => TranscriptBlock::Item(id),
            "text" => TranscriptBlock::Text {
                id,
                text: node.get("text")?,
            },
            "fold" => TranscriptBlock::Fold {
                id,
                summary: list::line(node.get("summary")?)?,
                children: parse(node.get("children")?, sources, seen, depth + 1)?,
            },
            _ => return Err(Error::runtime("Unknown transcript block")),
        });
    }
    if blocks.len() != count {
        return Err(Error::runtime("Missing transcript block in array"));
    }
    Ok(blocks)
}
