//! Parse before starting Tokio, opening the store or entering raw mode.
use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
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

    #[arg(long, hide = true, require_equals = true)]
    restart_data: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Drive an isolated, replayable workspace without a terminal or providers.
    Dev(crate::dev::Args),
    /// Open the workspace on another computer over SSH.
    ///
    /// Naive runs on the host, where --clean and --config select the
    /// workspace just as they do locally.
    Connect {
        /// SSH alias, host name or [user@]host.
        #[arg(value_hint = ValueHint::Hostname)]
        host: String,
        /// Naive executable on the host. Use an absolute path if it isn't on PATH.
        #[arg(long, default_value = "naive", value_name = "PATH")]
        remote_bin: String,
    },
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
    /// Serve the pages described by the web plugin, which talks over stdio.
    #[command(hide = true)]
    Web {
        #[arg(long)]
        port: u16,
    },
    /// Encrypted connections between computers, driven by the remote plugin.
    #[cfg(unix)]
    #[command(subcommand, hide = true)]
    Remote(Remote),
    /// Check configuration, backend, local tools and paths.
    Doctor,
    /// Write a shell completion script to stdout.
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[cfg(unix)]
#[derive(Subcommand)]
enum Remote {
    /// Let paired computers into the workspace behind a socket.
    Serve {
        #[arg(long)]
        port: u16,
        #[arg(long)]
        socket: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Exchange keys with a computer described on stdin.
    Pair,
    /// Show the workspace of the computer described in NAIVE_REMOTE.
    Attach,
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
    if let Some(Command::Connect { host, remote_bin }) = args.command {
        if args.standalone {
            Cli::command()
                .error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "--standalone cannot be used with connect",
                )
                .exit();
        }
        return connect(&host, &remote_bin, args.clean, args.config.as_deref());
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
        Some(Command::Web { port }) => naive_web::run(&naive_store::data_dir()?, port),
        #[cfg(unix)]
        Some(Command::Remote(command)) => match command {
            Remote::Serve { port, socket, name } => {
                naive_remote::serve(&naive_store::data_dir()?, port, socket, name)
            }
            Remote::Pair => crate::remote::pair(),
            Remote::Attach => crate::remote::attach(),
        },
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
        _ if args.standalone => crate::standalone(source, args.restart_data),
        _ => crate::shared(source, args.restart_data),
    }
}

fn connect(host: &str, binary: &str, clean: bool, config: Option<&Path>) -> io::Result<()> {
    crate::require_terminal()?;
    // SSH passes one command string to the remote shell. Keep paths literal.
    let quote = |path: &str| format!("'{}'", path.replace('\'', "'\\''"));
    let mut remote = quote(binary);
    if clean {
        remote.push_str(" --clean");
    } else if let Some(path) = config {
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
        // Hand the terminal and exit status directly to ssh.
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
