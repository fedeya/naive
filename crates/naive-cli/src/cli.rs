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
    after_help = "Run without a command to open the workspace. Each terminal has its own view."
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

    #[arg(long, hide = true, require_equals = true)]
    restart_data: Option<String>,

    #[arg(long, hide = true, require_equals = true)]
    restart_clean: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Drive an isolated, replayable workspace without a terminal or providers.
    Dev(crate::dev::Args),
    /// Open a local UI for a shared daemon.
    Connect {
        /// Paired name or [transport:]address[:port].
        host: String,
        /// Use the legacy SSH terminal with this remote executable.
        #[arg(long, value_name = "PATH")]
        remote_bin: Option<String>,
    },
    #[cfg(unix)]
    #[command(hide = true, subcommand)]
    Remote(crate::remote::Command),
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
    #[command(hide = true, alias = "daemon")]
    Server,
    /// Host the agents of a workspace.
    #[cfg(unix)]
    #[command(hide = true)]
    Agents {
        socket: PathBuf,
        #[arg(long)]
        data: Option<PathBuf>,
    },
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
    if args.clean && args.config.is_some() {
        Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "--clean cannot be used with --config <FILE>",
            )
            .exit();
    }
    if matches!(args.command, Some(Command::Connect { .. })) && args.standalone {
        Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "--standalone cannot be used with connect",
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
        Some(Command::Remote(cmd)) => crate::remote::run(cmd),
        #[cfg(unix)]
        Some(Command::Connect {
            host,
            remote_bin: None,
        }) => crate::remote::connect(source, host),
        Some(Command::Connect { host, remote_bin }) => {
            ssh(&host, remote_bin.as_deref().unwrap_or("naive"), source)
        }
        #[cfg(unix)]
        Some(Command::Mcp) => naive_mcp::proxy(),
        #[cfg(unix)]
        Some(Command::Agents { socket, data }) => crate::agents::serve(socket, data),
        Some(Command::Dev(cmd)) => crate::dev::run(source, cmd),
        Some(Command::Doctor) => doctor(source, &mut io::stdout().lock()),
        #[cfg(unix)]
        Some(Command::Stop { force }) => {
            println!("{}", crate::daemon::stop(&source, force)?);
            Ok(())
        }
        #[cfg(unix)]
        Some(Command::Server) => crate::serve(source, args.restart_data),
        #[cfg(not(unix))]
        Some(Command::Stop { .. } | Command::Server) => Err(io::Error::other(
            "A background workspace requires Unix sockets",
        )),
        _ if args.standalone => crate::standalone(source, args.restart_data, args.restart_clean),
        _ => crate::shared(source, args.restart_data),
    }
}

fn ssh(host: &str, binary: &str, source: Source) -> io::Result<()> {
    crate::require_terminal()?;
    let quote = |path: &str| format!("'{}'", path.replace('\'', "'\\''"));
    let mut remote = quote(binary);
    if matches!(source, Source::Bundled) {
        remote.push_str(" --clean");
    } else if let Source::Explicit(path) = source {
        let path = path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Remote paths must be UTF-8")
        })?;
        remote.push_str(&format!(" --config={}", quote(path)));
    }

    let mut ssh = std::process::Command::new("ssh");
    ssh.args(["-t", "--", host, &remote]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = ssh.exec();
        Err(io::Error::new(
            error.kind(),
            format!("Cannot start ssh: {error}"),
        ))
    }
    #[cfg(not(unix))]
    {
        let status = ssh.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("ssh exited with {status}")))
        }
    }
}

fn doctor(source: Source, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "naive {}", env!("CARGO_PKG_VERSION"))?;
    let config = source.load()?;
    match &source {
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
    let lua_error = |e: mlua::Error| io::Error::other(e.to_string());
    let mut replaced = config.runtime.replacements().map_err(lua_error)?;
    for name in config.backends.names() {
        let backend = config
            .backends
            .get(name)
            .ok_or_else(|| io::Error::other(format!("Unknown backend {name}")))?;
        let program = backend
            .program()
            .map_err(|e| io::Error::other(format!("Backend {name} · {e}")))?;
        match program {
            Some(program) => check_program(out, &format!("Backend {name}"), &program)?,
            None => writeln!(out, "[ok] Backend {name} · Lua only")?,
        }
        for (module, file) in backend.replacements().map_err(lua_error)? {
            replaced
                .entry(module)
                .and_modify(|shared| shared.used |= file.used)
                .or_insert(file);
        }
    }
    for (module, file) in replaced {
        let path = file.path.display();
        if file.used {
            writeln!(out, "[warn] Module {module} · replaced by {path}")?;
        } else {
            writeln!(
                out,
                "[warn] Module {module} · already loaded before init.lua added {path}"
            )?;
        }
    }
    let shell = env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    check_program(out, "Shell", &shell)?;
    let editor = ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(|key| env::var(key).ok())
        .find(|s| !s.trim().is_empty());
    if let Some(program) = editor.as_deref().and_then(|s| s.split_whitespace().next()) {
        check_program(out, "Editor", program)?;
    } else {
        check_program(out, "Neovim", "nvim")?;
    }

    let data = crate::workspace_data_dir(&source)?;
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
