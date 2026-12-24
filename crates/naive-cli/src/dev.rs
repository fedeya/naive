//! A scenario is the source of truth. Replaying through a fresh Lua state also
//! makes the next command after a rebuild pick up new code without a daemon.
mod driver;
mod output;

use crate::config::Source;
use clap::Subcommand;
use crossterm::event::Event;
use naive_tui::{Console, Painter};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Subcommand)]
pub enum Command {
    /// Reset the preview to an empty workspace with synthetic projects.
    Start {
        #[arg(long, default_value = "100x30")]
        size: String,
    },
    /// Replace the scenario with a JSON object. See examples/preview.json.
    Fixture { json: String },
    /// Load a saved scenario from disk.
    Replay { file: PathBuf },
    /// Print the current scenario as JSON for reuse.
    Save,
    /// Render the current frame. Use --svg for a styled image.
    Screen {
        #[arg(long)]
        svg: bool,
    },
    /// Show focus, dialog, cursor, visible panels and resources as JSON.
    Inspect,
    /// Recreate the workspace and replay previous input.
    Reload,
    /// Follow the shared preview interactively. Ctrl-C leaves the viewer.
    Watch,
    #[command(flatten)]
    Step(Step),
}

#[derive(Clone, Subcommand, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Press keys such as '<leader>s' or '<Esc><C-a>p'.
    Keys { keys: String },
    /// Type literal text, including angle brackets.
    Type { text: String },
    /// Click a zero-based screen cell.
    Click { x: u16, y: u16 },
    /// Scroll up or down at a zero-based screen cell.
    Scroll { x: u16, y: u16, direction: String },
    /// Change the layout size, e.g. 80x24.
    Resize { size: String },
    /// Complete the active simulated turn with a message.
    Reply { text: String },
    /// Fail the active simulated turn.
    Error { text: String },
    /// Inject an approval request into the active turn.
    Approval { text: String },
    /// Allow delayed previews and timers to fire.
    Wait { ms: u64 },
    #[command(skip)]
    Input(Event),
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Scenario {
    size: String,
    projects: Vec<PathBuf>,
    sessions: Vec<Session>,
    steps: Vec<Step>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            size: "100x30".into(),
            projects: ["/work/alpha", "/work/beta", "/work/gamma"]
                .map(Into::into)
                .to_vec(),
            sessions: vec![],
            steps: vec![],
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    path: PathBuf,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    reply: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    approval: Option<String>,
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
pub async fn run(source: Source, cmd: Command) -> io::Result<()> {
    let source = match source {
        Source::Default(_) => Source::Bundled,
        explicit => explicit,
    };
    let dir = directory()?;
    if matches!(cmd, Command::Watch) {
        return watch(&dir, &source).await;
    }
    let (preview, _) = apply(&dir, &source, &cmd).await?;
    match cmd {
        Command::Inspect => println!("{}", preview.inspect()),
        Command::Screen { svg: true } => println!("{}", output::svg(&preview.picture())),
        Command::Save => (),
        _ => println!("{}", output::text(&preview.picture())),
    }
    Ok(())
}

async fn apply(
    dir: &Path,
    source: &Source,
    cmd: &Command,
) -> io::Result<(driver::Preview, Option<std::time::SystemTime>)> {
    let lock = naive_store::private_file(&dir.join("lock"))?;
    lock.lock()?;
    let path = dir.join("scenario.json");
    let mut scenario = match cmd {
        Command::Start { size } => Scenario {
            size: size.clone(),
            ..Default::default()
        },
        Command::Fixture { json } => serde_json::from_str(json)?,
        Command::Replay { file } => serde_json::from_slice(&fs::read(file)?)?,
        _ if path.try_exists()? => serde_json::from_slice(&fs::read(&path)?)?,
        _ => Scenario::default(),
    };
    if let Command::Step(step) = cmd {
        scenario.steps.push(step.clone());
    }
    let preview = driver::Preview::replay(source, &scenario).await?;
    if matches!(cmd, Command::Save) {
        println!("{}", serde_json::to_string_pretty(&scenario)?);
    } else if !matches!(cmd, Command::Screen { .. } | Command::Inspect) {
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&file, &scenario)?;
        file.persist(&path)?;
    }
    Ok((
        preview,
        path.metadata().ok().and_then(|m| m.modified().ok()),
    ))
}

async fn watch(dir: &Path, source: &Source) -> io::Result<()> {
    use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
    crate::require_terminal()?;
    #[cfg(unix)]
    let executable = env::current_exe()?;
    #[cfg(unix)]
    let build = executable.metadata()?.modified()?;
    let (mut console, mut events) = Console::open()?;
    let mut painter = Painter::default();
    let path = dir.join("scenario.json");
    let mut cmd = Command::Reload;
    loop {
        let (preview, modified) = apply(dir, source, &cmd).await?;
        console.write(&painter.paint(&preview.picture(), Console::size()?)?)?;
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
                    if Some(path.metadata()?.modified()?) != modified {
                        break Command::Screen { svg:false };
                    }
                }
                event = events.next() => match event? {
                    None => return Ok(()),
                    Some(Event::Key(k)) if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') => return Ok(()),
                    Some(Event::Key(k)) if k.kind == KeyEventKind::Release => (),
                    Some(Event::Mouse(m)) if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) => (),
                    Some(Event::Resize(..)) => break Command::Screen { svg:false },
                    Some(event) => break Command::Step(Step::Input(event)),
                }
            }
        }
    }
}
