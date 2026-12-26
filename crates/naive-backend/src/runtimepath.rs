//! Directories where Lua finds modules and other plugin files. The UI and each
//! backend worker search the same list from their own Lua state.
use std::{
    collections::{BTreeMap, HashSet},
    env, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use mlua::{Lua, LuaString, Result, Table, Value};

/// Files considered by backend workers, including absent overrides that can
/// appear before a restart. UI-only modules never enter this set.
#[derive(Default, Clone)]
pub(crate) struct Sources(Arc<Mutex<BTreeMap<PathBuf, Option<SystemTime>>>>);

impl Sources {
    fn modified(path: &Path) -> Option<SystemTime> {
        path.metadata()
            .ok()
            .filter(|m| m.is_file())?
            .modified()
            .ok()
    }

    fn file(&self, path: &Path) -> bool {
        let modified = Self::modified(path);
        self.0
            .lock()
            .unwrap()
            .entry(path.into())
            .or_insert(modified);
        modified.is_some()
    }

    pub fn unchanged(&self) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .all(|(path, time)| Self::modified(path) == *time)
    }
}

/// Stored in the Lua state, in search order.
#[derive(Default)]
struct RuntimePath {
    dirs: Vec<PathBuf>,
    /// Modules that came from one of the directories.
    loaded: HashSet<String>,
}

/// A file with the name of a bundled module.
pub struct Replacement {
    pub path: PathBuf,
    /// False if the bundled module loaded before the directory was added.
    pub used: bool,
}

/// Search these directories before the bundled modules and `package.path`.
pub fn install(lua: &Lua, dirs: Vec<PathBuf>) -> Result<()> {
    let state = RuntimePath {
        dirs,
        ..Default::default()
    };
    if lua.set_app_data(state).is_some() {
        return Ok(()); // A preview script shares its state with the backend.
    }
    let searchers: Table = lua.globals().get::<Table>("package")?.get("searchers")?;
    searchers.raw_insert(1, lua.create_function(search)?)
}

pub(crate) fn dirs(lua: &Lua) -> Vec<PathBuf> {
    lua.app_data_ref::<RuntimePath>()
        .map(|path| path.dirs.clone())
        .unwrap_or_default()
}

fn candidates(dir: &Path, module: &str) -> Option<[PathBuf; 2]> {
    let name = module.replace('.', "/");
    // Joining an absolute path would leave the directory.
    if name.starts_with('/') {
        return None;
    }
    let base = dir.join("lua");
    Some([
        base.join(format!("{name}.lua")),
        base.join(name).join("init.lua"),
    ])
}

fn resolve(dirs: &[PathBuf], module: &str, sources: Option<&Sources>) -> Option<PathBuf> {
    dirs.iter()
        .filter_map(|dir| candidates(dir, module))
        .flatten()
        .find(|path| match sources {
            Some(sources) => sources.file(path),
            None => path.is_file(),
        })
}

/// Follow the contract of `package.searchers`. Return a loader and its file, or
/// text for the error that `require` raises when nothing matches.
fn search(lua: &Lua, module: String) -> Result<(Value, Option<LuaString>)> {
    let dirs = dirs(lua);
    let sources = lua.app_data_ref::<Sources>();
    let Some(path) = resolve(&dirs, &module, sources.as_deref()) else {
        // Lua tries package.path next unless this is a bundled module.
        if let Some(sources) = sources {
            let package: Table = lua.globals().get("package")?;
            let preload: Table = package.get("preload")?;
            if !preload.contains_key(module.as_str())? {
                let name = module.replace('.', "/");
                let pattern: String = package.get("path")?;
                for entry in pattern.split(';').filter(|p| !p.is_empty()) {
                    if sources.file(Path::new(&entry.replace('?', &name))) {
                        break;
                    }
                }
            }
        }
        let tried: Vec<_> = dirs
            .iter()
            .filter_map(|dir| candidates(dir, &module))
            .flatten()
            .map(|path| format!("no file '{}'", path.display()))
            .collect();
        return Ok((Value::String(lua.create_string(tried.join("\n\t"))?), None));
    };
    let loader = lua
        .load(path.as_path())
        .set_mode(mlua::chunk::ChunkMode::Text)
        .into_function()?;
    if let Some(mut state) = lua.app_data_mut::<RuntimePath>() {
        state.loaded.insert(module);
    }
    Ok((Value::Function(loader), Some(text(lua, &path)?)))
}

fn text(lua: &Lua, path: &Path) -> Result<LuaString> {
    lua.create_string(path.as_os_str().as_encoded_bytes())
}

/// The `naive.runtimepath` table.
pub fn api(lua: &Lua) -> Result<Table> {
    let api = lua.create_table()?;
    api.set("add", lua.create_function(add)?)?;
    api.set(
        "list",
        lua.create_function(|lua, ()| {
            dirs(lua)
                .iter()
                .map(|dir| text(lua, dir))
                .collect::<Result<Vec<_>>>()
        })?,
    )?;
    api.set(
        "find",
        lua.create_function(|lua, pattern: String| {
            let parts: Vec<_> = pattern.split('/').collect();
            if parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
                return Err(mlua::Error::runtime(
                    "Expected a relative pattern such as doc/*.md",
                ));
            }
            let mut found = Vec::new();
            for dir in dirs(lua) {
                for path in expand(dir, &parts)? {
                    found.push(text(lua, &path)?);
                }
            }
            Ok(found)
        })?,
    )?;
    Ok(api)
}

fn add(lua: &Lua, path: String) -> Result<()> {
    let dir = match (path.strip_prefix('~'), env::home_dir()) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) if rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(&path),
    };
    // The workspace outlives the terminal that started it, so its working
    // directory says nothing about where a plugin is.
    if !dir.is_absolute() {
        return Err(mlua::Error::runtime(format!(
            "Expected an absolute path or one starting with ~/ · {path}"
        )));
    }
    if !dir.is_dir() {
        return Err(mlua::Error::runtime(format!(
            "Plugin directory not found · {path}"
        )));
    }
    let mut state = lua
        .app_data_mut::<RuntimePath>()
        .ok_or_else(|| mlua::Error::runtime("Missing runtimepath"))?;
    if !state.dirs.contains(&dir) {
        state.dirs.push(dir);
    }
    Ok(())
}

/// Match one path component at a time. `*` stands for any text within a name.
fn expand(dir: PathBuf, parts: &[&str]) -> io::Result<Vec<PathBuf>> {
    let mut paths = vec![dir];
    for part in parts {
        let mut next = Vec::new();
        for path in paths {
            if !part.contains('*') {
                next.extend(Some(path.join(part)).filter(|path| path.exists()));
                continue;
            }
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(e) => {
                    return Err(io::Error::new(
                        e.kind(),
                        format!("{} · {e}", path.display()),
                    ));
                }
            };
            let mut names = entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<_>>>()?;
            names.retain(|name| {
                let name = name.to_string_lossy();
                // As in a shell, hidden files need an explicit dot.
                (part.starts_with('.') || !name.starts_with('.')) && matches(part, &name)
            });
            names.sort();
            next.extend(names.into_iter().map(|name| path.join(name)));
        }
        paths = next;
    }
    Ok(paths)
}

fn matches(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut name) = name.strip_prefix(first) else {
        return false;
    };
    let (middle, last) = rest.rsplit_once('*').unwrap_or(("", rest));
    for piece in middle.split('*') {
        let Some(at) = name.find(piece) else {
            return false;
        };
        name = &name[at + piece.len()..];
    }
    name.ends_with(last)
}

/// Find files that share a name with a module bundled in this Lua state.
pub fn replacements(lua: &Lua) -> Result<BTreeMap<String, Replacement>> {
    let package: Table = lua.globals().get("package")?;
    let loaded: Table = package.get("loaded")?;
    let dirs = dirs(lua);
    let mut found = BTreeMap::new();
    for pair in package.get::<Table>("preload")?.pairs::<String, Value>() {
        let (name, _) = pair?;
        if !name.starts_with("naive.") {
            continue;
        }
        if let Some(path) = resolve(&dirs, &name, None) {
            let used = !loaded.contains_key(name.as_str())?
                || lua
                    .app_data_ref::<RuntimePath>()
                    .is_some_and(|state| state.loaded.contains(&name));
            found.insert(name, Replacement { path, used });
        }
    }
    Ok(found)
}
