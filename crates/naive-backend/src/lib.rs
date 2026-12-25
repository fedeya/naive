//! Backend modules run in their own Lua states. Only module names, paths and
//! ordinary Rust messages cross the boundary with the configuration VM.
mod process;
mod protocol;
pub mod runtimepath;
mod thumbnail;
mod title;
mod transport;

pub use protocol::InMemory;
pub use thumbnail::{OriginalImage, decode_image, graphic, original_image};
pub use transport::{Event, Host};

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use mlua::{Lua, LuaSerdeExt, Result, Table, Value};
use naive_core::Settings;

#[derive(Clone, Debug)]
pub struct Provider {
    pub name: String,
    module: String,
    path: String,
    dirs: Vec<PathBuf>,
}

pub struct Registry {
    pub default: String,
    /// Option values from init.lua, by backend.
    pub options: HashMap<String, Settings>,
    providers: HashMap<String, Provider>,
}

/// The name that `naive.backends.setup` takes to cover every backend. It is not
/// a valid backend ID.
const EVERY: &str = "*";

/// Values passed to `naive.backends.setup` while init.lua runs.
#[derive(Default)]
struct Defaults(HashMap<String, Settings>);

/// Every registered ID, once init.lua has run.
struct Names(Vec<String>);

impl Registry {
    pub fn install(lua: &Lua) -> Result<()> {
        let api = lua.globals().get::<Table>("naive")?;
        let backends = lua.create_table()?;
        lua.set_app_data(HashMap::<String, String>::new());
        backends.set(
            "register",
            lua.create_function(|lua, (name, module): (String, String)| {
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    || module.trim().is_empty()
                {
                    return Err(mlua::Error::runtime(
                        "Expected a backend ID and module name",
                    ));
                }
                let mut registrations = lua
                    .app_data_mut::<HashMap<String, String>>()
                    .ok_or_else(|| mlua::Error::runtime("Register backends in init.lua"))?;
                registrations.insert(name, module);
                Ok(())
            })?,
        )?;
        backends.set(
            "list",
            lua.create_function(|lua, ()| {
                if let Some(names) = lua.app_data_ref::<Names>() {
                    return Ok(names.0.clone());
                }
                let registrations = lua.app_data_ref::<HashMap<String, String>>();
                let mut names: Vec<_> = registrations
                    .iter()
                    .flat_map(|r| r.keys())
                    .cloned()
                    .collect();
                names.sort();
                Ok(names)
            })?,
        )?;
        lua.set_app_data(Defaults::default());
        backends.set(
            "setup",
            lua.create_function(|lua, (name, options): (String, Table)| {
                let options = options
                    .pairs::<String, mlua::LuaString>()
                    .map(|pair| pair.and_then(|(id, value)| Ok((id, value.to_str()?.to_owned()))))
                    .collect::<Result<Settings>>()
                    .map_err(|_| {
                        mlua::Error::runtime("Expected a table of option names and string values")
                    })?;
                lua.app_data_mut::<Defaults>()
                    .ok_or_else(|| mlua::Error::runtime("Set up backends in init.lua"))?
                    .0
                    .entry(name)
                    .or_default()
                    .extend(options);
                Ok(())
            })?,
        )?;
        api.set("backends", backends)?;
        lua.load(include_str!(
            "../../../runtime/lua/naive/defaults/backends.lua"
        ))
        .set_name("naive.defaults.backends")
        .exec()
    }

    pub fn finish(lua: &Lua) -> Result<Self> {
        let default = lua
            .globals()
            .get::<Table>("naive")?
            .get::<Table>("g")?
            .get::<String>("backend")?;
        let path = lua
            .globals()
            .get::<Table>("package")?
            .get::<String>("path")?;
        let dirs = runtimepath::dirs(lua);
        let providers = lua
            .remove_app_data::<HashMap<String, String>>()
            .ok_or_else(|| mlua::Error::runtime("Missing backend registry"))?
            .into_iter()
            .map(|(name, module)| {
                (
                    name.clone(),
                    Provider {
                        name,
                        module,
                        path: path.clone(),
                        dirs: dirs.clone(),
                    },
                )
            })
            .collect::<HashMap<_, _>>();
        if !providers.contains_key(&default) {
            return Err(mlua::Error::runtime(format!(
                "Unknown default backend · {default}"
            )));
        }
        let mut names: Vec<_> = providers.keys().cloned().collect();
        names.sort();
        lua.set_app_data(Names(names));
        let mut options = lua.remove_app_data::<Defaults>().unwrap_or_default().0;
        let shared = options.remove(EVERY).unwrap_or_default();
        if let Some(name) = options.keys().find(|name| !providers.contains_key(*name)) {
            return Err(mlua::Error::runtime(format!("Unknown backend · {name}")));
        }
        // A backend's own values win, whichever call came first.
        for name in providers.keys().filter(|_| !shared.is_empty()) {
            let own = options.entry(name.clone()).or_default();
            for (id, value) in &shared {
                own.entry(id.clone()).or_insert_with(|| value.clone());
            }
        }
        Ok(Self {
            default,
            options,
            providers,
        })
    }

    /// The default comes first.
    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self.providers.keys().map(String::as_str).collect();
        names.sort_by_key(|name| (*name != self.default, *name));
        names
    }

    pub fn get(&self, id: &str) -> Option<&Provider> {
        self.providers.get(id)
    }
}

impl Provider {
    /// Read the module declaration without opening a connection or starting a child.
    pub fn program(&self) -> Result<Option<String>> {
        let (_lua, module) = self.load()?;
        module.get::<mlua::Function>("connect")?;
        if let Some(program) = module.get::<Option<String>>("program")? {
            return Ok(Some(program));
        }
        let command = module.get::<Option<Vec<String>>>("command")?;
        command
            .map(|args| {
                args.into_iter()
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| mlua::Error::runtime("Empty backend command"))
            })
            .transpose()
    }

    /// Bundled backend modules that a file in the runtimepath replaces.
    pub fn replacements(&self) -> Result<BTreeMap<String, runtimepath::Replacement>> {
        let (lua, _) = self.load()?;
        runtimepath::replacements(&lua)
    }

    fn load(&self) -> Result<(Lua, Table)> {
        self.load_in(Lua::new())
    }

    fn load_in(&self, lua: Lua) -> Result<(Lua, Table)> {
        let package = lua.globals().get::<Table>("package")?;
        package.set("path", self.path.clone())?;
        runtimepath::install(&lua, self.dirs.clone())?;
        let preload = package.get::<Table>("preload")?;
        for (name, source) in [
            (
                "naive.rpc",
                include_str!("../../../runtime/lua/naive/rpc.lua"),
            ),
            (
                "naive.backends.codex",
                include_str!("../../../runtime/lua/naive/backends/codex/init.lua"),
            ),
            (
                "naive.backends.codex.agents",
                include_str!("../../../runtime/lua/naive/backends/codex/agents.lua"),
            ),
            (
                "naive.backends.codex.command",
                include_str!("../../../runtime/lua/naive/backends/codex/command.lua"),
            ),
            (
                "naive.link_target",
                include_str!("../../../runtime/lua/naive/link_target.lua"),
            ),
            (
                "naive.backends.codex.image",
                include_str!("../../../runtime/lua/naive/backends/codex/image.lua"),
            ),
            (
                "naive.backends.codex.mcp",
                include_str!("../../../runtime/lua/naive/backends/codex/mcp.lua"),
            ),
            (
                "naive.backends.codex.edit",
                include_str!("../../../runtime/lua/naive/backends/codex/edit.lua"),
            ),
            (
                "naive.backends.codex.options",
                include_str!("../../../runtime/lua/naive/backends/codex/options.lua"),
            ),
            (
                "naive.backends.codex.history",
                include_str!("../../../runtime/lua/naive/backends/codex/history.lua"),
            ),
            (
                "naive.backends.session",
                include_str!("../../../runtime/lua/naive/backends/session.lua"),
            ),
            (
                "naive.backends.title",
                include_str!("../../../runtime/lua/naive/backends/title.lua"),
            ),
            (
                "naive.backends.codex.title",
                include_str!("../../../runtime/lua/naive/backends/codex/title.lua"),
            ),
            (
                "naive.backends.claude",
                include_str!("../../../runtime/lua/naive/backends/claude/init.lua"),
            ),
            (
                "naive.backends.claude.history",
                include_str!("../../../runtime/lua/naive/backends/claude/history.lua"),
            ),
            (
                "naive.backends.claude.options",
                include_str!("../../../runtime/lua/naive/backends/claude/options.lua"),
            ),
            (
                "naive.backends.claude.tools",
                include_str!("../../../runtime/lua/naive/backends/claude/tools.lua"),
            ),
            (
                "naive.backends.opencode",
                include_str!("../../../runtime/lua/naive/backends/opencode/init.lua"),
            ),
            (
                "naive.backends.opencode.history",
                include_str!("../../../runtime/lua/naive/backends/opencode/history.lua"),
            ),
            (
                "naive.backends.opencode.transcript",
                include_str!("../../../runtime/lua/naive/backends/opencode/transcript.lua"),
            ),
            (
                "naive.backends.questions",
                include_str!("../../../runtime/lua/naive/backends/questions.lua"),
            ),
            (
                "naive.backends.thinking",
                include_str!("../../../runtime/lua/naive/backends/thinking.lua"),
            ),
            (
                "naive.backends.diff",
                include_str!("../../../runtime/lua/naive/backends/diff.lua"),
            ),
        ] {
            preload.set(name, lua.load(source).set_name(name).into_function()?)?;
        }
        let api = lua.create_table()?;
        api.set("json", json_api(&lua)?)?;
        let fs = lua.create_table()?;
        fs.set("stat", lua.create_function(stat)?)?;
        api.set("fs", fs)?;
        api.set("thumbnail", lua.create_function(thumbnail::thumbnail)?)?;
        api.set(
            "markdown_links",
            lua.create_function(thumbnail::markdown_links)?,
        )?;
        api.set("version", env!("CARGO_PKG_VERSION"))?;
        lua.globals().set("naive", &api)?;
        let images = lua
            .load(include_str!(
                "../../../runtime/lua/naive/backends/images.lua"
            ))
            .set_name("naive.backends.images")
            .eval::<mlua::Function>()?;
        api.set("message_data", images)?;
        let module = lua
            .globals()
            .get::<mlua::Function>("require")?
            .call::<Table>(self.module.clone())?;
        Ok((lua, module))
    }
}

fn stat(lua: &Lua, path: String) -> Result<Option<Table>> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(None);
    };
    let kind = if meta.is_file() {
        "file"
    } else if meta.is_dir() {
        "directory"
    } else {
        "other"
    };
    let stat = lua.create_table()?;
    stat.set("type", kind)?;
    stat.set("size", meta.len())?;
    if let Ok(time) = meta.modified() {
        let nanos = match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        stat.set("mtime", i64::try_from(nanos).ok())?;
    }
    Ok(Some(stat))
}

/// Shared JSON conversion for worker and controller scripts.
pub fn json_api(lua: &Lua) -> Result<Table> {
    let json = lua.create_table()?;
    json.set("null", lua.null())?;
    json.set(
        "encode",
        lua.create_function(|lua, value: Value| {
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
