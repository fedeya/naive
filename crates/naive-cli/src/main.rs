//! Local host. Run the workspace, execute its I/O requests and attach terminals to it.
mod agents;
mod attach;
mod cli;
#[cfg(unix)]
mod daemon;
mod dev;
mod ipc;
mod net;
mod process;
mod projects;
mod protocol;
#[cfg(unix)]
mod remote;
mod server;
mod storage;
mod workspace;

use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use agents::{Agents, Call};
use naive_backend::Event as BackendEvent;
use naive_client::{App, Command, Effect, Msg, Setup};
use naive_runtime::{Runtime, config};
use naive_tui::{Farewell, Tui};
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Duration, Instant, sleep, sleep_until},
};

fn main() -> ExitCode {
    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("naive: {error}");
            ExitCode::FAILURE
        }
    }
}

fn require_terminal() -> io::Result<()> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        return Ok(());
    }
    Err(io::Error::other("Naive requires an interactive terminal"))
}

/// Attach this terminal to the shared workspace, starting it when necessary.
#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn shared(source: config::Source, restart: Option<String>) -> io::Result<()> {
    require_terminal()?;
    let executable = std::env::current_exe()?;
    let farewell = daemon::attach(&source, restart.as_deref()).await?;
    finish(&executable, farewell, None)
}

#[cfg(not(unix))]
fn shared(source: config::Source, restart: Option<String>) -> io::Result<()> {
    standalone(source, restart, None)
}

struct EphemeralDir {
    path: PathBuf,
    name: String,
}

impl EphemeralDir {
    fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for EphemeralDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn ephemeral_dir(root: &Path, prefix: &str, reuse: Option<&str>) -> io::Result<EphemeralDir> {
    if let Some(name) = reuse {
        let single_normal = matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [std::path::Component::Normal(_)]
        );
        if !name.starts_with(prefix) || !single_normal {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid temporary workspace directory",
            ));
        }
        let path = root.join(name);
        let info = std::fs::symlink_metadata(&path)?;
        #[cfg(unix)]
        let valid = {
            use std::os::unix::fs::MetadataExt;
            info.is_dir()
                && info.uid() == rustix::process::getuid().as_raw()
                && info.mode() & 0o077 == 0
        };
        #[cfg(not(unix))]
        let valid = info.is_dir();
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid temporary workspace directory · {}", path.display()),
            ));
        }
        return Ok(EphemeralDir {
            path,
            name: name.to_owned(),
        });
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir_in(root)?;
    let path = dir.keep();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("Invalid temporary workspace directory"))?
        .to_owned();
    Ok(EphemeralDir { path, name })
}

pub(crate) fn workspace_data_dir(source: &config::Source) -> io::Result<PathBuf> {
    if std::env::var_os("NAIVE_DATA_DIR").is_some_and(|p| !p.is_empty()) {
        return naive_store::data_dir();
    }
    if matches!(source, config::Source::Bundled) {
        #[cfg(unix)]
        return Ok(daemon::run_dir().join("clean"));
        #[cfg(not(unix))]
        return Ok(std::env::temp_dir().join("naive-clean"));
    }
    naive_store::data_dir()
}

pub(crate) fn prepare_workspace_data_dir(source: &config::Source) -> io::Result<PathBuf> {
    if std::env::var_os("NAIVE_DATA_DIR").is_some_and(|p| !p.is_empty()) {
        return naive_store::data_dir();
    }
    if matches!(source, config::Source::Bundled) {
        #[cfg(unix)]
        {
            let run = daemon::run_dir();
            daemon::private_run_dir(&run)?;
            return Ok(run.join("clean"));
        }
        #[cfg(not(unix))]
        return Ok(std::env::temp_dir().join("naive-clean"));
    }
    naive_store::data_dir()
}

enum StandaloneDir {
    Persistent(PathBuf),
    Ephemeral(EphemeralDir),
}

impl StandaloneDir {
    fn path(&self) -> &Path {
        match self {
            Self::Persistent(path) => path,
            Self::Ephemeral(dir) => &dir.path,
        }
    }

    fn restart_clean(&self) -> Option<&str> {
        match self {
            Self::Persistent(_) => None,
            Self::Ephemeral(dir) => Some(dir.name()),
        }
    }
}

fn prepare_standalone_data_dir(
    source: &config::Source,
    restart_clean: Option<&str>,
) -> io::Result<StandaloneDir> {
    if std::env::var_os("NAIVE_DATA_DIR").is_some_and(|p| !p.is_empty()) {
        return Ok(StandaloneDir::Persistent(naive_store::data_dir()?));
    }
    if matches!(source, config::Source::Bundled) {
        #[cfg(unix)]
        {
            let run = daemon::run_dir();
            daemon::private_run_dir(&run)?;
            return Ok(StandaloneDir::Ephemeral(ephemeral_dir(
                &run,
                "clean-",
                restart_clean,
            )?));
        }
        #[cfg(not(unix))]
        {
            let root = std::env::temp_dir();
            return Ok(StandaloneDir::Ephemeral(ephemeral_dir(
                &root,
                "naive-clean-",
                restart_clean,
            )?));
        }
    }
    Ok(StandaloneDir::Persistent(naive_store::data_dir()?))
}

/// Run a separate workspace that lasts as long as this terminal.
#[tokio::main(flavor = "current_thread")]
async fn standalone(
    source: config::Source,
    restart: Option<String>,
    restart_clean: Option<String>,
) -> io::Result<()> {
    require_terminal()?;
    let executable = std::env::current_exe()?;
    let data = prepare_standalone_data_dir(&source, restart_clean.as_deref())?;
    let shutdown = signals()?;
    let (server, client) = tokio::io::duplex(1 << 16);
    let (processes, jobs) = process::Processes::interactive();
    let (ended, farewell) = tokio::join!(
        run(
            &source,
            data.path(),
            restart,
            shutdown,
            server::Listener::Once(Some(server)),
            processes
        ),
        attach::attach(client, jobs, std::future::pending()),
    );
    ended?;
    let farewell = farewell?;
    match farewell {
        Some(restart @ Farewell::Restart(..)) => finish(&executable, restart, data.restart_clean()),
        _ => Ok(()),
    }
}

fn finish(executable: &Path, farewell: Farewell, restart_clean: Option<&str>) -> io::Result<()> {
    match farewell {
        Farewell::Bye(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            Ok(())
        }
        Farewell::Restart(path, data) => {
            if path != executable {
                return Err(io::Error::other(
                    "Workspace restarted from a different executable",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let mut command = std::process::Command::new(executable);
                command.args(std::env::args_os().skip(1).filter(|arg| {
                    let bytes = arg.as_encoded_bytes();
                    !bytes.starts_with(b"--restart-data=")
                        && !bytes.starts_with(b"--restart-clean=")
                }));
                if let Some(data) = data {
                    command.arg(format!("--restart-data={data}"));
                }
                if let Some(name) = restart_clean {
                    command.arg(format!("--restart-clean={name}"));
                }
                Err(command.exec())
            }
            #[cfg(not(unix))]
            {
                let _ = (data, restart_clean);
                Err(io::Error::other("Restart requires Unix"))
            }
        }
    }
}

/// Host the workspace for `naive` clients. Started by the first of them.
#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn serve(source: config::Source, restart: Option<String>) -> io::Result<()> {
    let _ = rustix::process::setsid();
    let shutdown = signals()?;
    let dir = prepare_workspace_data_dir(&source)?;
    let Some(lock) = daemon::lock(&dir, &source).await? else {
        return Ok(());
    };
    run(
        &source,
        &dir,
        restart,
        shutdown,
        server::Listener::Shared(lock),
        process::Processes::new(),
    )
    .await
}

#[cfg(unix)]
fn signals() -> io::Result<impl Future<Output = io::Result<()>>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => Ok(()),
            _ = terminate.recv() => Ok(()),
        }
    })
}

#[cfg(not(unix))]
fn signals() -> io::Result<impl Future<Output = io::Result<()>>> {
    Ok(tokio::signal::ctrl_c())
}

async fn run(
    source: &config::Source,
    dir: &Path,
    restart: Option<String>,
    shutdown: impl Future<Output = io::Result<()>>,
    listener: server::Listener,
    processes: process::Processes,
) -> io::Result<()> {
    let shared_mode = !matches!(listener, server::Listener::Once(_));
    let mut config = source.load_as(if shared_mode {
        naive_runtime::Role::Daemon
    } else {
        naive_runtime::Role::Combined
    })?;
    if shared_mode {
        config
            .runtime
            .attach_bridge()
            .map_err(|e| io::Error::other(e.to_string()))?;
    }
    if let Some(data) = restart {
        config
            .runtime
            .restarted(data)
            .map_err(|e| io::Error::other(e.to_string()))?;
    }
    let local = storage::open(dir)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", dir.display())))?;
    let storage::LocalWorkspace {
        mut app,
        first,
        saves,
        search,
        synced,
        writer,
    } = local;
    if shared_mode {
        app.clear_focus();
    }
    app.keymap = config.keymap;
    app.panels = config.panels;
    app.titles = config.titles;
    app.default_backend = config.backends.default.clone();
    app.option_defaults = config.backends.options.clone();
    let control = ipc::Server::start()?;
    #[cfg(unix)]
    let shared = match &listener {
        server::Listener::Shared(lock) => {
            config
                .runtime
                .workspace_start(lock.path())
                .map_err(|e| io::Error::other(e.to_string()))?;
            Some(lock.agents())
        }
        server::Listener::Once(_) => None,
    };
    config
        .runtime
        .storage_ready()
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut imports = storage::Imports::new(config.backends.providers());
    let (mut connections, mut tui) = server::Connections::open(listener, control.path.clone())?;
    tui.appearance = config.appearance;
    #[cfg(unix)]
    let opened = match shared {
        Some(prefix) => Agents::shared(config.backends, &prefix, dir, &mut app).await?,
        None => Agents::local(config.backends, control.directory.path())?,
    };
    #[cfg(not(unix))]
    let opened = Agents::local(config.backends, Path::new(""))?;
    let (mut agents, events, calls) = opened;
    if agents.persistent() {
        config
            .runtime
            .keep_agents()
            .map_err(|e| io::Error::other(e.to_string()))?;
    }
    let result = tokio::select! {
        result = shutdown => result.map(|()| Ending::Stop),
        result = event_loop(&mut tui, &mut app, (config.runtime, first,processes), (saves, synced, search), &mut imports, &mut agents, (events, calls), control, &mut connections) => result,
    };
    imports.close().await;
    drop(tui);
    connections.close().await;
    let saved = writer.await?;
    if saved.is_ok() {
        agents.committed(&app, u64::MAX);
    }
    agents
        .close(matches!(result, Ok(Ending::Restart)) || saved.is_err())
        .await;
    saved?;
    result.map(drop)
}

/// Why the workspace closes. Only a restart leaves agents running.
enum Ending {
    Stop,
    Restart,
}

/// Give providers a short chance to record the interruption before closing
/// their transports. Preserve acknowledgements that arrive during shutdown.
async fn interrupt(
    saves: &storage::Saves,
    app: &mut App,
    agents: &mut Agents,
    events: &mut mpsc::Receiver<BackendEvent>,
) {
    for session in app.sessions() {
        if let Some(turn) = session.active_turn() {
            let _ = agents.send(app, naive_client::Action::Interrupt(turn.id));
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        while app.sessions().iter().any(|s| s.active_turn().is_some()) {
            match events.recv().await {
                Some(BackendEvent::Agent(event)) => {
                    let msg = Msg::Agent(event);
                    let runs = storage::boundaries(app, &msg);
                    app.update(msg);
                    if !runs.is_empty() {
                        saves.record(app, runs);
                    }
                }
                Some(_) => {}
                None => break,
            }
        }
    })
    .await;
}

/// How long a restart waits for programs started from Lua. Most only take a
/// moment, such as reading the branch for the status line.
const PATIENCE: Duration = Duration::from_secs(3);

fn turns(app: &App) -> usize {
    let sessions = app.sessions().iter();
    sessions.filter(|s| s.active_turn().is_some()).count()
}

/// Fast allocation-free check for whether any background work is still active.
fn is_running(app: &App, processes: usize) -> bool {
    !app.terminals().is_empty()
        || processes > 0
        || app.sessions().iter().any(|s| s.active_turn().is_some())
}

/// Describe the work in this workspace.
fn running(app: &App, processes: usize) -> Option<String> {
    describe(app, processes, turns(app))
}

fn describe(app: &App, processes: usize, agents: usize) -> Option<String> {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let parts: Vec<_> = [
        count(app.terminals().len(), "terminal", "terminals"),
        count(agents, "agent", "agents"),
        count(processes, "process", "processes"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// Coalesce bursts of background output without capping high-refresh monitors.
const FRAME: Duration = Duration::from_millis(7);

#[derive(Default)]
struct Frames {
    due: Option<Instant>,
}

impl Frames {
    fn request(&mut self, now: Instant, immediate: bool) {
        if immediate {
            self.due = Some(now);
        } else {
            self.due.get_or_insert(now + FRAME);
        }
    }

    fn take_due(&mut self, now: Instant) -> bool {
        self.due.take_if(|due| *due <= now).is_some()
    }
}

#[cfg(unix)]
fn agent_config(
    runtime: &Runtime,
    app: &App,
    id: naive_client::SessionId,
) -> Result<Box<serde_json::Value>, String> {
    let (tools, instructions) = runtime.agent_config(app, id).map_err(|e| e.to_string())?;
    let mut config = serde_json::json!({});
    if let Some(text) = instructions {
        config["instructions"] = text.into();
    }
    if !tools.is_empty() {
        config["tools"] = tools.into();
    }
    Ok(Box::new(config))
}

#[allow(
    clippy::too_many_arguments,
    reason = "The event loop borrows the independent client services"
)]
async fn event_loop(
    tui: &mut Tui,
    app: &mut App,
    (mut runtime, first, mut processes): (Runtime, Command, process::Processes),
    (saves, mut synced, search): (storage::Saves, storage::Synced, naive_store::SearchReader),
    imports: &mut storage::Imports,
    agents: &mut Agents,
    (mut events, mut calls): (mpsc::Receiver<BackendEvent>, mpsc::Receiver<Call>),
    mut control: ipc::Server,
    connections: &mut server::Connections,
) -> io::Result<Ending> {
    let mut jobs = JoinSet::new();
    let executable = std::env::current_exe()?;

    let mut loads = storage::Loads::default();
    saves.adopted(app);
    let mut sockets = net::Net::new();
    let (terminal_tx, mut terminal_rx) = mpsc::channel(64);
    let mut quit_armed = None;
    let mut restart: Option<(Option<String>, Instant)> = None;
    let mut frames = Frames::default();
    let shared = connections.shared();
    let mut ownership: Option<tokio::time::Interval> = None;
    let mut msg = if shared {
        Msg::Timer
    } else {
        Msg::Command(first)
    };
    loop {
        msg = loop {
            match loads.provider(app, &saves, msg) {
                storage::Route::Message(msg) => break msg,
                storage::Route::Provider(action) => match agents.send(app, action) {
                    Ok(()) => break Msg::Wake,
                    Err(event) => msg = Msg::Agent(*event),
                },
            }
        };
        let boundaries = storage::boundaries(app, &msg);
        let immediate = !matches!(
            msg,
            Msg::Agent(_) | Msg::Process(..) | Msg::Net(..) | Msg::Timer
        );
        let command = matches!(msg, Msg::Command(_));

        let settled = match &msg {
            Msg::Agent(naive_client::AgentEvent::Turn {
                run,
                change: naive_client::Change::Finished(_) | naive_client::Change::Joined(..),
                ..
            }) => Some(*run),
            _ => None,
        };
        if shared {
            connections.hub.before(app, &mut msg);
        }
        let update = runtime.update(app, msg);
        if command && app.float().is_none() && !matches!(update.effect, Effect::Quit) {
            quit_armed = None;
        }
        if update.persist || settled.is_some() || !boundaries.is_empty() {
            agents.retain(app);
            let revision = saves.record(app, boundaries);
            if let Some(run) = settled {
                agents.settle(app, run, revision);
            }
        }
        if update.redraw {
            frames.request(Instant::now(), immediate);
        }
        for request in runtime.process_requests() {
            processes.apply(request, tui.directory().unwrap_or(Path::new(".")));
        }
        for request in runtime.net_requests() {
            sockets.apply(request);
        }
        if let Some(text) = runtime.take_clipboard()
            && let Err(reason) = tui.copy(text)
        {
            app.notify(format!("Could not copy · {reason}"));
        }
        let effect = connections
            .hub
            .restart
            .take()
            .map_or(update.effect, |(force, data)| Effect::Restart {
                force,
                data,
            });
        match effect {
            Effect::Restart { force, data } => {
                if !cfg!(unix) || !executable.is_file() {
                    app.notify("Cannot restart this executable".into());
                } else if app.storage_failed() || !(tui.is_attached() || connections.hub.attached())
                {
                } else if force {
                    app.notify("Restarting Naive…".into());
                    tui.draw(app, &mut runtime);
                    if !agents.persistent() {
                        interrupt(&saves, app, agents, &mut events).await;
                    }
                    saves.queue(app);
                    if shared {
                        connections
                            .hub
                            .broadcast(&naive_protocol::DaemonEvent::Restart(
                                naive_protocol::HostPath(executable.clone()),
                                data,
                            ));
                    } else {
                        tui.restart(&executable, data);
                    }
                    return Ok(Ending::Restart);
                } else {
                    restart = Some((data, Instant::now() + PATIENCE));
                }
            }
            Effect::Quit if connections.shared() => {
                tui.detach(
                    running(app, processes.len()).map_or_else(String::new, |work| {
                        format!("Detached · {work} still running")
                    }),
                );
            }
            Effect::Quit if !app.terminals().is_empty() => {
                let now = Instant::now();
                if quit_armed.is_some_and(|deadline| deadline > now) {
                    return Ok(Ending::Stop);
                }
                quit_armed = Some(now + Duration::from_secs(3));
                app.notify("Live terminals · quit again within 3s to stop them".into());
            }
            Effect::Quit => return Ok(Ending::Stop),
            Effect::CloseTerminal(id) => tui.close_terminal(id),
            Effect::Terminal(spec, placement) => tui.open_terminal(
                app,
                spec,
                placement,
                control.path.as_deref(),
                terminal_tx.clone(),
            ),
            Effect::Discover(id) => {
                jobs.spawn_blocking(move || {
                    Msg::Discovered(id, projects::discover(&projects::roots()))
                });
            }
            Effect::Open(id, path) => {
                let base = tui.directory().unwrap_or(Path::new(".")).to_owned();
                jobs.spawn(async move {
                    Msg::Resolved(
                        id,
                        projects::resolve(&base, &path)
                            .await
                            .map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::Connect(name, _) => {
                agents.connect(&name);
            }
            Effect::Search(token, query) => {
                if app.storage_failed() {
                    msg = Msg::Searched(token, Err("Local history storage is unavailable".into()));
                    continue;
                }
                let reader = search.clone();
                jobs.spawn(async move {
                    Msg::Searched(
                        token,
                        reader.search_turns(query).await.map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::Relations(token, _) if app.storage_failed() => {
                msg = Msg::Related(token, Err("Local history storage is unavailable".into()));
                continue;
            }
            Effect::Relations(token, naive_client::RelationRequest::Save(relation)) => {
                saves.relate(token, relation);
            }
            Effect::Relations(token, naive_client::RelationRequest::Find(query)) => {
                let reader = search.clone();
                jobs.spawn(async move {
                    Msg::Related(
                        token,
                        reader
                            .turn_relations(query)
                            .await
                            .map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::Backfill(id) => {
                if let Some(result) = imports.backfill(app, &saves, &loads, id) {
                    msg = result;
                    continue;
                }
            }
            Effect::Sync(id) => {
                if let Err(reason) = imports.sync(app, &saves, id) {
                    msg = Msg::HistorySynced(id, Err(reason));
                    continue;
                }
            }
            #[cfg_attr(
                not(unix),
                allow(
                    unused_mut,
                    reason = "Only the Unix session transport uses this binding"
                )
            )]
            Effect::Agent(mut action) => {
                if shared && matches!(action, naive_client::Action::Submit(_)) {
                    connections.hub.publish(app, &mut runtime);
                }
                #[cfg(unix)]
                if let naive_client::Action::Submit(submit) = &mut action {
                    match agent_config(&runtime, app, submit.run.session) {
                        Ok(config) => submit.integration = Some(config),
                        Err(error) => {
                            msg = Msg::Agent(naive_client::AgentEvent::turn(
                                submit.run,
                                naive_client::Change::Finished(naive_client::Outcome::Failed(
                                    format!("Agent configuration · {error}"),
                                )),
                            ));
                            continue;
                        }
                    }
                }
                match saves.read(app, &action) {
                    storage::ReadRoute::Queued => {}
                    storage::ReadRoute::Failed(page) => {
                        msg = Msg::Stored(*page);
                        continue;
                    }
                    storage::ReadRoute::Provider => {
                        if let Err(event) = agents.send(app, action) {
                            msg = Msg::Agent(*event);
                            continue;
                        }
                    }
                }
            }
            Effect::Ui(_) => unreachable!("Lua effects run synchronously"),
            Effect::None => {}
        }
        if shared && connections.hub.publish(app, &mut runtime) {
            msg = Msg::Timer;
            continue;
        }
        if let Some(event) = runtime.next_local_completion() {
            msg = Msg::Agent(event);
            continue;
        }
        msg = loop {
            if let Some((data, deadline)) = &mut restart {
                let turns = if agents.persistent() { 0 } else { turns(app) };
                let lasting = describe(app, 0, turns);
                let work = describe(app, processes.len(), turns);
                if !(tui.is_attached() || connections.hub.attached()) {
                    restart = None;
                } else if let Some(work) = work {
                    if lasting.is_some() || *deadline <= Instant::now() {
                        let message = format!("Cannot restart · {work} still running");
                        if shared {
                            connections
                                .hub
                                .broadcast(&naive_protocol::DaemonEvent::Notice(message));
                        } else {
                            app.notify(message);
                        }
                        frames.request(Instant::now(), true);
                        restart = None;
                    }
                } else {
                    if shared {
                        connections
                            .hub
                            .broadcast(&naive_protocol::DaemonEvent::Restart(
                                naive_protocol::HostPath(executable.clone()),
                                data.take(),
                            ));
                    } else {
                        tui.restart(&executable, data.take());
                    }
                    return Ok(Ending::Restart);
                }
            }

            let idle = !is_running(app, 0)
                && !processes.active()
                && jobs.is_empty()
                && !runtime.keep_alive()
                && !sockets.keep_alive();
            if connections.finished(tui.is_attached() || connections.hub.attached(), idle) {
                return Ok(Ending::Stop);
            }
            if frames.take_due(Instant::now()) && !shared {
                let reading = |app: &App| app.current().and_then(|s| app.anchor(s.id));
                let before = reading(app);
                tui.draw(app, &mut runtime);
                if before != reading(app) {
                    saves.queue(app);
                }
            }
            let timer = runtime.next_timer().map(Instant::from_std);
            let preparing = app
                .current()
                .is_some_and(|s| matches!(s.setup, Some(Setup::Running { .. })));
            let watch_ownership = shared
                && connections.hub.attached()
                && (app.has_external_locks() || connections.hub.has_locked());
            if watch_ownership {
                if ownership.is_none() {
                    let mut interval = tokio::time::interval_at(
                        Instant::now() + Duration::from_secs(1),
                        Duration::from_secs(1),
                    );
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    ownership = Some(interval);
                }
            } else {
                ownership = None;
            }
            tokio::select! {
                _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => break Msg::Timer,
                _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                _ = sleep_until(restart.as_ref().map_or_else(Instant::now, |r| r.1)), if restart.is_some() => {}
                _ = sleep(Duration::from_secs(1)), if preparing => frames.request(Instant::now(), true),
                event = imports.next() => if let Some(message) = imports.handle(app, &saves, &loads, event) {
                    break message
                },
                _ = async { ownership.as_mut().unwrap().tick().await }, if ownership.is_some() => {
                    connections.hub.refresh_ownership(app);
                }
                incoming = connections.next_input() => match incoming {
                    server::Incoming::Peer(input) => {
                        let mutation = input.mutates();
                        let work = running(app, processes.len());
                        if connections.hub.input(*input, app, &mut runtime, agents, control.path.clone(), work).await {
                            return Ok(Ending::Stop)
                        }
                        if mutation {
                            agents.retain(app);
                            saves.queue(app);
                        }
                        break Msg::Timer
                    }
                    server::Incoming::Output(id, event) => {
                        connections.hub.output(id, event, app);
                        if connections.hub.drop_failed(&mut runtime) {
                            break Msg::Timer
                        }
                    }
                    server::Incoming::Accepted => {}
                    server::Incoming::Stop(stop) => if let Some(work) = running(app,processes.len()).filter(|_| !stop.force) {
                        let _ = stop.refused.send(work);
                    } else {
                        return Ok(Ending::Stop)
                    }
                },
                _ = saves.closed(), if !app.storage_failed() => break Msg::StorageFailed,
                Some(event) = synced.recv() => match event {
                    storage::SyncEvent::Import(event) => if let Some(message) = imports.handle(app, &saves, &loads, *event) {
                        break message
                    },
                    storage::SyncEvent::History(load) => match loads.advance(app, &saves, load) {
                        storage::Route::Message(msg) => break msg,
                        storage::Route::Provider(action) => if let Err(event) = agents.send(app, action) {
                            break Msg::Agent(*event)
                        },
                    },
                    storage::SyncEvent::Related(token, result) => break Msg::Related(token, result),
                    storage::SyncEvent::Committed(revision) => agents.committed(app, revision),
                },
                Some(result) = jobs.join_next(), if !jobs.is_empty() => break result?,
                (id, event) = processes.next() => break Msg::Process(id, event),
                (id, event) = sockets.next() => break Msg::Net(id, event),
                Some(event) = events.recv() => break agents.message(app, event),
                Some(call) = calls.recv() => {
                    #[cfg(not(unix))]
                    match call {}
                    #[cfg(unix)]
                    if !call.reply.is_closed() {
                        let before = app.organized();
                        let result = runtime.call_tool(app, call.session, &call.name, call.args);
                        if app.organized() != before {
                            saves.queue(app);
                            frames.request(Instant::now(), true);
                        }
                        match result {
                            Ok(naive_runtime::ToolReply::Later(request)) => {
                                runtime.finish_tool(app, request, move |result| { let _ = call.reply.send(result); });
                                break Msg::Wake;
                            }
                            Ok(naive_runtime::ToolReply::Program(spec)) => {
                                tokio::spawn(process::tool(spec, call.reply));
                            }
                            Ok(naive_runtime::ToolReply::Value(value)) => { let _ = call.reply.send(Ok(value)); }
                            Err(error) => { let _ = call.reply.send(Err(error.to_string())); }
                        }
                    }
                }
                Some(request) = control.requests.recv() => {
                    if shared{connections.hub.window(request);continue;}
                    if let Some(cmd) = request.apply(tui, app, &mut runtime) {
                        break Msg::Command(cmd);
                    }
                    frames.request(Instant::now(), true);
                }
                Some(output) = terminal_rx.recv() => {
                    let mut dirty = tui.terminal_output(app, output);
                    for _ in 0..31 {
                        let Ok(more) = terminal_rx.try_recv() else {
                            break;
                        };
                        dirty |= tui.terminal_output(app, more);
                    }
                    if dirty {
                        frames.request(Instant::now(), false);
                    }
                    let events = tui.terminal_events(app);
                    if !events.is_empty() {
                        break Msg::Terminal(events);
                    }
                }
                command = tui.next_command(app) => match command {
                    Some(command) => break Msg::Command(command),
                    None => frames.request(Instant::now(), true),
                },
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_output_cannot_postpone_a_frame_and_input_can_advance_it() {
        let start = Instant::now();
        let mut frames = Frames::default();
        let mut paints = vec![];
        for ms in 0..100 {
            let now = start + Duration::from_millis(ms);
            frames.request(now, ms == 21);
            if frames.take_due(now) {
                paints.push(ms);
            }
        }
        assert_eq!(paints, [7, 15, 21, 29, 37, 45, 53, 61, 69, 77, 85, 93]);
    }

    #[test]
    fn ephemeral_dir_reuses_valid_clean_dir_and_rejects_unsafe_names() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let created = ephemeral_dir(root.path(), "clean-", None).unwrap();
        let path = created.path.clone();
        let name = created.name().to_owned();
        std::fs::write(path.join("marker"), "kept").unwrap();
        std::mem::forget(created);

        let reused = ephemeral_dir(root.path(), "clean-", Some(&name)).unwrap();
        assert_eq!(reused.path, path);
        assert_eq!(
            std::fs::read_to_string(path.join("marker")).unwrap(),
            "kept"
        );
        drop(reused);
        assert!(!path.exists());

        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), root.path().join("clean-link")).unwrap();
        for bad in [
            "../escape",
            "other-dir",
            "clean-a/b",
            "clean-missing",
            "clean-link",
        ] {
            let err = ephemeral_dir(root.path(), "clean-", Some(bad))
                .err()
                .unwrap();
            assert!(
                matches!(
                    err.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::NotFound
                ),
                "{bad}: {err:?}"
            );
        }
        assert!(outside.path().exists());
    }
}
