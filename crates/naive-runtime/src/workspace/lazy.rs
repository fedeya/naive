use mlua::LuaSerdeExt;
use mlua::{Function, Lua, Result, Table, Value};

struct LazyJson {
    backing: Table,
    meta: Table,
}

struct LazyObject {
    data: std::sync::Arc<serde_json::Value>,
    cache: Option<Table>,
}

fn materialize_lazy(lua: &Lua, table: &Table, backing: &Table) -> Result<()> {
    let Some(data) = backing.raw_get::<Option<mlua::AnyUserData>>(table)? else {
        return Ok(());
    };
    let (value, cache) = {
        let mut object = data.borrow_mut::<LazyObject>()?;
        (std::sync::Arc::clone(&object.data), object.cache.take())
    };
    backing.raw_set(table, Value::Nil)?;
    table.set_metatable(None)?;
    if let serde_json::Value::Object(map) = &*value {
        for (k, v) in map {
            let cached = match &cache {
                Some(cache) => cache.raw_get::<Value>(k.as_str())?,
                None => Value::Nil,
            };
            let entry = if cached.is_nil() {
                lua.to_value(v)?
            } else {
                cached
            };
            table.raw_set(k.as_str(), entry)?;
        }
    }
    Ok(())
}

fn lazy_json_tables(lua: &Lua) -> Result<(Table, Table)> {
    if let Some(state) = lua.app_data_ref::<LazyJson>() {
        return Ok((state.backing.clone(), state.meta.clone()));
    }
    let backing = lua.create_table()?;
    let weak = lua.create_table_with_capacity(0, 1)?;
    weak.raw_set("__mode", "k")?;
    backing.set_metatable(Some(weak))?;

    let meta = lua.create_table_with_capacity(0, 4)?;
    let backing_idx = backing.clone();
    meta.raw_set(
        "__index",
        lua.create_function(move |lua, (table, key): (Table, Value)| {
            let Value::String(key_str) = key else {
                return Ok(Value::Nil);
            };
            let Ok(key_utf8) = key_str.to_str() else {
                return Ok(Value::Nil);
            };
            let Some(data) = backing_idx.raw_get::<Option<mlua::AnyUserData>>(&table)? else {
                return Ok(Value::Nil);
            };
            let mut object = data.borrow_mut::<LazyObject>()?;
            if let Some(cache) = &object.cache {
                let hit = cache.raw_get::<Value>(&key_str)?;
                if !hit.is_nil() {
                    return Ok(hit);
                }
            }
            let Some(entry) = object.data.as_object().and_then(|map| map.get(&*key_utf8)) else {
                return Ok(Value::Nil);
            };
            let mutable = matches!(
                entry,
                serde_json::Value::Object(_) | serde_json::Value::Array(_)
            );
            let converted = lua.to_value(entry)?;
            if mutable {
                let cache = match &object.cache {
                    Some(cache) => cache,
                    None => object.cache.insert(lua.create_table()?),
                };
                cache.raw_set(key_str, converted.clone())?;
            }
            Ok(converted)
        })?,
    )?;
    let backing_new = backing.clone();
    meta.raw_set(
        "__newindex",
        lua.create_function(move |lua, (table, key, value): (Table, Value, Value)| {
            materialize_lazy(lua, &table, &backing_new)?;
            table.raw_set(key, value)
        })?,
    )?;
    let backing_pairs = backing.clone();
    let next_fn: Function = lua.globals().get("next")?;
    meta.raw_set(
        "__pairs",
        lua.create_function(move |lua, table: Table| {
            materialize_lazy(lua, &table, &backing_pairs)?;
            Ok((next_fn.clone(), table, Value::Nil))
        })?,
    )?;
    let backing_mat = backing.clone();
    meta.raw_set(
        "__materialize",
        lua.create_function(move |lua, table: Table| materialize_lazy(lua, &table, &backing_mat))?,
    )?;
    lua.set_app_data(LazyJson {
        backing: backing.clone(),
        meta: meta.clone(),
    });
    Ok((backing, meta))
}

pub(super) fn shared_value_to_lua(lua: &Lua, value: &naive_client::SharedValue) -> Result<Value> {
    let Some(arc) = value.share() else {
        return Ok(Value::Nil);
    };
    match &*arc {
        serde_json::Value::Object(map) if !map.is_empty() => {
            let (backing, meta) = lazy_json_tables(lua)?;
            let table = lua.create_table()?;
            let object = lua.create_any_userdata(LazyObject {
                data: arc,
                cache: None,
            })?;
            backing.raw_set(&table, object)?;
            table.set_metatable(Some(meta))?;
            Ok(Value::Table(table))
        }
        serde_json::Value::Object(_) => Ok(Value::Table(lua.create_table()?)),
        other => lua.to_value(other),
    }
}
