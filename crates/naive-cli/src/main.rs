//! Local host. Run the workspace, execute its I/O requests and attach terminals to it.
mod attach;
mod cli;
#[cfg(unix)]
mod daemon;
mod dev;
mod ipc;
mod process;
mod projects;
mod protocol;
#[cfg(unix)]
mod remote;
mod server;
mod storage;

use std::{
    io::{self, IsTerminal},
    path::Path,
    process::ExitCode,
};

use naive_backend::{Event as BackendEvent, Host};
use naive_client::{App, Command, Effect, Msg, ProcessEvent, ProcessRequest, ProcessResult, Setup};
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
    // On Linux current_exe can point to a deleted inode after a rebuild.
    let executable = std::env::current_exe()?;
    let shutdown = signals()?;
    let farewell = tokio::select! {
        farewell = daemon::attach(&source, restart.as_deref()) => farewell?,
        result = shutdown => return result,
    };
    finish(&executable, farewell)
}

#[cfg(not(unix))]
fn shared(source: config::Source, restart: Option<String>) -> io::Result<()> {
    standalone(source, restart)
}

/// Run a separate workspace that lasts as long as this terminal.
#[tokio::main(flavor = "current_thread")]
async fn standalone(source: config::Source, restart: Option<String>) -> io::Result<()> {
    require_terminal()?;
    // On Linux current_exe can point to a deleted inode after a rebuild.
    let executable = std::env::current_exe()?;
    // Register before entering raw mode, even if the signal arrives during the first draw.
    let shutdown = signals()?;
    let (server, client) = tokio::io::duplex(1 << 16);
    let (ended, farewell) = tokio::join!(
        run(
            &source,
            restart,
            shutdown,
            server::Listener::Once(Some(server))
        ),
        attach::attach(client, false),
    );
    // Without a workspace there was nothing to attach to. Report why.
    ended?;
    match farewell? {
        Some(restart @ Farewell::Restart(..)) => finish(&executable, restart),
        _ => Ok(()),
    }
}

fn finish(executable: &Path, farewell: Farewell) -> io::Result<()> {
    match farewell {
        Farewell::Bye(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            Ok(())
        }
        Farewell::Restart(path, data) => {
            // Never execute a path supplied by the server.
            if path != executable {
                return Err(io::Error::other(
                    "Workspace restarted from a different executable",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let mut command = std::process::Command::new(executable);
                // The previous handoff belongs to this launch only.
                command.args(
                    std::env::args_os()
                        .skip(1)
                        .filter(|arg| !arg.as_encoded_bytes().starts_with(b"--restart-data=")),
                );
                if let Some(data) = data {
                    command.arg(format!("--restart-data={data}"));
                }
                Err(command.exec())
            }
            #[cfg(not(unix))]
            Err(io::Error::other("Restart requires Unix"))
        }
    }
}

/// Host the workspace for `naive` clients. Started by the first of them.
#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn serve(source: config::Source, restart: Option<String>) -> io::Result<()> {
    // Closing the terminal that started this process must not reach it.
    let _ = rustix::process::setsid();
    let shutdown = signals()?;
    let Some(lock) = daemon::lock(&naive_store::data_dir()?, &source).await? else {
        return Ok(()); // Another server won.
    };
    let listener = server::Listener::Shared(lock);
    if let Some(Relaunch(data)) = run(&source, restart, shutdown, listener).await? {
        daemon::relaunch(&source, data.as_deref())?;
    }
    Ok(())
}

/// The workspace restarts and a terminal on another computer was using it. That
/// one cannot start it again, and it may be the only one.
struct Relaunch(Option<String>);

#[cfg(unix)]
fn signals() -> io::Result<impl Future<Output = io::Result<()>>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        loop {
            tokio::select! {
                _ = interrupt.recv() => if attach::lent() { continue },
                _ = terminate.recv() => {}
            }
            return Ok(());
        }
    })
}

#[cfg(not(unix))]
fn signals() -> io::Result<impl Future<Output = io::Result<()>>> {
    Ok(tokio::signal::ctrl_c())
}

async fn run(
    source: &config::Source,
    restart: Option<String>,
    shutdown: impl Future<Output = io::Result<()>>,
    listener: server::Listener,
) -> io::Result<Option<Relaunch>> {
    let config = source.load()?;
    let socket = match &listener {
        #[cfg(unix)]
        server::Listener::Shared(lock) => Some(lock.socket()),
        server::Listener::Once(_) => None,
    };
    config
        .runtime
        .started(socket)
        .map_err(|e| io::Error::other(e.to_string()))?;
    if let Some(data) = restart {
        config
            .runtime
            .restarted(data)
            .map_err(|e| io::Error::other(e.to_string()))?;
    }
    let dir = naive_store::data_dir()?;
    let local = storage::open(&dir)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", dir.display())))?;
    let storage::LocalWorkspace {
        mut app,
        first,
        saves,
        synced,
        writer,
    } = local;
    app.keymap = config.keymap;
    app.panels = config.panels;
    app.title_model = config.title_model;
    app.default_backend = config.backends.default.clone();
    app.option_defaults = config.backends.options.clone();
    let control = ipc::Server::start()?;
    let (mut connections, mut tui) = server::Connections::open(listener, control.path.clone())?;
    tui.appearance = config.appearance;
    let (mut host, events) = Host::new(config.backends);
    let mut processes = process::Processes::new();
    let result = tokio::select! {
        result = shutdown => result.map(|()| None),
        result = event_loop(&mut tui, &mut app, (config.runtime, first), (saves, synced), &mut host, events, control, &mut processes, &mut connections) => result,
    };
    drop(tui);
    // Restore the terminals before waiting for agents to exit.
    connections.close().await;
    // One of them may have carried the farewell to another computer.
    drop(processes);
    let _ = tokio::time::timeout(Duration::from_secs(2), host.shutdown()).await;
    writer.await??;
    result
}

/// Give providers a short chance to record the interruption before closing
/// their transports. Preserve acknowledgements that arrive during shutdown.
async fn interrupt(app: &mut App, host: &mut Host, events: &mut mpsc::Receiver<BackendEvent>) {
    for session in app.sessions() {
        if let Some(turn) = session.active_turn() {
            let _ = host.send(
                app.backend(session.id),
                naive_client::Action::Interrupt(turn.id),
            );
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        while app.sessions().iter().any(|s| s.active_turn().is_some()) {
            match events.recv().await {
                Some(BackendEvent::Agent(event)) => {
                    app.update(Msg::Agent(event));
                }
                Some(_) => {}
                None => break,
            }
        }
    })
    .await;
}

/// Describe what would stop with this workspace.
fn running(app: &App, processes: usize) -> Option<String> {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let agents = app.sessions().iter().filter(|s| s.active_turn().is_some());
    let parts: Vec<_> = [
        count(app.terminals().len(), "terminal", "terminals"),
        count(agents.count(), "agent", "agents"),
        count(processes, "process", "processes"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" and "))
}

#[derive(Default)]
struct Frames {
    due: Option<Instant>,
}

impl Frames {
    fn request(&mut self, now: Instant, immediate: bool) {
        if immediate {
            self.due = Some(now);
        } else {
            // Further deltas can share this frame but cannot postpone it.
            self.due.get_or_insert(now + Duration::from_millis(16));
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
    server: &naive_mcp::Server,
) -> Result<Box<serde_json::Value>, String> {
    let (tools, instructions) = runtime.agent_config(app, id).map_err(|e| e.to_string())?;
    let mut config = serde_json::json!({});
    if let Some(text) = instructions {
        config["instructions"] = text.into();
    }
    if !tools.is_empty() {
        config["server"] = server.configuration(id, tools).map_err(|e| e.to_string())?;
    }
    Ok(Box::new(config))
}

#[allow(clippy::too_many_arguments)]
async fn event_loop(
    tui: &mut Tui,
    app: &mut App,
    (mut runtime, first): (Runtime, Command),
    (saves, mut synced): (storage::Saves, storage::Synced),
    host: &mut Host,
    mut events: mpsc::Receiver<BackendEvent>,
    mut control: ipc::Server,
    processes: &mut process::Processes,
    connections: &mut server::Connections,
) -> io::Result<Option<Relaunch>> {
    #[cfg(unix)]
    let mut mcp = naive_mcp::Server::start(control.directory.path())?;
    let mut jobs = JoinSet::new();
    let executable = std::env::current_exe()?;
    let (terminal_tx, mut terminal_rx) = mpsc::channel(64);
    let mut quit_armed = None;
    let mut frames = Frames::default();
    let mut msg = Msg::Command(first);
    loop {
        let immediate = !matches!(
            msg,
            Msg::Agent(_) | Msg::Process(_, ProcessEvent::Output(..))
        );
        if matches!(msg, Msg::Command(ref command) if *command != Command::Quit) {
            quit_armed = None;
        }
        let update = runtime.update(app, msg);
        if update.persist {
            #[cfg(unix)]
            mcp.retain(|id| app.sessions().get(id.index()).is_some_and(|s| !s.deleted));
            saves.send_replace(std::sync::Arc::new(app.saved_state()));
        }
        if update.redraw {
            frames.request(Instant::now(), immediate);
        }
        for request in runtime.process_requests() {
            if let ProcessRequest::Start(id, spec) = request.clone()
                && spec.foreground
            {
                if let Err(reason) = tui.lend(id, spec) {
                    let error = Some(reason.into());
                    processes.ended(
                        id,
                        ProcessResult {
                            error,
                            ..Default::default()
                        },
                    );
                }
                continue;
            }
            processes.apply(request, tui.directory().unwrap_or(Path::new(".")));
        }
        if let Some(text) = runtime.take_clipboard()
            && let Err(reason) = tui.copy(text)
        {
            app.notify(format!("Could not copy · {reason}"));
        }
        match update.effect {
            Effect::Restart { force, data } => {
                if !cfg!(unix) || !executable.is_file() {
                    app.notify("Cannot restart this executable".into());
                } else if !force && let Some(work) = running(app, processes.working()) {
                    app.notify(format!("Cannot restart · {work} still running"));
                } else if !app.storage_failed() && tui.is_attached() {
                    if force {
                        app.notify("Restarting Naive…".into());
                        tui.draw(app, &mut runtime);
                        interrupt(app, host, &mut events).await;
                        saves.send_replace(std::sync::Arc::new(app.saved_state()));
                    }
                    let remote = tui.restart(&executable, data.clone());
                    return Ok(remote.then_some(Relaunch(data)));
                }
            }
            // Only this terminal leaves. Everything else continues without it.
            Effect::Quit if connections.shared() => {
                tui.detach(
                    running(app, processes.working()).map_or_else(String::new, |work| {
                        format!("Detached · {work} still running")
                    }),
                );
            }
            Effect::Quit if !app.terminals().is_empty() => {
                let now = Instant::now();
                if quit_armed.is_some_and(|deadline| deadline > now) {
                    return Ok(None);
                }
                quit_armed = Some(now + Duration::from_secs(3));
                app.notify("Live terminals · quit again within 3s to stop them".into());
            }
            Effect::Quit => return Ok(None),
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
            Effect::GenerateTitle {
                target,
                model,
                project,
                prompt,
            } => {
                if let Some(provider) = host.registry.get(&target.conversation.provider).cloned() {
                    jobs.spawn(async move {
                        let suggestion = provider.generate_title(model, project, prompt).await;
                        Msg::TitleGenerated(target, suggestion)
                    });
                }
            }
            Effect::Connect(name) => {
                // Sending a prompt reports the same failure without losing it.
                let _ = host.connect(&name);
            }
            Effect::Agent(mut action) => {
                #[cfg(unix)]
                if let naive_client::Action::Submit(submit) = &mut action {
                    match agent_config(&runtime, app, submit.run.session, &mcp) {
                        Ok(config) => submit.integration = Some(config),
                        Err(error) => {
                            msg = Msg::Agent(naive_client::AgentEvent::Turn {
                                run: submit.run,
                                change: naive_client::Change::Finished(
                                    naive_client::Outcome::Failed(format!(
                                        "Agent configuration · {error}"
                                    )),
                                ),
                            });
                            continue;
                        }
                    }
                }
                // Never block the UI waiting for a full or disconnected transport.
                let provider = match &action {
                    naive_client::Action::LoadHistory { conversation, .. } => {
                        conversation.provider.clone()
                    }
                    _ => app.backend(action.session()).to_owned(),
                };
                if let Err(event) = host.send(&provider, action) {
                    msg = Msg::Agent(*event);
                    continue;
                }
            }
            Effect::Ui(_) => unreachable!("Lua effects run synchronously"),
            Effect::None => {}
        }
        msg = loop {
            let idle = running(app, processes.working()).is_none()
                && jobs.is_empty()
                && !runtime.keep_alive();
            if connections.finished(tui.is_attached(), idle) {
                return Ok(None);
            }
            // Check every iteration, including when the stream is always ready.
            if frames.take_due(Instant::now()) {
                tui.draw(app, &mut runtime);
            }
            // A Lua view can defer work while drawing this frame.
            let timer = runtime.next_timer().map(Instant::from_std);
            let preparing = app
                .current()
                .is_some_and(|s| matches!(s.setup, Some(Setup::Running { .. })));
            tokio::select! {
                _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => break Msg::Timer,
                _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                // Keep the elapsed time of a visible setup moving.
                _ = sleep(Duration::from_secs(1)), if preparing => frames.request(Instant::now(), true),
                report = connections.next() => match (report, running(app, processes.working())) {
                    (None, _) => {}
                    (Some(server::Report::Returned(id, result)), _) => {
                        break Msg::Process(id, ProcessEvent::Exited(result));
                    }
                    (Some(server::Report::Stop(stop)), Some(work)) if !stop.force => {
                        let _ = stop.refused.send(format!(
                            "{work} still running · `naive stop --force` ends that work"
                        ));
                    }
                    _ => return Ok(None),
                },
                _ = saves.closed(), if !app.storage_failed() => break Msg::StorageFailed,
                Some(rows) = synced.recv() => break Msg::Synced(rows),
                Some(result) = jobs.join_next(), if !jobs.is_empty() => break result?,
                (id, event) = processes.next() => break Msg::Process(id, event),
                Some(event) = events.recv() => break match event {
                    BackendEvent::Capabilities(name, caps) => Msg::BackendCapabilities(name, caps),
                    BackendEvent::Options(name, options) => Msg::BackendOptions(name, options),
                    BackendEvent::Agent(event) => Msg::Agent(event),
                    BackendEvent::Disconnected(provider, reason) => Msg::Disconnected(provider, reason),
                },
                Some(call) = async {
                    #[cfg(unix)]
                    { mcp.calls.recv().await }
                    #[cfg(not(unix))]
                    { std::future::pending::<Option<()>>().await }
                } => {
                    #[cfg(unix)]
                    if !call.reply.is_closed() {
                        let before = app.organized();
                        let result = runtime.call_tool(app, call.session, &call.name, call.args);
                        if app.organized() != before {
                            saves.send_replace(std::sync::Arc::new(app.saved_state()));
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
                    if let Some(cmd) = request.apply(tui, app, &mut runtime) {
                        break Msg::Command(cmd);
                    }
                    frames.request(Instant::now(), true);
                }
                Some(output) = terminal_rx.recv() => {
                    if tui.terminal_output(app, output) {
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
        assert_eq!(paints, [16, 21, 38, 55, 72, 89]);
    }
}
