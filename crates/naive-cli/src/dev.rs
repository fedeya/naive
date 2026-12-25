//! A scenario is the source of truth. Replaying through a fresh Lua state also
//! makes the next command after a rebuild pick up new code without a daemon.
mod driver;
mod output;

use crate::config::Source;
use crossterm::event::Event;
use mlua::{AnyUserData, Function, Lua, LuaSerdeExt, Table};
use naive_tui::{Console, Painter, Picture};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(clap::Args)]
pub struct Args {
    /// Load a trusted Lua extension before replaying or running a script.
    #[arg(long)]
    plugin: Option<PathBuf>,
    /// Use actions for the full list, run FILE for a Lua script or watch for interactive input.
    command: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

struct Host {
    source: Source,
    plugin: Option<PathBuf>,
}

fn modules(script: Option<&Path>) -> mlua::Result<Lua> {
    let lua = naive_runtime::config::lua_for(script)?;
    naive_runtime::install_modules(&lua)?;
    Ok(lua)
}

impl Host {
    fn controller(&self, script: Option<&Path>) -> mlua::Result<Lua> {
        let script = self.plugin.as_deref().or(script).map(Path::to_owned);
        let lua = modules(script.as_deref())?;
        let source = self.source.clone();
        let new = lua.create_async_function(move |_, opts: Table| {
            let source = source.clone();
            let script = script.clone();
            async move { driver::Preview::new(source, opts, modules(script.as_deref())?).await }
        })?;
        let api = lua.create_table()?;
        api.set("json", naive_backend::json_api(&lua)?)?;
        lua.globals().set("naive", api.clone())?;
        api.set(
            "headless",
            lua.load("return require('naive.headless')(...)")
                .call::<Table>(new)?,
        )?;
        if let Some(path) = &self.plugin {
            lua.load(path.as_path())
                .set_mode(mlua::chunk::ChunkMode::Text)
                .exec()?;
        }
        Ok(lua)
    }
}

fn directory() -> io::Result<PathBuf> {
    let mut key = DefaultHasher::new();
    env::current_dir()?.hash(&mut key);
    let dir = naive_store::data_dir()?
        .join("previews")
        .join(format!("{:016x}", key.finish()));
    naive_store::private_dir(&dir)?;
    Ok(dir)
}

#[tokio::main(flavor = "current_thread")]
pub async fn run(source: Source, args: Args) -> io::Result<()> {
    let source = match source {
        Source::Default(_) => Source::Bundled,
        explicit => explicit,
    };
    let host = Host {
        source,
        plugin: args.plugin,
    };
    if args.command == "run" {
        let [file] = args.args.as_slice() else {
            return Err(io::Error::other("Expected run FILE"));
        };
        let file = Path::new(file);
        let lua = host.controller(Some(file)).map_err(lua_error)?;
        return lua
            .load(file)
            .set_mode(mlua::chunk::ChunkMode::Text)
            .exec_async()
            .await
            .map_err(lua_error);
    }
    let dir = directory()?;
    if args.command == "watch" {
        if !args.args.is_empty() {
            return Err(io::Error::other("Expected watch without arguments"));
        }
        return watch(&dir, &host).await;
    }
    let (_, text) = apply(&dir, &host, &args.command, args.args, None)
        .await
        .map_err(lua_error)?;
    println!("{text}");
    Ok(())
}

fn lua_error(err: mlua::Error) -> io::Error {
    io::Error::other(err.to_string())
}

struct Frame {
    picture: Arc<Picture>,
    modified: Option<std::time::SystemTime>,
}

// Serialize changes from viewers and tools. Lua owns the format of the saved
// scenario and returns a replacement only after the entire replay succeeded.
async fn apply(
    dir: &Path,
    host: &Host,
    command: &str,
    args: Vec<String>,
    input: Option<Event>,
) -> mlua::Result<(Frame, String)> {
    let lock = naive_store::private_file(&dir.join("lock"))?;
    lock.lock()?;
    let path = dir.join("scenario.json");
    let saved = if path.try_exists()? {
        Some(fs::read_to_string(&path)?)
    } else {
        None
    };
    let lua = host.controller(None)?;
    let execute: Function = lua.load("return require('naive.preview').execute").eval()?;
    let input = input.map(|event| lua.to_value(&event)).transpose()?;
    let (app, text, state): (AnyUserData, String, Option<String>) =
        execute.call_async((command, args, saved, input)).await?;
    let picture = app.borrow::<driver::Preview>()?.picture();
    if let Some(state) = state {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(state.as_bytes())?;
        file.persist(&path).map_err(|e| e.error)?;
    }
    let modified = path.metadata().ok().and_then(|m| m.modified().ok());
    Ok((Frame { picture, modified }, text))
}

async fn watch(dir: &Path, host: &Host) -> io::Result<()> {
    use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
    crate::require_terminal()?;
    #[cfg(unix)]
    let executable = env::current_exe()?;
    #[cfg(unix)]
    let build = executable.metadata()?.modified()?;
    let (mut console, mut events) = Console::open()?;
    let mut painter = Painter::new(Console::kitty_cell());
    let path = dir.join("scenario.json");
    let mut cmd = ("reload", None);
    loop {
        let (frame, _) = apply(dir, host, cmd.0, vec![], cmd.1)
            .await
            .map_err(lua_error)?;
        console.write(&painter.paint(&frame.picture, Console::size()?)?)?;
        cmd = loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(100)) => {
                    // scripts/build-dev atomically replaces this checkout's binary.
                    #[cfg(unix)]
                    if executable.metadata()?.modified()? != build {
                        use std::os::unix::process::CommandExt;
                        drop(console);
                        return Err(std::process::Command::new(executable).args(env::args_os().skip(1)).exec());
                    }
                    if Some(path.metadata()?.modified()?) != frame.modified {
                        break ("screen",None);
                    }
                }
                event = events.next() => match event? {
                    None => return Ok(()),
                    Some(Event::Key(k)) if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') => return Ok(()),
                    Some(Event::Key(k)) if k.kind == KeyEventKind::Release => (),
                    Some(Event::Mouse(m)) if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) => (),
                    Some(Event::FocusGained | Event::FocusLost) => (),
                    Some(Event::Resize(..)) => break ("screen",None),
                    Some(event) => break ("input",Some(event)),
                }
            }
        }
    }
}

#[tokio::test]
async fn one_reply_can_be_painted_as_pixels_and_as_text() {
    let host = Host {
        source: Source::Bundled,
        plugin: None,
    };
    let lua = host.controller(None).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .canonicalize()
        .unwrap();
    lua.globals().set("root", root).unwrap();
    let app: AnyUserData = lua
        .load(
            r#"
        local app = naive.headless.new({width=120, height=42})
        app:open(root)
        app:submit("Review")
        app:notify("reply", {session=1, text="![Screenshot](transcript.png)"})
        return app
    "#,
        )
        .eval_async()
        .await
        .unwrap();
    let picture = app.borrow::<driver::Preview>().unwrap().picture();
    let size = picture.buffer().area.as_size();
    let mut native = Painter::new(Some((8, 16)));
    let frame = String::from_utf8(native.paint(&picture, size).unwrap()).unwrap();
    assert!(frame.contains("\x1b_Ga=t,t=d,f=100,") && frame.contains("\x1b_Ga=p,"));
    assert!(!frame.contains('▀'));
    assert!(native.paint(&picture, size).unwrap().is_empty());
    let plain = String::from_utf8(Painter::default().paint(&picture, size).unwrap()).unwrap();
    assert!(plain.contains('▀') && !plain.contains("\x1b_G"));

    lua.globals().set("app", &app).unwrap();
    let width = |bytes: &str| -> u16 {
        bytes
            .split_once(",c=")
            .unwrap()
            .1
            .split_once(',')
            .unwrap()
            .0
            .parse()
            .unwrap()
    };
    let inline = width(&frame);
    assert!(inline < size.width - 2);
    for (input, columns) in [(":images<CR>", size.width - 2), ("<Esc>", inline)] {
        lua.load("app:feed(...)")
            .call_async::<()>(input)
            .await
            .unwrap();
        let picture = app.borrow::<driver::Preview>().unwrap().picture();
        let frame = String::from_utf8(native.paint(&picture, size).unwrap()).unwrap();
        assert_eq!(width(&frame), columns);
        assert!(!frame.contains("a=t,") && !frame.contains('▀'));
    }
}
