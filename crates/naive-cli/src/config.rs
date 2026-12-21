//! Load the bundled Lua modules and apply init.lua before entering raw mode.
use crate::runtime::Runtime;
use std::{env, fs, io, path::Path};

use mlua::{Function, Lua, Table, Value, chunk::ChunkMode};
use naive_client::{DEFAULT_LEADER, Keymap, Panels};
use naive_tui::Appearance;

pub struct Config {
    pub runtime: Runtime,
    pub backends: naive_backend::Registry,
    pub appearance: Appearance,
    pub keymap: Keymap,
    pub panels: Panels,
    pub title_model: Option<String>,
}

pub fn load() -> io::Result<Config> {
    let root = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")));
    match root {
        Some(root) => load_file(&root.join("naive/init.lua")),
        None => parse_config("", None).map_err(|e| io::Error::other(e.to_string())),
    }
}

fn load_file(path: &Path) -> io::Result<Config> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(io::Error::new(
                e.kind(),
                format!("{} · {e}", path.display()),
            ));
        }
    };
    parse_config(&source, path.parent()).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} · {e}", path.display()),
        )
    })
}

#[cfg(test)]
fn parse(source: &str) -> mlua::Result<Config> {
    parse_config(source, None)
}

fn parse_config(source: &str, config_dir: Option<&Path>) -> mlua::Result<Config> {
    let lua = Lua::new();
    if let Some(dir) = config_dir {
        let package: Table = lua.globals().get("package")?;
        let modules = dir.join("lua");
        let modules = modules.display();
        let path = package.get::<String>("path")?;
        package.set(
            "path",
            format!("{modules}/?.lua;{modules}/?/init.lua;{path}"),
        )?;
    }
    // Expand <leader> after init.lua finishes, including in the defaults.
    let (settings, finish): (Table, Function) = lua
        .load(include_str!("keymap.lua"))
        .call(DEFAULT_LEADER.to_string())?;
    let mut runtime = Runtime::load(lua.clone())?;
    naive_backend::Registry::install(&lua)?;
    lua.set_app_data(Panels::default());
    lua.load(source)
        .set_name("@init.lua")
        .set_mode(ChunkMode::Text)
        .exec()?;
    let panels = lua.remove_app_data::<Panels>().unwrap();
    let edits: Table = finish.call(())?;
    let value = settings.get::<String>("mapleader")?;
    let mut chars = value.chars();
    let Some(leader) = chars
        .next()
        .filter(|ch| !ch.is_control() && chars.next().is_none())
    else {
        return Err(mlua::Error::runtime(
            "naive.g.mapleader must be a single printable character",
        ));
    };
    let mut map = Keymap::new(leader);
    for edit in edits.sequence_values::<Table>() {
        let edit = edit?;
        let keys = edit.get::<String>(1)?;
        match edit.get::<Value>(2)? {
            Value::Function(callback) => map.set_binding(&keys, Some(runtime.binding(callback)?)),
            Value::String(command) => map.set(&keys, Some(&command.to_str()?)),
            _ => map.set(&keys, None),
        }
        .map_err(mlua::Error::runtime)?;
        if let Some(desc) = edit.get::<Option<String>>(3)? {
            map.describe(&keys, desc);
        }
    }
    let title_model = settings.get::<Option<String>>("title_model")?;
    if title_model.as_ref().is_some_and(|m| {
        m.is_empty() || m.starts_with('-') || m.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(mlua::Error::runtime(
            "naive.g.title_model must be a model ID",
        ));
    }
    let mut appearance = Appearance::default();
    if let Some(dim) = settings.get::<Option<f32>>("inactive_dim")? {
        if !(0.0..=1.0).contains(&dim) {
            return Err(mlua::Error::runtime(
                "naive.g.inactive_dim must be between 0 and 1",
            ));
        }
        appearance.inactive_dim = dim;
    }
    Ok(Config {
        backends: naive_backend::Registry::finish(&lua)?,
        runtime,
        appearance,
        keymap: map,
        panels,
        title_model,
    })
}

#[cfg(test)]
mod tests;
