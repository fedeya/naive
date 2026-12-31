//! Lua primitives shared by configuration, controllers and backend workers.
mod fs;
pub mod runtimepath;
pub use fs::fs_api;
use mlua::{Lua, LuaSerdeExt, Result, Table, Value};

/// Materialize any lazy proxy tables before serde walks raw table entries.
fn materialize(value: &Value, depth: u8) -> Result<()> {
    if depth > 32 {
        return Ok(());
    }
    let Value::Table(table) = value else {
        return Ok(());
    };
    if let Some(meta) = table.metatable()
        && let Some(expand) = meta.raw_get::<Option<mlua::Function>>("__materialize")?
    {
        expand.call::<()>(table)?;
    }
    for pair in table.pairs::<Value, Value>() {
        let (_, entry) = pair?;
        if entry.is_table() {
            materialize(&entry, depth + 1)?;
        }
    }
    Ok(())
}

/// Shared JSON conversion for worker and controller scripts.
pub fn json_api(lua: &Lua) -> Result<Table> {
    let json = lua.create_table()?;
    json.set("null", lua.null())?;
    json.set(
        "encode",
        lua.create_function(|lua, value: Value| {
            materialize(&value, 0)?;
            let value: serde_json::Value = lua.from_value(value)?;
            Ok(value.to_string())
        })?,
    )?;
    json.set(
        "decode",
        lua.create_function(|lua, text: mlua::LuaString| {
            match serde_json::from_slice::<serde_json::Value>(&text.as_bytes()) {
                Ok(value) => Ok((lua.to_value(&value)?, None)),
                Err(error) => Ok((Value::Nil, Some(error.to_string()))),
            }
        })?,
    )?;
    json.set(
        "is_array",
        lua.create_function(|lua, value: Value| {
            Ok(value.as_table().and_then(|v| v.metatable()) == Some(lua.array_metatable()))
        })?,
    )?;
    Ok(json)
}

pub fn markdown_links(lua: &Lua, text: mlua::LuaString) -> Result<Table> {
    use pulldown_cmark::{Event, Parser, Tag};
    let links = lua.create_table()?;
    let text = text.to_str()?;
    for (event, range) in Parser::new(&text).into_offset_iter() {
        if let Event::Start(tag @ (Tag::Link { .. } | Tag::Image { .. })) = event {
            let link = lua.create_table()?;
            link.set("image", matches!(tag, Tag::Image { .. }))?;
            if let Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } = tag {
                link.set("url", dest_url.as_ref())?;
            }
            link.set("offset", range.end)?;
            links.raw_push(link)?;
        }
    }
    Ok(links)
}
