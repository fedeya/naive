//! Local host. Run the workspace, execute its I/O requests and attach terminals to it.
mod agents;
mod cli;
#[cfg(unix)]
mod daemon;
mod dev;
mod ipc;
mod net;
mod process;
mod projects;
#[cfg(unix)]
mod remote;
mod storage;
mod terminal;
mod workspace;

use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use agents::{Agents, Call};
use naive_backend::Event as BackendEvent;
use naive_client::{App, Command, Effect, Msg, RunId, Setup};
use naive_runtime::{Runtime, config};
use naive_tui::{Appearance, Farewell};
use terminal::{LocalTerminal, TerminalEvent};
use tokio::{
    sync::mpsc,
    task::{JoinHandle, JoinSet},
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
    resolve_workspace_data_dir(source, false)
}

pub(crate) fn prepare_workspace_data_dir(source: &config::Source) -> io::Result<PathBuf> {
    resolve_workspace_data_dir(source, true)
}

fn resolve_workspace_data_dir(source: &config::Source, prepare: bool) -> io::Result<PathBuf> {
    if std::env::var_os("NAIVE_DATA_DIR").is_some_and(|p| !p.is_empty()) {
        return naive_store::data_dir();
    }
    if matches!(source, config::Source::Bundled) {
        #[cfg(unix)]
        {
            let run = daemon::run_dir();
            if prepare {
                daemon::private_run_dir(&run)?;
            }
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
    let farewell = run_standalone(&source, data.path(), restart, shutdown).await?;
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
    run_daemon(&source, &dir, restart, shutdown, lock).await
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

struct WorkspaceHost {
    app: App,
    runtime: Runtime,
    processes: process::Processes,
    sockets: net::Net,
    saves: storage::Saves,
    synced: storage::Synced,
    search: naive_store::SearchReader,
    loads: storage::Loads,
    imports: storage::Imports,
    agents: Agents,
    events: mpsc::Receiver<BackendEvent>,
    calls: mpsc::Receiver<Call>,
    control: ipc::Server,
    jobs: JoinSet<Msg>,
    executable: PathBuf,
    writer: JoinHandle<io::Result<()>>,
}

struct OpenedHost {
    host: WorkspaceHost,
    locks: Option<naive_store::Locks>,
    first: Command,
    appearance: Appearance,
}

impl WorkspaceHost {
    async fn open(
        source: &config::Source,
        dir: &Path,
        restart: Option<String>,
        role: naive_runtime::Role,
        processes: process::Processes,
        #[cfg(unix)] lock: Option<&daemon::Lock>,
    ) -> io::Result<OpenedHost> {
        let mut config = source.load_as(role)?;
        let daemon = role == naive_runtime::Role::Daemon;
        if daemon {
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
        let (local, locks) = if daemon {
            storage::LocalWorkspace::open_with_locks(dir).await
        } else {
            storage::open(dir).await.map(|local| (local, None))
        }
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", dir.display())))?;
        let storage::LocalWorkspace {
            mut app,
            first,
            saves,
            search,
            synced,
            writer,
        } = local;
        if daemon {
            app.clear_focus();
        }
        app.keymap = config.keymap;
        app.panels = config.panels;
        app.titles = config.titles;
        app.default_backend = config.backends.default.clone();
        app.option_defaults = config.backends.options.clone();
        let control = ipc::Server::start()?;
        #[cfg(unix)]
        if let Some(lock) = lock {
            config
                .runtime
                .workspace_start(lock.path())
                .map_err(|e| io::Error::other(e.to_string()))?;
        }
        config
            .runtime
            .storage_ready()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let imports = storage::Imports::new(config.backends.providers());
        #[cfg(unix)]
        let opened = match lock {
            Some(lock) => Agents::shared(config.backends, &lock.agents(), dir, &mut app).await?,
            None => Agents::local(config.backends, control.directory.path())?,
        };
        #[cfg(not(unix))]
        let opened = Agents::local(config.backends, Path::new(""))?;
        let (agents, events, calls) = opened;
        if agents.persistent() {
            config
                .runtime
                .keep_agents()
                .map_err(|e| io::Error::other(e.to_string()))?;
        }
        saves.adopted(&app);
        let executable = std::env::current_exe()?;
        let host = Self {
            app,
            runtime: config.runtime,
            processes,
            sockets: net::Net::new(),
            saves,
            synced,
            search,
            loads: storage::Loads::default(),
            imports,
            agents,
            events,
            calls,
            control,
            jobs: JoinSet::new(),
            executable,
            writer,
        };
        Ok(OpenedHost {
            host,
            locks,
            first,
            appearance: config.appearance,
        })
    }

    fn route_message(&mut self, mut msg: Msg) -> Msg {
        loop {
            match self.loads.provider(&mut self.app, &self.saves, msg) {
                storage::Route::Message(msg) => return msg,
                storage::Route::Provider(action) => match self.agents.send(&self.app, action) {
                    Ok(()) => return Msg::Wake,
                    Err(event) => msg = Msg::Agent(*event),
                },
            }
        }
    }

    fn persist(&mut self, persist: bool, settled: Option<RunId>, boundaries: Vec<RunId>) {
        if persist || settled.is_some() || !boundaries.is_empty() {
            self.agents.retain(&self.app);
            let revision = self.saves.record(&self.app, boundaries);
            if let Some(run) = settled {
                self.agents.settle(&self.app, run, revision);
            }
        }
    }

    fn handle_effect(&mut self, effect: Effect, base: &Path) -> Option<Msg> {
        match effect {
            Effect::Discover(id) => {
                self.jobs.spawn_blocking(move || {
                    Msg::Discovered(id, projects::discover(&projects::roots()))
                });
            }
            Effect::Open(id, path) => {
                let base = base.to_owned();
                self.jobs.spawn(async move {
                    Msg::Resolved(
                        id,
                        projects::resolve(&base, &path)
                            .await
                            .map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::Connect(name, _) => {
                self.agents.connect(&name);
            }
            Effect::Search(token, query) => {
                if self.app.storage_failed() {
                    return Some(Msg::Searched(
                        token,
                        Err("Local history storage is unavailable".into()),
                    ));
                }
                let reader = self.search.clone();
                self.jobs.spawn(async move {
                    Msg::Searched(
                        token,
                        reader.search_turns(query).await.map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::Relations(token, _) if self.app.storage_failed() => {
                return Some(Msg::Related(
                    token,
                    Err("Local history storage is unavailable".into()),
                ));
            }
            Effect::Relations(token, naive_client::RelationRequest::Save(relation)) => {
                self.saves.relate(token, relation);
            }
            Effect::Relations(token, naive_client::RelationRequest::Find(query)) => {
                let reader = self.search.clone();
                self.jobs.spawn(async move {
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
                return self
                    .imports
                    .backfill(&self.app, &self.saves, &self.loads, id);
            }
            Effect::Sync(id) => {
                if let Err(reason) = self.imports.sync(&mut self.app, &self.saves, id) {
                    return Some(Msg::HistorySynced(id, Err(reason)));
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
                #[cfg(unix)]
                if let naive_client::Action::Submit(submit) = &mut action {
                    match agent_config(&self.runtime, &self.app, submit.run.session) {
                        Ok(config) => submit.integration = Some(config),
                        Err(error) => {
                            return Some(Msg::Agent(naive_client::AgentEvent::turn(
                                submit.run,
                                naive_client::Change::Finished(naive_client::Outcome::Failed(
                                    format!("Agent configuration · {error}"),
                                )),
                            )));
                        }
                    }
                }
                match self.saves.read(&self.app, &action) {
                    storage::ReadRoute::Queued => {}
                    storage::ReadRoute::Failed(page) => {
                        return Some(Msg::Stored(*page));
                    }
                    storage::ReadRoute::Provider => {
                        if let Err(event) = self.agents.send(&self.app, action) {
                            return Some(Msg::Agent(*event));
                        }
                    }
                }
            }
            Effect::Ui(_) => unreachable!("Lua effects run synchronously"),
            Effect::None
            | Effect::Quit
            | Effect::Restart { .. }
            | Effect::Terminal(..)
            | Effect::CloseTerminal(_) => {}
        }
        None
    }

    fn handle_synced(&mut self, event: storage::SyncEvent) -> Option<Msg> {
        match event {
            storage::SyncEvent::Import(event) => {
                self.imports
                    .handle(&mut self.app, &self.saves, &self.loads, *event)
            }
            storage::SyncEvent::History(load) => {
                match self.loads.advance(&self.app, &self.saves, load) {
                    storage::Route::Message(msg) => Some(msg),
                    storage::Route::Provider(action) => self
                        .agents
                        .send(&self.app, action)
                        .err()
                        .map(|e| Msg::Agent(*e)),
                }
            }
            storage::SyncEvent::Related(token, result) => Some(Msg::Related(token, result)),
            storage::SyncEvent::Committed(revision) => {
                self.agents.committed(&self.app, revision);
                None
            }
        }
    }

    fn handle_tool_call(&mut self, call: Call) -> (bool, Option<Msg>) {
        #[cfg(not(unix))]
        match call {}
        #[cfg(unix)]
        {
            if call.reply.is_closed() {
                return (false, None);
            }
            let before = self.app.organized();
            let result = self
                .runtime
                .call_tool(&mut self.app, call.session, &call.name, call.args);
            let organized = self.app.organized() != before;
            if organized {
                self.saves.queue(&self.app);
            }
            let wake = match result {
                Ok(naive_runtime::ToolReply::Later(request)) => {
                    self.runtime
                        .finish_tool(&mut self.app, request, move |result| {
                            let _ = call.reply.send(result);
                        });
                    Some(Msg::Wake)
                }
                Ok(naive_runtime::ToolReply::Program(spec)) => {
                    tokio::spawn(process::tool(spec, call.reply));
                    None
                }
                Ok(naive_runtime::ToolReply::Value(value)) => {
                    let _ = call.reply.send(Ok(value));
                    None
                }
                Err(error) => {
                    let _ = call.reply.send(Err(error.to_string()));
                    None
                }
            };
            (organized, wake)
        }
    }

    /// Give providers a short chance to record the interruption before closing
    /// their transports. Preserve acknowledgements that arrive during shutdown.
    async fn interrupt(&mut self) {
        for session in self.app.sessions() {
            if let Some(turn) = session.active_turn() {
                let _ = self
                    .agents
                    .send(&self.app, naive_client::Action::Interrupt(turn.id));
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            while self
                .app
                .sessions()
                .iter()
                .any(|s| s.active_turn().is_some())
            {
                match self.events.recv().await {
                    Some(BackendEvent::Agent(event)) => {
                        let msg = Msg::Agent(event);
                        let runs = storage::boundaries(&self.app, &msg);
                        self.app.update(msg);
                        if !runs.is_empty() {
                            self.saves.record(&self.app, runs);
                        }
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        })
        .await;
    }

    async fn finish_storage_and_agents(self, keep_agents: bool) -> io::Result<()> {
        let Self {
            app,
            runtime,
            processes,
            sockets,
            saves,
            synced,
            search,
            loads,
            imports,
            mut agents,
            events,
            calls,
            control,
            jobs,
            executable: _,
            writer,
        } = self;
        drop((
            runtime, processes, sockets, saves, synced, search, loads, imports, events, calls,
            control, jobs,
        ));
        let saved = writer.await?;
        if saved.is_ok() {
            agents.committed(&app, u64::MAX);
        }
        agents.close(keep_agents || saved.is_err()).await;
        saved
    }
}

fn settled_run(msg: &Msg) -> Option<RunId> {
    match msg {
        Msg::Agent(naive_client::AgentEvent::Turn {
            run,
            change: naive_client::Change::Finished(_) | naive_client::Change::Joined(..),
            ..
        }) => Some(*run),
        _ => None,
    }
}

pub(crate) fn apply_interactive_requests(
    app: &mut App,
    runtime: &mut Runtime,
    processes: &mut process::Processes,
    sockets: &mut net::Net,
    terminal: &mut LocalTerminal,
) {
    apply_io(runtime, processes, sockets, terminal.directory());
    apply_clipboard(app, runtime, terminal);
}

fn apply_io(
    runtime: &mut Runtime,
    processes: &mut process::Processes,
    sockets: &mut net::Net,
    base: &Path,
) {
    for request in runtime.process_requests() {
        processes.apply(request, base);
    }
    for request in runtime.net_requests() {
        sockets.apply(request);
    }
}

fn apply_clipboard(app: &mut App, runtime: &mut Runtime, terminal: &mut LocalTerminal) {
    if let Some(text) = runtime.take_clipboard()
        && let Err(reason) = terminal.copy(&text)
    {
        app.notify(format!("Could not copy · {reason}"));
    }
    for (id, scroll) in runtime.take_terminal_scrolls() {
        terminal.tui_mut().scroll_terminal(app, id, scroll);
    }
}

#[derive(Default)]
struct RestartWait(Option<(Option<String>, Instant)>);

impl RestartWait {
    fn start(&mut self, data: Option<String>) {
        self.0 = Some((data, Instant::now() + PATIENCE));
    }
    async fn deadline(&self) {
        match &self.0 {
            Some((_, at)) => sleep_until(*at).await,
            None => std::future::pending().await,
        }
    }
    fn check(
        &mut self,
        host: &WorkspaceHost,
        attached: bool,
    ) -> Option<Result<Option<String>, String>> {
        let (data, deadline) = self.0.as_mut()?;
        if !attached {
            self.0 = None;
            return None;
        }
        let turns = if host.agents.persistent() {
            0
        } else {
            turns(&host.app)
        };
        let result = match describe(&host.app, host.processes.len(), turns) {
            None => Ok(data.take()),
            Some(_) if *deadline > Instant::now() && describe(&host.app, 0, turns).is_none() => {
                return None;
            }
            Some(work) => Err(format!("Cannot restart · {work} still running")),
        };
        self.0 = None;
        Some(result)
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "Keep each incoming message on the stack instead of allocating per agent delta"
)]
enum HostEvent<T> {
    Update { message: Option<Msg>, redraw: bool },
    Control(ipc::Request),
    Local(T),
}

impl WorkspaceHost {
    fn step(
        &mut self,
        msg: Msg,
        base: &Path,
        hub: Option<&mut workspace::Hub>,
    ) -> naive_runtime::Update {
        let mut msg = self.route_message(msg);
        let boundaries = storage::boundaries(&self.app, &msg);
        let settled = settled_run(&msg);
        if let Some(hub) = hub {
            hub.before(&self.app, &mut msg);
        }
        let update = self.runtime.update(&mut self.app, msg);
        self.persist(update.persist, settled, boundaries);
        apply_io(
            &mut self.runtime,
            &mut self.processes,
            &mut self.sockets,
            base,
        );
        update
    }

    async fn next_host_event<T>(
        &mut self,
        restart: &RestartWait,
        local: impl AsyncFnOnce(&mut App) -> io::Result<T>,
    ) -> io::Result<HostEvent<T>> {
        let timer = self.runtime.next_timer().map(Instant::from_std);
        let mut redraw = false;
        let message = tokio::select! {
            message = self.runtime.worker_ready() => Some(message),
            _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => Some(Msg::Timer),
            _ = restart.deadline() => None,
            event = self.imports.next() => self.imports.handle(&mut self.app, &self.saves, &self.loads, event),
            _ = self.saves.closed(), if !self.app.storage_failed() => Some(Msg::StorageFailed),
            Some(event) = self.synced.recv() => self.handle_synced(event),
            Some(result) = self.jobs.join_next(), if !self.jobs.is_empty() => Some(result?),
            (id, event) = self.processes.next() => Some(Msg::Process(id, event)),
            (id, event) = self.sockets.next() => Some(Msg::Net(id, event)),
            Some(event) = self.events.recv() => Some(self.agents.message(&mut self.app, event)),
            Some(call) = self.calls.recv() => {
                let (organized, wake) = self.handle_tool_call(call);
                redraw = organized;
                wake
            }
            Some(request) = self.control.requests.recv() => return Ok(HostEvent::Control(request)),
            event = local(&mut self.app) => return Ok(HostEvent::Local(event?)),
        };
        Ok(HostEvent::Update { message, redraw })
    }

    async fn force_restart(&mut self) {
        if !self.agents.persistent() {
            self.interrupt().await;
        }
        self.saves.queue(&self.app);
    }
}

enum StandaloneEnding {
    Stop,
    Restart(Option<String>),
}

async fn run_standalone(
    source: &config::Source,
    dir: &Path,
    restart: Option<String>,
    shutdown: impl Future<Output = io::Result<()>>,
) -> io::Result<Option<Farewell>> {
    let (processes, jobs) = process::Processes::interactive();
    let OpenedHost {
        mut host,
        first,
        appearance,
        ..
    } = WorkspaceHost::open(
        source,
        dir,
        restart,
        naive_runtime::Role::Combined,
        processes,
        #[cfg(unix)]
        None,
    )
    .await?;
    let mut terminal = LocalTerminal::open(appearance, jobs)?;
    let executable = host.executable.clone();
    let result = tokio::select! {
        result = shutdown => result.map(|()| StandaloneEnding::Stop),
        result = standalone_loop(&mut host, &mut terminal, first) => result,
    };
    terminal.close().await;
    host.imports.close().await;
    let keep = matches!(result, Ok(StandaloneEnding::Restart(_)));
    host.finish_storage_and_agents(keep).await?;
    match result? {
        StandaloneEnding::Stop => Ok(None),
        StandaloneEnding::Restart(data) => Ok(Some(Farewell::Restart(executable, data))),
    }
}

async fn standalone_loop(
    host: &mut WorkspaceHost,
    terminal: &mut LocalTerminal,
    first: Command,
) -> io::Result<StandaloneEnding> {
    let (terminal_tx, mut terminal_rx) = mpsc::channel(64);
    let mut quit_armed = None;
    let mut restart = RestartWait::default();
    let mut frames = Frames::default();
    let mut queued = std::collections::VecDeque::new();
    let mut msg = Msg::Command(first);
    loop {
        let immediate = !matches!(
            msg,
            Msg::Agent(_) | Msg::Process(..) | Msg::Net(..) | Msg::Worker(_) | Msg::Timer
        );
        let command = matches!(msg, Msg::Command(_));
        let update = host.step(msg, terminal.directory(), None);
        if command && host.app.float().is_none() && !update.effects.contains(&Effect::Quit) {
            quit_armed = None;
        }
        if update.redraw {
            frames.request(Instant::now(), immediate);
        }
        apply_clipboard(&mut host.app, &mut host.runtime, terminal);
        for effect in update.effects {
            match effect {
                Effect::Restart { force, data } => {
                    if !cfg!(unix) || !host.executable.is_file() {
                        host.app.notify("Cannot restart this executable".into());
                    } else if host.app.storage_failed() || !terminal.is_attached() {
                    } else if force {
                        host.app.notify("Restarting Naive…".into());
                        terminal.draw(&mut host.app, &mut host.runtime)?;
                        host.force_restart().await;
                        return Ok(StandaloneEnding::Restart(data));
                    } else {
                        restart.start(data);
                    }
                }
                Effect::Quit if !host.app.terminals().is_empty() => {
                    let now = Instant::now();
                    if quit_armed.is_some_and(|deadline| deadline > now) {
                        return Ok(StandaloneEnding::Stop);
                    }
                    quit_armed = Some(now + Duration::from_secs(3));
                    host.app
                        .notify("Live terminals · quit again within 3s to stop them".into());
                    frames.request(now, true);
                }
                Effect::Quit => return Ok(StandaloneEnding::Stop),
                Effect::CloseTerminal(id) => terminal.tui().close_terminal(id),
                Effect::Terminal(spec, placement) => terminal.tui_mut().open_terminal(
                    &mut host.app,
                    spec,
                    placement,
                    host.control.path.as_deref(),
                    terminal_tx.clone(),
                ),
                effect => {
                    if let Some(next) = host.handle_effect(effect, terminal.directory()) {
                        queued.push_back(next);
                    }
                }
            }
        }
        if let Some(next) = queued.pop_front() {
            msg = next;
            continue;
        }
        if let Some(event) = host.runtime.next_local_completion() {
            msg = Msg::Agent(event);
            continue;
        }
        msg = loop {
            match restart.check(host, terminal.is_attached()) {
                Some(Ok(data)) => return Ok(StandaloneEnding::Restart(data)),
                Some(Err(reason)) => {
                    host.app.notify(reason);
                    frames.request(Instant::now(), true);
                }
                None => {}
            }
            if frames.take_due(Instant::now()) {
                let reading = |app: &App| app.current().and_then(|s| app.anchor(s.id));
                let before = reading(&host.app);
                terminal.draw(&mut host.app, &mut host.runtime)?;
                if before != reading(&host.app) {
                    host.saves.queue(&host.app);
                }
            }
            let event = host.next_host_event(&restart, async |app| {
                let preparing = app.current().is_some_and(|s| matches!(s.setup, Some(Setup::Running { .. })));
                tokio::select! {
                    _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => Ok(None),
                    _ = sleep(Duration::from_secs(1)), if preparing => Ok(Some(TerminalEvent::Redraw)),
                    Some(output) = terminal_rx.recv() => {
                        let mut dirty = terminal.tui_mut().terminal_output(app, output);
                        for _ in 0..31 {
                            let Ok(more) = terminal_rx.try_recv() else { break; };
                            dirty |= terminal.tui_mut().terminal_output(app, more);
                        }
                        if dirty { frames.request(Instant::now(), false); }
                        Ok(None)
                    }
                    event = terminal.next(app, false) => event.map(Some),
                }
            }).await?;
            match event {
                HostEvent::Update { message, redraw } => {
                    if redraw {
                        frames.request(Instant::now(), true);
                    }
                    if let Some(message) = message {
                        break message;
                    }
                }
                HostEvent::Control(request) => {
                    if let Some(cmd) =
                        request.apply(terminal.tui(), &mut host.app, &mut host.runtime)
                    {
                        break Msg::Command(cmd);
                    }
                    frames.request(Instant::now(), true);
                }
                HostEvent::Local(None) => {
                    let events = terminal.tui_mut().terminal_events(&host.app);
                    if !events.is_empty() {
                        break Msg::Terminal(events);
                    }
                }
                HostEvent::Local(Some(event)) => match event {
                    TerminalEvent::Command(command) => break Msg::Command(command),
                    TerminalEvent::Redraw => frames.request(Instant::now(), true),
                    TerminalEvent::Closed => return Ok(StandaloneEnding::Stop),
                },
            }
        };
    }
}

/// Why the shared daemon closes. Only a restart leaves agents running.
#[cfg(unix)]
enum DaemonEnding {
    Stop,
    Restart,
}

#[cfg(unix)]
async fn run_daemon(
    source: &config::Source,
    dir: &Path,
    restart: Option<String>,
    shutdown: impl Future<Output = io::Result<()>>,
    lock: daemon::Lock,
) -> io::Result<()> {
    let OpenedHost {
        mut host, locks, ..
    } = WorkspaceHost::open(
        source,
        dir,
        restart,
        naive_runtime::Role::Daemon,
        process::Processes::new(),
        Some(&lock),
    )
    .await?;
    let mut server = workspace::Server::open(&lock, locks)?;
    let result = tokio::select! {
        result = shutdown => result.map(|()| DaemonEnding::Stop),
        result = daemon_loop(&mut host, &mut server) => result,
    };
    host.imports.close().await;
    server.close().await;
    let keep = matches!(result, Ok(DaemonEnding::Restart));
    let saved = host.finish_storage_and_agents(keep).await;
    drop(lock);
    saved?;
    result.map(drop)
}

#[cfg(unix)]
async fn daemon_loop(
    host: &mut WorkspaceHost,
    server: &mut workspace::Server,
) -> io::Result<DaemonEnding> {
    let mut restart = RestartWait::default();
    let mut ownership: Option<tokio::time::Interval> = None;
    let mut queued = std::collections::VecDeque::new();
    let mut msg = Msg::Timer;
    loop {
        let update = host.step(msg, Path::new("."), Some(&mut server.hub));
        let restart_request = server
            .hub
            .restart
            .take()
            .map(|(force, data)| Effect::Restart { force, data });
        for effect in update.effects.into_iter().chain(restart_request) {
            match effect {
                Effect::Restart { force, data } => {
                    if !host.executable.is_file() {
                        host.app.notify("Cannot restart this executable".into());
                    } else if host.app.storage_failed() || !server.hub.attached() {
                    } else if force {
                        host.force_restart().await;
                        server.hub.broadcast(&naive_protocol::DaemonEvent::Restart(
                            naive_protocol::HostPath(host.executable.clone()),
                            data,
                        ));
                        return Ok(DaemonEnding::Restart);
                    } else {
                        restart.start(data);
                    }
                }
                effect => {
                    if matches!(effect, Effect::Agent(naive_client::Action::Submit(_))) {
                        server.hub.publish(&mut host.app, &mut host.runtime);
                    }
                    if let Some(next) = host.handle_effect(effect, Path::new(".")) {
                        queued.push_back(next);
                    }
                }
            }
        }
        if let Some(next) = queued.pop_front() {
            msg = next;
            continue;
        }
        if server.hub.publish(&mut host.app, &mut host.runtime) {
            msg = Msg::Timer;
            continue;
        }
        if let Some(event) = host.runtime.next_local_completion() {
            msg = Msg::Agent(event);
            continue;
        }
        msg = loop {
            match restart.check(host, server.hub.attached()) {
                Some(Ok(data)) => {
                    server.hub.broadcast(&naive_protocol::DaemonEvent::Restart(
                        naive_protocol::HostPath(host.executable.clone()),
                        data,
                    ));
                    return Ok(DaemonEnding::Restart);
                }
                Some(Err(reason)) => server
                    .hub
                    .broadcast(&naive_protocol::DaemonEvent::Notice(reason)),
                None => {}
            }
            let idle = !is_running(&host.app, 0)
                && !host.processes.active()
                && host.jobs.is_empty()
                && !host.runtime.keep_alive()
                && !host.sockets.keep_alive();
            if server.finished(idle) {
                return Ok(DaemonEnding::Stop);
            }
            let watch_ownership =
                server.hub.attached() && (host.app.has_external_locks() || server.hub.has_locked());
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
            let event = host
                .next_host_event(&restart, async |_| {
                    let Some(interval) = &mut ownership else {
                        return Ok(Some(server.next_event().await));
                    };
                    tokio::select! {
                        _ = interval.tick() => Ok(None),
                        incoming = server.next_event() => Ok(Some(incoming)),
                    }
                })
                .await?;
            match event {
                HostEvent::Update { message, .. } => {
                    if let Some(message) = message {
                        break message;
                    }
                }
                HostEvent::Control(request) => server.hub.window(request),
                HostEvent::Local(None) => server.hub.scan_ownership(&host.app).await,
                HostEvent::Local(Some(incoming)) => match incoming {
                    workspace::ServerEvent::Peer(input) => {
                        let work = running(&host.app, host.processes.len());
                        match server
                            .hub
                            .input(
                                *input,
                                &mut host.app,
                                &mut host.runtime,
                                &mut host.agents,
                                host.control.path.clone(),
                                work,
                            )
                            .await
                        {
                            workspace::InputOutcome::Stop => return Ok(DaemonEnding::Stop),
                            workspace::InputOutcome::Dirty => {
                                host.agents.retain(&host.app);
                                host.saves.queue(&host.app);
                            }
                            workspace::InputOutcome::Unchanged => {}
                        }
                        break Msg::Timer;
                    }
                    workspace::ServerEvent::Output(id, event) => {
                        server.hub.output(id, event, &mut host.app);
                        if server.hub.drop_failed(&mut host.runtime) {
                            break Msg::Timer;
                        }
                    }
                    workspace::ServerEvent::Accepted => {}
                },
            }
        };
    }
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
