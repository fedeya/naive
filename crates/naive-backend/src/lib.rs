//! Backend modules run in their own Lua states. Only module names, paths and
//! ordinary Rust messages cross the boundary with the configuration VM.
mod fs;
mod process;
mod protocol;
pub mod runtimepath;
mod thumbnail;
mod transport;

pub use fs::fs_api;
pub use process::file_stdin;
pub use protocol::InMemory;
pub use thumbnail::{
    Graphic, ImageHeader, OriginalImage, decode_image, export_image, graphic, image_cached,
    original_image, reuse_image,
};
pub use transport::{Event, Host, failure};

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use mlua::{Lua, LuaSerdeExt, Result, Table, Value};
use naive_core::OptionDefaults;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Provider {
    pub name: String,
    module: String,
    path: String,
    dirs: Vec<PathBuf>,
    flags: BTreeMap<String, bool>,
}

pub struct Registry {
    pub default: String,
    /// Option values from init.lua, by backend.
    pub options: HashMap<String, OptionDefaults>,
    providers: HashMap<String, Provider>,
}

/// The name that `naive.backends.setup` takes to cover every backend. It is not
/// a valid backend ID.
const EVERY: &str = "*";

/// Values passed to `naive.backends.setup` while init.lua runs.
#[derive(Default)]
struct Defaults(HashMap<String, BTreeMap<String, Setting>>);

enum Setting {
    Choice(String),
    Flag(bool),
}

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
                    .pairs::<String, Value>()
                    .map(|pair| {
                        let (id, value) = pair?;
                        let setting = match value {
                            Value::String(text) => Setting::Choice(text.to_str()?.to_owned()),
                            Value::Boolean(flag) => Setting::Flag(flag),
                            _ => {
                                return Err(mlua::Error::runtime(format!(
                                    "Expected a string or boolean for backend setting {id}"
                                )));
                            }
                        };
                        Ok((id, setting))
                    })
                    .collect::<Result<Vec<_>>>()?;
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
        let mut providers = lua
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
                        flags: BTreeMap::new(),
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
        let mut defaults = lua.remove_app_data::<Defaults>().unwrap_or_default().0;
        let shared = defaults.remove(EVERY).unwrap_or_default();
        if let Some(name) = defaults.keys().find(|name| !providers.contains_key(*name)) {
            return Err(mlua::Error::runtime(format!("Unknown backend · {name}")));
        }
        let mut options = HashMap::<String, OptionDefaults>::new();
        for (name, provider) in &mut providers {
            let specific = defaults.remove(name).unwrap_or_default();
            let fallback = shared.iter().filter(|(id, _)| !specific.contains_key(*id));
            for (id, setting) in specific.iter().chain(fallback) {
                match setting {
                    Setting::Choice(value) => {
                        let choices = options.entry(name.clone()).or_default();
                        if !specific.contains_key(id) {
                            choices.inherited.insert(id.clone());
                        }
                        choices.values.insert(id.clone(), value.clone());
                    }
                    Setting::Flag(value) => {
                        provider.flags.insert(id.clone(), *value);
                    }
                }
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

    pub fn providers(&self) -> Vec<Provider> {
        self.providers.values().cloned().collect()
    }
}

/// Another process ran init.lua. Defaults and options stay there.
impl From<Vec<Provider>> for Registry {
    fn from(providers: Vec<Provider>) -> Self {
        Self {
            default: String::new(),
            options: HashMap::new(),
            providers: providers.into_iter().map(|p| (p.name.clone(), p)).collect(),
        }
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
                "naive.backends.private",
                include_str!("../../../runtime/lua/naive/backends/private.lua"),
            ),
            (
                "naive.backends.servers",
                include_str!("../../../runtime/lua/naive/backends/servers.lua"),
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
                "naive.backends.acp",
                include_str!("../../../runtime/lua/naive/backends/acp/init.lua"),
            ),
            (
                "naive.backends.acp.transcript",
                include_str!("../../../runtime/lua/naive/backends/acp/transcript.lua"),
            ),
            (
                "naive.backends.antigravity",
                include_str!("../../../runtime/lua/naive/backends/antigravity/init.lua"),
            ),
            (
                "naive.backends.antigravity.history",
                include_str!("../../../runtime/lua/naive/backends/antigravity/history.lua"),
            ),
            (
                "naive.backends.questions",
                include_str!("../../../runtime/lua/naive/backends/questions.lua"),
            ),
            (
                "naive.backends.compaction",
                include_str!("../../../runtime/lua/naive/backends/compaction.lua"),
            ),
            (
                "naive.backends.activity",
                include_str!("../../../runtime/lua/naive/backends/activity.lua"),
            ),
            (
                "naive.backends.thinking",
                include_str!("../../../runtime/lua/naive/backends/thinking.lua"),
            ),
            (
                "naive.video",
                include_str!("../../../runtime/lua/naive/video.lua"),
            ),
            (
                "naive.backends.offline",
                include_str!("../../../runtime/lua/naive/backends/offline.lua"),
            ),
            (
                "naive.backends.images",
                include_str!("../../../runtime/lua/naive/backends/images.lua"),
            ),
            (
                "naive.backends.diff",
                include_str!("../../../runtime/lua/naive/backends/diff.lua"),
            ),
        ] {
            preload.set(
                name,
                lua.create_function(move |lua, ()| {
                    lua.load(source).set_name(name).eval::<mlua::MultiValue>()
                })?,
            )?;
        }
        let api = lua.create_table()?;
        api.set("json", json_api(&lua)?)?;
        api.set("fs", fs_api(&lua)?)?;
        api.set("thumbnail", lua.create_function(thumbnail::thumbnail)?)?;
        api.set(
            "markdown_links",
            lua.create_function(thumbnail::markdown_links)?,
        )?;
        api.set("version", env!("CARGO_PKG_VERSION"))?;
        lua.globals().set("naive", &api)?;
        let require = lua.globals().get::<mlua::Function>("require")?;
        let images = require.call::<Table>("naive.backends.images")?;
        api.set("message_data", images.get::<mlua::Function>("message")?)?;
        let module = require.call::<Table>(self.module.clone())?;
        Ok((lua, module))
    }
}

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
