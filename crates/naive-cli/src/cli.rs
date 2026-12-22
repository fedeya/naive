//! Parse before starting Tokio, opening the store or entering raw mode.
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};

use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::{Generator, Shell};

use crate::{config::Source, projects};

/// A modal terminal workspace for directing coding agents across projects.
#[derive(Parser)]
#[command(
    name = "naive",
    bin_name = "naive",
    version,
    after_help = "Run without a command to open the workspace. Every terminal shows the same one."
)]
struct Cli {
    /// Use bundled defaults and skip user configuration.
    #[arg(long, global = true, conflicts_with = "config")]
    clean: bool,

    /// Load this Lua file instead of the default init.lua.
    #[arg(long, global = true, value_name = "FILE", value_hint = ValueHint::FilePath)]
    config: Option<PathBuf>,

    /// Open an independent workspace that ends with this terminal.
    #[arg(long)]
    standalone: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve this agent session's Naive tools over MCP on stdio.
    #[cfg(unix)]
    Mcp,
    /// Control the focused Naive split from an embedded terminal.
    #[command(subcommand)]
    Window(crate::ipc::Window),
    /// Stop the workspace running in the background.
    Stop {
        /// Also end running agents and terminals. Unsaved edits are lost.
        #[arg(long)]
        force: bool,
    },
    #[command(hide = true)]
    Server,
    /// Check configuration, backend, local tools and paths.
    Doctor,
    /// Write a shell completion script to stdout.
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

pub fn run() -> io::Result<()> {
    let args = Cli::parse();
    // Clap validates conflicts within one command. Global flags can also
    // appear on opposite sides of a subcommand.
    if args.clean && args.config.is_some() {
        Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "--clean cannot be used with --config <FILE>",
            )
            .exit();
    }
    if let Some(Command::Window(command)) = args.command {
        return crate::ipc::send(command);
    }
    if let Some(Command::Completions { shell }) = args.command {
        let mut command = Cli::command();
        command.build();
        return shell.try_generate(&command, &mut io::stdout().lock());
    }

    let source = if args.clean {
        Source::Bundled
    } else if let Some(path) = args.config {
        Source::Explicit(path)
    } else {
        Source::discover()
    };
    match args.command {
        #[cfg(unix)]
        Some(Command::Mcp) => naive_mcp::proxy(),
        Some(Command::Doctor) => doctor(source, &mut io::stdout().lock()),
        #[cfg(unix)]
        Some(Command::Stop { force }) => {
            println!("{}", crate::daemon::stop(&source, force)?);
            Ok(())
        }
        #[cfg(unix)]
        Some(Command::Server) => crate::serve(source),
        #[cfg(not(unix))]
        Some(Command::Stop { .. } | Command::Server) => Err(io::Error::other(
            "A background workspace requires Unix sockets",
        )),
        _ if args.standalone => crate::standalone(source),
        _ => crate::shared(source),
    }
}

fn doctor(source: Source, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "naive {}", env!("CARGO_PKG_VERSION"))?;
    let config = source.load()?;
    match source {
        Source::Bundled => writeln!(out, "[ok] Config · bundled defaults")?,
        Source::Default(path) if !path.exists() => {
            writeln!(
                out,
                "[ok] Config · bundled defaults (no {})",
                path.display()
            )?;
        }
        Source::Default(path) | Source::Explicit(path) => {
            writeln!(out, "[ok] Config · {}", path.display())?;
        }
    }
    for name in config.backends.names() {
        let backend = config.backends.get(name).expect("registered backend");
        let program = backend
            .program()
            .map_err(|e| io::Error::other(format!("Backend {name} · {e}")))?;
        match program {
            Some(program) => check_program(out, &format!("Backend {name}"), &program)?,
            None => writeln!(out, "[ok] Backend {name} · Lua only")?,
        }
    }
    let shell = env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    check_program(out, "Shell", &shell)?;
    check_program(out, "Neovim", "nvim")?;

    let data = naive_store::data_dir()?;
    if data.try_exists()? && !data.is_dir() {
        return Err(io::Error::other(format!(
            "Expected a data directory · {}",
            data.display()
        )));
    }
    writeln!(out, "[info] Data directory · {}", data.display())?;
    let roots = projects::roots();
    if roots.is_empty() {
        writeln!(out, "[warn] No project roots configured")?;
    }
    for root in roots {
        match root.read_dir() {
            Ok(_) => writeln!(out, "[ok] Projects · {}", root.display())?,
            Err(e) => writeln!(out, "[warn] Projects · {} · {e}", root.display())?,
        }
    }
    Ok(())
}

fn check_program(
    out: &mut impl Write,
    label: &str,
    program: impl AsRef<std::ffi::OsStr>,
) -> io::Result<()> {
    match which::which(program.as_ref()) {
        Ok(path) => writeln!(out, "[ok] {label} · {}", path.display()),
        Err(_) => writeln!(
            out,
            "[warn] {label} · {} not found or not executable",
            program.as_ref().to_string_lossy()
        ),
    }
}
