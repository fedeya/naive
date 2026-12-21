//! Local host. Compose the modal client with a terminal and execute its I/O requests.
mod config;
mod projects;
mod runtime;
mod storage;

use std::io::{self, IsTerminal};

use naive_client::{Action, AgentEvent, App, Change, Command, Effect, Msg, Outcome};
use naive_tui::Tui;
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Duration, Instant, sleep_until},
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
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

    let config = config::load()?;
    let dir = naive_store::data_dir()?;
    let local = naive_store::Store::open(&dir)
        .and_then(storage::open)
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
    let mut tui = Tui::new()?;
    tui.appearance = config.appearance;
    let (actions, rx) = mpsc::channel(32);
    let (tx, events) = mpsc::channel(256);
    let mut worker = tokio::spawn(naive_codex::run(rx, tx));
    let result = tokio::select! {
        result = shutdown => result,
        result = event_loop(&mut tui, &mut app, (config.runtime, first), saves, actions, events, &mut worker) => result,
    };
    drop(tui);
    // Both channel endpoints in the UI have been dropped. Let the adapter
    // close its stdin and reap App Server even on Ctrl-C or a terminal signal.
    if !worker.is_finished() {
        let _ = tokio::time::timeout(Duration::from_secs(2), worker).await;
    }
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
    (mut runtime, first): (runtime::Runtime, Command),
    saves: storage::Saves,
    actions: mpsc::Sender<Action>,
    mut events: mpsc::Receiver<AgentEvent>,
    worker: &mut tokio::task::JoinHandle<io::Result<()>>,
) -> io::Result<()> {
    let mut jobs = JoinSet::new();
    let (terminal_tx, mut terminal_rx) = mpsc::channel(64);
    let mut quit_armed = None;
    let mut frames = Frames::default();
    let mut connected = true;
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
            Effect::Terminal(spec) => tui.open_terminal(app, spec, terminal_tx.clone()),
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
                jobs.spawn(async move {
                    let suggestion = naive_codex::generate_title(&model, &project, &prompt).await;
                    Msg::TitleGenerated(target, suggestion)
                });
            }
            Effect::Agent(action) => {
                // Never block the UI waiting for a full or disconnected transport.
                if let Err(error) = actions.try_send(action) {
                    let reason = match &error {
                        mpsc::error::TrySendError::Full(_) => "Codex queue is full",
                        mpsc::error::TrySendError::Closed(_) => "No connection to Codex",
                    };
                    let (run, change) = match error.into_inner() {
                        Action::LoadHistory {
                            session,
                            conversation,
                        } => {
                            msg = Msg::Agent(AgentEvent::History {
                                session,
                                conversation,
                                result: Err(reason.into()),
                            });
                            continue;
                        }
                        Action::Submit(s) => {
                            (s.run, Change::Finished(Outcome::Failed(reason.into())))
                        }
                        Action::Interrupt(run) | Action::Decline { run, .. } => {
                            (run, Change::Notice(reason.into()))
                        }
                    };
                    msg = Msg::Agent(AgentEvent::Turn { run, change });
                    continue;
                }
            }
            Effect::Ui(_) => unreachable!("Lua effects run synchronously"),
            Effect::None => {}
        }
        msg = loop {
            // Check every iteration, including when the stream is always ready.
            if frames.take_due(Instant::now()) {
                tui.draw(app)?;
            }
            tokio::select! {
                _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                _ = saves.closed(), if !app.storage_failed() => break Msg::StorageFailed,
                Some(result) = jobs.join_next(), if !jobs.is_empty() => break result?,
                event = events.recv(), if connected => match event {
                    Some(event) => break Msg::Agent(event),
                    None => {
                        connected = false;
                        let reason = match (&mut *worker).await {
                            Ok(Err(error)) => error.to_string(),
                            Err(error) => error.to_string(),
                            Ok(Ok(())) => "Codex disconnected".into(),
                        };
                        break Msg::Disconnected(format!("{reason} · Restart Naive"));
                    }
                },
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
