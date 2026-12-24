//! Load the bundled Lua modules and apply init.lua before entering raw mode.
use crate::runtime::Runtime;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use mlua::{Function, Lua, Table, Value, chunk::ChunkMode};
use naive_client::{DEFAULT_LEADER, InsertAction, Keymap, Panels};
use naive_ui::Appearance;

mod theme;

pub struct Config {
    pub runtime: Runtime,
    pub backends: naive_backend::Registry,
    pub appearance: Appearance,
    pub keymap: Keymap,
    pub panels: Panels,
    pub title_model: Option<String>,
}

#[derive(Clone)]
pub enum Source {
    Bundled,
    Default(PathBuf),
    Explicit(PathBuf),
}

impl Source {
    pub fn discover() -> Self {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config")))
            .map_or(Self::Bundled, |root| {
                Self::Default(root.join("naive/init.lua"))
            })
    }

    pub fn load(&self) -> io::Result<Config> {
        match self {
            Self::Bundled => parse_config("", None).map_err(|e| io::Error::other(e.to_string())),
            Self::Default(path) => match load_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    parse_config("", Some(path)).map_err(|e| io::Error::other(e.to_string()))
                }
                result => result,
            },
            Self::Explicit(path) => load_file(path),
        }
    }
}

fn load_file(path: &Path) -> io::Result<Config> {
    let source = fs::read_to_string(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", path.display())))?;
    parse_config(&source, Some(path)).map_err(|e| {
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

/// Give a configuration or controller its own sibling Lua module directory.
pub fn lua_for(file: Option<&Path>) -> mlua::Result<Lua> {
    let lua = Lua::new();
    if let Some(dir) = file.and_then(Path::parent) {
        let package: Table = lua.globals().get("package")?;
        let modules = dir.join("lua");
        let modules = modules.display();
        let path = package.get::<String>("path")?;
        package.set(
            "path",
            format!("{modules}/?.lua;{modules}/?/init.lua;{path}"),
        )?;
    }
    Ok(lua)
}

fn parse_config(source: &str, file: Option<&Path>) -> mlua::Result<Config> {
    let lua = lua_for(file)?;
    // Expand <leader> after init.lua finishes, including in the defaults.
    let (settings, finish): (Table, Function) = lua.load(include_str!("keymap.lua")).call((
        DEFAULT_LEADER.to_string(),
        Keymap::DEFAULT_INSERT_TIMEOUT_MS,
    ))?;
    let mut runtime = Runtime::load(lua.clone())?;
    naive_backend::Registry::install(&lua)?;
    lua.set_app_data(Panels::default());
    lua.load(source)
        .set_name(format!(
            "@{}",
            file.unwrap_or(Path::new("init.lua")).display()
        ))
        .set_mode(ChunkMode::Text)
        .exec()?;
    runtime.theme = theme::parse(&lua)?.into();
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
    map.prefix = match settings.get::<Option<String>>("prefix")? {
        None => None,
        Some(keys) => match Keymap::control_chord(&keys) {
            Some('c' | 'i' | 'm') => {
                return Err(mlua::Error::runtime(
                    "naive.g.prefix cannot use Ctrl-c, Tab or Enter",
                ));
            }
            Some(ch) => Some(ch),
            None => {
                return Err(mlua::Error::runtime(
                    "naive.g.prefix must be a Ctrl chord like <C-a>",
                ));
            }
        },
    };
    map.insert_timeout =
        std::time::Duration::from_millis(settings.get::<u32>("insert_timeout")?.into());
    for edit in edits.sequence_values::<Table>() {
        let edit = edit?;
        let keys = edit.get::<String>(1)?;
        let command = edit.get::<Value>(2)?;
        if edit.get::<String>("mode")? == "i" {
            let action = match command {
                Value::Function(callback) => Some(InsertAction::Run(runtime.binding(callback)?)),
                Value::String(_) => Some(InsertAction::Escape),
                _ => None,
            };
            map.set_insert(&keys, action)
                .map_err(mlua::Error::runtime)?;
            continue;
        }
        match command {
            Value::Function(callback) => map.set_binding(&keys, Some(runtime.binding(callback)?)),
            Value::String(command) => map.set(&keys, Some(&command.to_str()?)),
            _ => map.set(&keys, None),
        }
        .map_err(mlua::Error::runtime)?;
        if let Some(desc) = edit.get::<Option<String>>(3)? {
            map.describe(&keys, desc);
        }
    }
    runtime.install_hints(&map)?;
    let title_model = settings.get::<Option<String>>("title_model")?;
    if title_model.as_ref().is_some_and(|m| {
        m.is_empty() || m.starts_with('-') || m.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(mlua::Error::runtime(
            "naive.g.title_model must be a model ID",
        ));
    }
    let mut appearance = Appearance::default();
    if let Some(delay) = settings.get::<Option<u32>>("which_key_delay")? {
        appearance.key_preview_delay = std::time::Duration::from_millis(delay.into());
    }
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
