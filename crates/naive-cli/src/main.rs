//! Local host. Compose the modal client with a terminal and execute its I/O requests.
mod cli;
mod ipc;
mod projects;
mod storage;

use std::{
    io::{self, IsTerminal},
    process::ExitCode,
};

use naive_backend::{Event as BackendEvent, Host};
use naive_client::{App, Command, Effect, Msg};
use naive_runtime::{Runtime, config};
use naive_tui::Tui;
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Duration, Instant, sleep_until},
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

#[tokio::main(flavor = "current_thread")]
async fn workspace(source: config::Source) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other("Naive requires an interactive terminal"));
    }
    // Register before entering raw mode, even if the signal arrives during the first draw.
    #[cfg(unix)]
    let shutdown = {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        async move {
            tokio::select! {
                _ = interrupt.recv() => Ok(()),
                _ = terminate.recv() => Ok(()),
            }
        }
    };
    #[cfg(not(unix))]
    let shutdown = tokio::signal::ctrl_c();

    let config = source.load()?;
    let dir = naive_store::data_dir()?;
    let local = storage::open(&dir)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", dir.display())))?;
    let storage::LocalWorkspace {
        mut app,
        first,
        saves,
        writer,
    } = local;
    app.keymap = config.keymap;
    app.panels = config.panels;
    app.title_model = config.title_model;
    app.default_backend = config.backends.default.clone();
    let mut tui = Tui::new()?;
    tui.appearance = config.appearance;
    let (mut host, events) = Host::new(config.backends);
    let result = tokio::select! {
        result = shutdown => result,
        result = event_loop(&mut tui, &mut app, (config.runtime, first), saves, &mut host, events) => result,
    };
    drop(tui);
    let _ = tokio::time::timeout(Duration::from_secs(2), host.shutdown()).await;
    writer.await??;
    result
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

async fn event_loop(
    tui: &mut Tui,
    app: &mut App,
    (mut runtime, first): (Runtime, Command),
    saves: storage::Saves,
    host: &mut Host,
    mut events: mpsc::Receiver<BackendEvent>,
) -> io::Result<()> {
    let mut control = ipc::Server::start()?;
    let mut jobs = JoinSet::new();
    let (terminal_tx, mut terminal_rx) = mpsc::channel(64);
    let mut quit_armed = None;
    let mut frames = Frames::default();
    let mut msg = Msg::Command(first);
    loop {
        let immediate = !matches!(msg, Msg::Agent(_));
        if matches!(msg, Msg::Command(ref command) if *command != Command::Quit) {
            quit_armed = None;
        }
        let update = runtime.update(app, msg);
        if update.persist {
            saves.send_replace(std::sync::Arc::new(app.saved_state()));
        }
        if update.redraw {
            frames.request(Instant::now(), immediate);
        }
        match update.effect {
            Effect::Quit if !app.terminals().is_empty() => {
                let now = Instant::now();
                if quit_armed.is_some_and(|deadline| deadline > now) {
                    return Ok(());
                }
                quit_armed = Some(now + Duration::from_secs(3));
                app.notify("Live terminals · quit again within 3s to stop them".into());
            }
            Effect::Quit => return Ok(()),
            Effect::Terminal(spec, split) => tui.open_terminal(
                app,
                spec,
                split,
                control.path.as_deref(),
                terminal_tx.clone(),
            ),
            Effect::Discover(id) => {
                jobs.spawn_blocking(move || {
                    Msg::Discovered(id, projects::discover(&projects::roots()))
                });
            }
            Effect::Open(id, path) => {
                jobs.spawn(async move {
                    Msg::Resolved(
                        id,
                        projects::resolve(&path).await.map_err(|e| e.to_string()),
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
            Effect::Agent(action) => {
                // Never block the UI waiting for a full or disconnected transport.
                if let Err(event) = host.send(app.backend(action.session()), action) {
                    msg = Msg::Agent(*event);
                    continue;
                }
            }
            Effect::Ui(_) => unreachable!("Lua effects run synchronously"),
            Effect::None => {}
        }
        msg = loop {
            // Check every iteration, including when the stream is always ready.
            if frames.take_due(Instant::now()) {
                tui.draw(app, &mut runtime)?;
            }
            tokio::select! {
                _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                _ = saves.closed(), if !app.storage_failed() => break Msg::StorageFailed,
                Some(result) = jobs.join_next(), if !jobs.is_empty() => break result?,
                Some(event) = events.recv() => break match event {
                    BackendEvent::Capabilities(name, caps) => Msg::BackendCapabilities(name, caps),
                    BackendEvent::Agent(event) => Msg::Agent(event),
                    BackendEvent::Disconnected(provider, reason) => Msg::Disconnected(provider, reason),
                },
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
                }
                command = tui.next_command(app) => match command? {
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
