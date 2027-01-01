use mlua::{Lua, LuaSerdeExt, Result, Table};
use naive_client::{Outcome, Status, Turn};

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
