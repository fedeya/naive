use super::*;
use naive_client::Turn;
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
    spec.set("duration_ms", turn.duration_ms)?;
    spec.set("progress", turn.progress.as_deref())?;
    spec.set("activity", turn.activity.as_deref())?;
    spec.set("error", error)
}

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
            let latest = scope.create_function(|_, kind: String| {
                let item = turn.items.iter().rev().find(|item| item.info.kind == kind);
                Ok((
                    turn.id.index,
                    item.map(|i| i.id.clone()),
                    item.map(|i| i.text.len()),
                ))
            })?;
            ctx.set("latest_item", latest)?;
            super::rendering(self.lua, || render.call(ctx))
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
