//! Files for Lua plugins. The UI and the backend workers share this table.
//!
//! Every function runs at once, so it also works in `init.lua` and in agent
//! tools, which cannot wait. A failure returns nil, a message and a code.
use mlua::{IntoLua, IntoLuaMulti, Lua, LuaString, MultiValue, Result, Table, UserData, Value};
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions, TryLockError},
    io::{self, ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// The native functions, with the path helpers from `fs.lua` on top.
pub fn fs_api(lua: &Lua) -> Result<Table> {
    let api = lua.create_table()?;
    macro_rules! set {
        ($name:literal, $run:expr) => {
            api.set($name, lua.create_function($run)?)?
        };
    }
    set!("stat", |lua, (path, opts): (PathBuf, Option<Table>)| {
        let follow = flag(&opts, "follow", true)?;
        let meta = absolute(&path).and_then(|()| match follow {
            true => fs::metadata(&path),
            false => fs::symlink_metadata(&path),
        });
        reply(lua, &path, meta.map(|meta| stat(lua, &meta)))
    });
    set!("list", |lua, path: PathBuf| reply(
        lua,
        &path,
        list(&path).map(|entries| {
            let rows = lua.create_table()?;
            for (name, kind) in entries {
                let row = lua.create_table()?;
                row.set("name", name)?;
                row.set("type", kind)?;
                rows.push(row)?;
            }
            Ok(rows)
        })
    ));
    set!("read", |lua, path: PathBuf| reply(
        lua,
        &path,
        read(&path).map(|bytes| lua.create_string(bytes))
    ));
    set!("write", |lua,
                   (path, data, opts): (
        PathBuf,
        LuaString,
        Option<Table>
    )| {
        let append = flag(&opts, "append", false)?;
        let exclusive = flag(&opts, "exclusive", false)?;
        if append && exclusive {
            return Err(mlua::Error::runtime(
                "append and exclusive are mutually exclusive",
            ));
        }
        let mode = mode(&opts)?;
        let data = data.as_bytes();
        done(
            lua,
            &path,
            if append {
                self::append(&path, &data, mode)
            } else {
                write(&path, &data, mode, exclusive)
            },
        )
    });
    set!("mkdir", |lua, (path, opts): (PathBuf, Option<Table>)| {
        let mode = mode(&opts)?.unwrap_or(0o777);
        done(
            lua,
            &path,
            absolute(&path).and_then(|()| {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(mode)
                    .create(&path)
            }),
        )
    });
    set!("tempdir", |lua,
                     (parent, prefix): (
        Option<PathBuf>,
        Option<String>
    )| {
        let parent = parent.unwrap_or_else(std::env::temp_dir);
        let prefix = prefix.unwrap_or_else(|| "naive-".into());
        if prefix.contains(['/', '\0']) {
            return Err(mlua::Error::runtime("expected a prefix without a slash"));
        }
        let created = absolute(&parent).and_then(|()| {
            tempfile::Builder::new()
                .prefix(&prefix)
                .rand_bytes(8)
                .permissions(Permissions::from_mode(0o700))
                .tempdir_in(&parent)
        });
        reply(lua, &parent, created.map(|dir| Ok(dir.keep())))
    });
    set!("remove", |lua, (path, opts): (PathBuf, Option<Table>)| {
        let recursive = flag(&opts, "recursive", false)?;
        done(lua, &path, remove(&path, recursive))
    });
    set!("rename", |lua, (from, to): (PathBuf, PathBuf)| done(
        lua,
        &from,
        both(&from, &to).and_then(|()| fs::rename(&from, &to))
    ));
    set!("copy", |lua, (from, to): (PathBuf, PathBuf)| done(
        lua,
        &from,
        copy(&from, &to)
    ));
    set!("symlink", |lua, (target, path): (PathBuf, PathBuf)| done(
        lua,
        &path,
        absolute(&path).and_then(|()| std::os::unix::fs::symlink(&target, &path))
    ));
    set!("readlink", |lua, path: PathBuf| reply(
        lua,
        &path,
        absolute(&path).and_then(|()| fs::read_link(&path)).map(Ok)
    ));
    set!("realpath", |lua, path: PathBuf| reply(
        lua,
        &path,
        absolute(&path)
            .and_then(|()| fs::canonicalize(&path))
            .map(Ok)
    ));
    set!("chmod", |lua, (path, mode): (PathBuf, String)| {
        let mode = octal(&mode)?;
        done(
            lua,
            &path,
            absolute(&path).and_then(|()| fs::set_permissions(&path, Permissions::from_mode(mode))),
        )
    });
    set!("lock", |lua, path: PathBuf| reply(
        lua,
        &path,
        lock(&path).map(|file| Ok(Lock(Some(file))))
    ));
    lua.load(include_str!("fs.lua"))
        .set_name("naive.fs")
        .call(api)
}

/// A flag that defaults to a value, so a typo in its type is an error.
fn flag(opts: &Option<Table>, name: &str, default: bool) -> Result<bool> {
    Ok(match opts {
        Some(opts) => opts.get::<Option<bool>>(name)?.unwrap_or(default),
        None => default,
    })
}

fn mode(opts: &Option<Table>) -> Result<Option<u32>> {
    let Some(opts) = opts else { return Ok(None) };
    opts.get::<Option<String>>("mode")?
        .map(|mode| octal(&mode))
        .transpose()
}

/// Lua has no octal literals, so permissions are text as in `chmod`.
fn octal(text: &str) -> Result<u32> {
    u32::from_str_radix(text, 8)
        .ok()
        .filter(|mode| *mode <= 0o7777 && !text.starts_with('+'))
        .ok_or_else(|| mlua::Error::runtime("expected permissions such as \"600\""))
}

fn reply<T: IntoLua>(lua: &Lua, path: &Path, result: io::Result<Result<T>>) -> Result<MultiValue> {
    match result {
        Ok(value) => value?.into_lua_multi(lua),
        Err(error) => {
            let message = format!("{}: {error}", path.display());
            (Value::Nil, message, code(error.kind())).into_lua_multi(lua)
        }
    }
}

fn done(lua: &Lua, path: &Path, result: io::Result<()>) -> Result<MultiValue> {
    reply(lua, path, result.map(|()| Ok(true)))
}

/// Names that a plugin can compare. Messages vary between systems.
fn code(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NotFound => "not_found",
        ErrorKind::AlreadyExists => "exists",
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => "denied",
        ErrorKind::DirectoryNotEmpty => "not_empty",
        ErrorKind::NotADirectory => "not_directory",
        ErrorKind::IsADirectory => "is_directory",
        ErrorKind::CrossesDevices => "other_device",
        ErrorKind::WouldBlock => "locked",
        ErrorKind::InvalidInput => "invalid",
        _ => "other",
    }
}

/// The workspace runs in the background, so its own directory means nothing
/// to a plugin. Refuse a relative path instead of touching the wrong file.
fn absolute(path: &Path) -> io::Result<()> {
    if path.is_absolute() {
        return Ok(());
    }
    Err(io::Error::new(
        ErrorKind::InvalidInput,
        "expected an absolute path",
    ))
}

fn both(from: &Path, to: &Path) -> io::Result<()> {
    absolute(from).and_then(|()| absolute(to))
}

/// Opening a pipe or a device can block forever, and so would the workspace.
fn regular(meta: &Metadata) -> io::Result<()> {
    if meta.is_file() {
        Ok(())
    } else if meta.is_dir() {
        Err(io::Error::new(ErrorKind::IsADirectory, "is a directory"))
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// The metadata of a file that can be written, or None if there is none yet.
fn existing(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::metadata(path) {
        Ok(meta) => regular(&meta).map(|()| Some(meta)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn kind(file: fs::FileType) -> &'static str {
    if file.is_file() {
        "file"
    } else if file.is_dir() {
        "directory"
    } else if file.is_symlink() {
        "link"
    } else {
        "other"
    }
}

fn stat(lua: &Lua, meta: &Metadata) -> Result<Table> {
    let stat = lua.create_table()?;
    stat.set("type", kind(meta.file_type()))?;
    stat.set("size", meta.len())?;
    stat.set("mode", format!("{:o}", meta.permissions().mode() & 0o7777))?;
    if let Ok(time) = meta.modified() {
        let nanos = match time.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        stat.set("mtime", i64::try_from(nanos).ok())?;
    }
    Ok(stat)
}

fn list(path: &Path) -> io::Result<Vec<(std::ffi::OsString, &'static str)>> {
    absolute(path)?;
    let mut entries = fs::read_dir(path)?
        .map(|entry| {
            let entry = entry?;
            Ok((entry.file_name(), kind(entry.file_type()?)))
        })
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    absolute(path)?;
    regular(&fs::metadata(path)?)?;
    fs::read(path)
}

/// Replace a file in one step, so a reader never sees half of it.
fn write(path: &Path, data: &[u8], mode: Option<u32>, exclusive: bool) -> io::Result<()> {
    absolute(path)?;
    let old = if exclusive { None } else { existing(path)? };
    let target = if old.is_some() {
        // A rename would ignore that the file is read only.
        OpenOptions::new().write(true).open(path)?;
        // Keep a symlink, such as one from a dotfiles repository.
        fs::canonicalize(path)?
    } else {
        path.to_owned()
    };
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::IsADirectory, "is a directory"))?;
    let mut file = tempfile::Builder::new()
        .prefix(".naive-")
        .permissions(Permissions::from_mode(mode.unwrap_or(0o666)))
        .tempfile_in(parent)?;
    if let Some(mode) = mode.or_else(|| old.map(|old| old.permissions().mode() & 0o7777)) {
        file.as_file()
            .set_permissions(Permissions::from_mode(mode))?;
    }
    file.write_all(data)?;
    if exclusive {
        file.persist_noclobber(&target)?;
    } else {
        file.persist(&target)?;
    }
    Ok(())
}

fn append(path: &Path, data: &[u8], mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    absolute(path)?;
    existing(path)?;
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(mode.unwrap_or(0o666))
        .open(path)?;
    if let Some(mode) = mode {
        file.set_permissions(Permissions::from_mode(mode))?;
    }
    file.write_all(data)
}

/// Never follows a symlink, at the path itself or below it.
fn remove(path: &Path, recursive: bool) -> io::Result<()> {
    absolute(path)?;
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path);
    }
    if !recursive {
        return fs::remove_dir(path);
    }
    if fs::canonicalize(path)?.parent().is_none() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "refusing to remove the root directory",
        ));
    }
    fs::remove_dir_all(path)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    both(from, to)?;
    regular(&fs::metadata(from)?)?;
    // Opening the same file for writing would empty it first.
    if existing(to)?.is_some() && fs::canonicalize(from)? == fs::canonicalize(to)? {
        return Ok(());
    }
    fs::copy(from, to).map(drop)
}

/// The system releases the lock if the workspace dies.
fn lock(path: &Path) -> io::Result<File> {
    absolute(path)?;
    existing(path)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            Err(io::Error::new(ErrorKind::WouldBlock, "already locked"))
        }
        Err(TryLockError::Error(error)) => Err(error),
    }
}

struct Lock(Option<File>);

impl Lock {
    /// Closing the file is not enough. A program that is starting in another
    /// thread shares it for a moment, and the lock with it.
    fn release(&mut self) {
        if let Some(file) = self.0.take() {
            let _ = file.unlock();
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.release();
    }
}

impl UserData for Lock {
    fn add_methods<M: mlua::UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("release", |_, this, ()| {
            this.release();
            Ok(())
        });
        methods.add_meta_method_mut(mlua::MetaMethod::Close, |_, this, _: Value| {
            this.release();
            Ok(())
        });
    }
}

#[cfg(test)]
#[path = "fs_tests.rs"]
mod tests;
