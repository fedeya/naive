//! Load the bundled Lua modules and apply init.lua before entering raw mode.
use crate::{role::Role, runtime::Runtime};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use mlua::{Function, Lua, Table, chunk::ChunkMode};
use naive_client::{DEFAULT_LEADER, Keymap, Panels};
use naive_ui::Appearance;

mod theme;

pub struct Config {
    pub runtime: Runtime,
    pub backends: naive_backend::Registry,
    pub appearance: Appearance,
    pub keymap: Keymap,
    pub panels: Panels,
    /// Let an agent replace the title taken from the first prompt.
    pub titles: bool,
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

    /// Load both sides of the workspace in one process.
    pub fn load(&self) -> io::Result<Config> {
        self.load_as(Role::Combined)
    }

    /// Load the same init.lua for one side of the workspace.
    pub fn load_as(&self, role: Role) -> io::Result<Config> {
        let other = |e: mlua::Error| io::Error::other(e.to_string());
        match self {
            Self::Bundled => parse_config("", None, role).map_err(other),
            Self::Default(path) => match load_file_as(path, role) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    parse_config("", Some(path), role).map_err(other)
                }
                result => result,
            },
            Self::Explicit(path) => load_file_as(path, role),
        }
    }
}

fn load_file_as(path: &Path, role: Role) -> io::Result<Config> {
    let source = fs::read_to_string(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", path.display())))?;
    parse_config(&source, Some(path), role).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} · {e}", path.display()),
        )
    })
}

#[cfg(test)]
fn load_file(path: &Path) -> io::Result<Config> {
    load_file_as(path, Role::Combined)
}

#[cfg(test)]
fn parse(source: &str) -> mlua::Result<Config> {
    parse_config(source, None, Role::Combined)
}

/// Put the directory of a configuration or controller first in its runtimepath.
pub fn lua_for(file: Option<&Path>) -> mlua::Result<Lua> {
    let lua = Lua::new();
    let file = file.map(std::path::absolute).transpose()?;
    let dir = file.as_deref().and_then(Path::parent);
    naive_backend::runtimepath::install(&lua, dir.map(Path::to_owned).into_iter().collect())?;
    Ok(lua)
}

fn parse_config(source: &str, file: Option<&Path>, role: Role) -> mlua::Result<Config> {
    let lua = lua_for(file)?;
    // Expand <leader> after init.lua finishes, including in the defaults.
    let (settings, finish): (Table, Function) = lua.load(include_str!("keymap.lua")).call((
        DEFAULT_LEADER.to_string(),
        Keymap::DEFAULT_INSERT_TIMEOUT_MS,
    ))?;
    let mut runtime = Runtime::load_as(lua.clone(), role)?;
    naive_backend::Registry::install(&lua)?;
    let bundled = settings.get::<String>("backend")?;
    lua.load("require('naive.roles').install_backends()")
        .exec()?;
    lua.set_app_data(Panels::default());
    lua.load(source)
        .set_name(format!(
            "@{}",
            file.unwrap_or(Path::new("init.lua")).display()
        ))
        .set_mode(ChunkMode::Text)
        .exec()?;
    if role.has_client() {
        theme::install(&runtime)?;
    }
    let panels = lua.remove_app_data::<Panels>().unwrap();
    let edits: Table = finish.call(&runtime.lent)?;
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
    map.modal = Some(runtime.modal.clone());
    map.expressions = Some(runtime.expressions.clone());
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
    runtime.apply_keymaps(&mut map, edits)?;
    let titles = match settings.get::<mlua::Value>("titles")? {
        mlua::Value::Nil => true,
        mlua::Value::Boolean(enabled) => enabled,
        _ => {
            return Err(mlua::Error::runtime("naive.g.titles must be true or false"));
        }
    };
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
    // A client leaves the user's agents to the daemon, so its registry cannot
    // check the default one.
    let chosen = settings.get::<mlua::Value>("backend")?;
    if !role.has_daemon() {
        settings.set("backend", bundled)?;
    }
    let mut backends = naive_backend::Registry::finish(&lua)?;
    if !role.has_daemon() {
        backends.default = lua.unpack(chosen.clone())?;
        settings.set("backend", chosen)?;
    }
    Ok(Config {
        backends,
        runtime,
        appearance,
        keymap: map,
        panels,
        titles,
    })
}

#[cfg(test)]
mod tests;
