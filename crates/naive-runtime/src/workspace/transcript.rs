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

pub(super) fn with_latest<T>(
    lua: &Lua,
    lent: &Table,
    app: &App,
    published: &Table,
    call: impl FnOnce() -> Result<T>,
) -> Result<T> {
    lua.scope(|scope| {
        let latest = scope.create_function(|lua, id: u64| {
            let Some((window, turn)) = app
                .panels
                .iter()
                .find(|(w, _)| w.get() == id)
                .and_then(|(w, _)| Some((w, app.window_session(w)?.latest()?)))
            else {
                return Ok(None);
            };
            let ctx = lua.create_table()?;
            status(&ctx, turn)?;
            ctx.set("window", id)?;
            ctx.set("session", turn.id.session.index() + 1)?;
            ctx.set("waiting", !turn.requests.is_empty())?;
            ctx.set("index", turn.id.index)?;
            if app.reading(window, turn.id.session) {
                let target = lua.create_any_userdata((window, turn.id.session))?;
                ctx.set(
                    "follow",
                    lent.get::<Function>("follow")?
                        .call::<Function>((target, published))?,
                )?;
            }
            if let Some(run) = app.interruptible(turn.id.session) {
                ctx.set(
                    "interrupt",
                    lent.get::<Function>("interrupt")?.call::<Function>((
                        run.session.index() + 1,
                        run.index,
                        published,
                    ))?,
                )?;
            }
            Ok(Some(ctx))
        })?;
        let item = scope.create_function(|_, (id, kind): (usize, String)| {
            let turn = id
                .checked_sub(1)
                .and_then(|i| app.sessions().get(i))
                .and_then(Session::latest);
            let item = turn.and_then(|t| t.items.iter().rev().find(|item| item.info.kind == kind));
            Ok((item.map(|i| i.id.clone()), item.map(|i| i.text.len())))
        })?;
        lent.set("latest_turn", latest)?;
        lent.set("latest_item", item)?;
        let result = call();
        lent.set("latest_turn", mlua::Value::Nil)?;
        lent.set("latest_item", mlua::Value::Nil)?;
        result
    })
}
