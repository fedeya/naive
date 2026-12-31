mod pool;
mod projection;
mod stream;
use pool::Pool;
use stream::Incoming;

use super::*;
use crate::{
    Frames,
    terminal::{LocalTerminal, TerminalEvent},
};
use naive_client::{ResourceId, SessionId, TerminalPlacement, TerminalSpec, WorkspaceCommand};
use naive_protocol::Terminal;
use naive_runtime::config;
use naive_tui::{Farewell, TerminalCommand, Tui};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, sleep_until},
};

const REQUEST_WINDOW: usize = 64;

struct Client {
    host: Option<String>,
    ids: pool::TerminalIds,
    drafts: HashMap<Uuid, String>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    next: u64,
    focus: Option<Uuid>,
    subscriptions: HashSet<Uuid>,
    runs: HashMap<Uuid, usize>,
    pending: HashMap<u64, Pending>,
    viewing: HashSet<u64>,
    failed_attach: HashSet<u64>,
    in_flight: HashSet<u64>,
    backlog: VecDeque<(Option<u64>, Vec<u8>)>,
    colors: Option<[Option<[u8; 3]>; 2]>,
    terminals: mpsc::UnboundedSender<TerminalCommand>,
}
enum Pending {
    Search(Uuid),
    Relations(Uuid),
    Sync(SessionId),
    History(Uuid),
    Prefetch { session: Uuid, picker: bool },
    Expired,
    Discover(u64),
    Open(u64),
    Terminal(TerminalPlacement),
    Attach(u64),
    Submit(RunId),
    Steer(RunId, Option<Box<naive_core::PendingSteer>>),
}
fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}
pub async fn attach<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    mut stream: S,
    load: impl FnOnce() -> io::Result<config::Config>,
    restart: Option<&str>,
    local_socket: Option<PathBuf>,
) -> io::Result<Option<Farewell>> {
    let hello = ClientFrame::Request {
        id: 0,
        request: C::Hello(naive_protocol::VERSION),
    };
    let remote = local_socket.is_none();
    let endpoint = match local_socket {
        Some(path) => crate::daemon::Endpoint::Local(Some(path)),
        None => crate::daemon::Endpoint::Remote,
    };
    let welcome = match crate::daemon::exchange(&mut stream, &hello, endpoint).await {
        Ok(result) => result.map_err(other)?,
        Err(_) if restart.is_some() => return Ok(None),
        Err(e) => return Err(e),
    };
    let R::Welcome {
        version,
        storage_failed,
        sessions,
        terminals,
        providers,
        capabilities,
        ..
    } = welcome
    else {
        return Err(other("Missing workspace"));
    };
    if !naive_protocol::compatible(version) {
        return Err(crate::daemon::incompatible());
    }
    if remote != capabilities.iter().any(|s| s == "remote") {
        return Err(other("Wrong workspace connection scope"));
    }
    if !remote
        && let Ok(inside) = std::env::var("NAIVE_SOCKET")
        && capabilities.contains(&format!("control:{inside}"))
    {
        return Err(other("This terminal is already inside Naive"));
    }
    let config = load()?;
    let mut runtime = config.runtime;
    runtime.keep_agents().map_err(other)?;
    if let Some(data) = restart {
        runtime.restarted(data.to_owned()).map_err(other)?;
    }
    runtime.attach_bridge().map_err(other)?;
    let mut app = App::default();
    app.record_workspace_commands(true);
    if storage_failed {
        app.update(Msg::StorageFailed);
    }
    app.keymap = config.keymap;
    app.panels = config.panels;
    app.titles = config.titles;
    app.default_backend = config.backends.default;
    app.option_defaults = config.backends.options;
    let (commands, mut input) = mpsc::unbounded_channel();
    let (mut client, rx) = Client::new(commands);
    for s in sessions {
        client.summary(&mut app, s);
    }
    for p in providers {
        provider(&mut runtime, &mut app, p);
    }

    let first = app
        .live_sessions()
        .max_by_key(|s| s.updated_at)
        .map_or(Command::NewSession, |s| Command::Focus(s.id));
    let (incoming, mut events) = mpsc::channel(64);
    let connection = stream::drive(stream, 0, &incoming, rx);
    let mut queued = VecDeque::new();
    let (mut processes, jobs) = crate::process::Processes::interactive();
    let shutdown = crate::signals()?;
    let mut terminal = LocalTerminal::open(config.appearance, jobs)?;
    let mut pool = Pool::new(client, &app);
    for t in terminals {
        pool.register(0, &mut app, terminal.tui_mut(), t);
    }
    let ui = async {
        let mut frames = Frames::default();
        let mut batch = Vec::new();
        let mut sockets = crate::net::Net::new();
        let mut restart = None;
        let mut msg = Msg::Command(first);
        loop {
            let immediate = matches!(msg, Msg::Command(_));
            let update = runtime.update(&mut app, msg);
            if update.redraw {
                frames.request(Instant::now(), immediate);
            }
            crate::apply_interactive_requests(
                &mut app,
                &mut runtime,
                &mut processes,
                &mut sockets,
                &mut terminal,
            );
            pool.sync(&mut app, &update.effect, Tui::terminal_colors(&runtime))?;
            match update.effect {
                Effect::Search(token, _) if !capabilities.iter().any(|c| c == "search_turns") => {
                    queued.push_back(Msg::Searched(
                        token,
                        Err("This workspace does not support local history search".into()),
                    ));
                }
                Effect::Relations(token, _)
                    if !capabilities.iter().any(|c| c == "turn_relations") =>
                {
                    queued.push_back(Msg::Related(
                        token,
                        Err("This workspace does not support turn relations".into()),
                    ));
                }
                Effect::Sync(id) if !capabilities.iter().any(|c| c == "sync_history") => {
                    queued.push_back(Msg::HistorySynced(
                        id,
                        Err("This workspace does not support local history sync".into()),
                    ));
                }
                Effect::Restart { .. } if remote => {
                    app.notify("Restart is only available on the local computer".into());
                    frames.request(Instant::now(), true);
                }
                Effect::Restart { force: false, data } if processes.len() > 0 => {
                    restart = Some((Instant::now() + crate::PATIENCE, data))
                }
                effect => pool.effect(&mut app, terminal.tui_mut(), effect, &mut queued)?,
            }
            for message in runtime.drain_plugins() {
                if let Some(client) = pool.get(message.host.as_deref()) {
                    client.send(ClientFrame::Plugin(message.message), &[])?;
                }
            }
            for (name, target) in runtime.host_requests().map_err(other)? {
                if let Some(target) = target {
                    pool.connect(name, target, incoming.clone());
                } else if let Some(id) = pool.id(Some(&name)) {
                    pool.detach(
                        id,
                        &mut app,
                        &mut runtime,
                        terminal.tui_mut(),
                        &mut queued,
                        None,
                    )?;
                }
            }
            msg = loop {
                if let Some(msg) = queued.pop_front() {
                    break msg;
                }
                if let Some((deadline, _)) = &restart
                    && (*deadline <= Instant::now() || processes.len() == 0)
                {
                    if processes.len() == 0 {
                        let data = restart.take().and_then(|(_, data)| data);
                        pool.primary()
                            .request(C::Restart { force: false, data }, None)?;
                    } else {
                        restart = None;
                        app.notify("Cannot restart · client processes still running".into());
                        frames.request(Instant::now(), true);
                    }
                }
                if frames.take_due(Instant::now()) {
                    terminal.draw(&mut app, &mut runtime)?;
                    pool.sync_terminals(&app, terminal.tui_mut())?;
                }
                let timer = runtime.next_timer().map(Instant::from_std);
                let pause_input = terminal.tui().awaiting_terminal(&app);
                tokio::select! {
                    _ = sleep_until(restart.as_ref().map_or_else(Instant::now, |p| p.0)), if restart.is_some() => {}
                    _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => break Msg::Timer,
                    _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                    (id, event) = processes.next() => break Msg::Process(id, event),
                    (id, event) = sockets.next() => break Msg::Net(id, event),
                    1.. = input.recv_many(&mut batch, REQUEST_WINDOW) => pool.input(&mut batch)?,
                    Some((id, event)) = events.recv() => {
                        if !pool.contains(id) {
                            continue;
                        }
                        let result = match event {
                            Incoming::Lost(e) => Err(e),
                            Incoming::ImageCached => {
                                runtime.projection_changed();
                                Ok(Msg::Wake)
                            }
                            Incoming::Ready(welcome) => {
                                pool.mount(id, *welcome, &mut app, &mut runtime, terminal.tui_mut())
                            }
                            Incoming::Frame(event, bytes) => match *event {
                                E::Bye(text) if id == 0 => return Ok(Some(Farewell::Bye(text))),
                                E::Bye(text) => Err(other(text)),
                                E::Window { .. } if remote || id != 0 => continue,
                                E::Restart(..) if remote || id != 0 => Err(other("Remote workspace restarted")),
                                E::Restart(path, data) => return Ok(Some(Farewell::Restart(path.0, data))),
                                event => pool.event(id, &mut app, &mut runtime, terminal.tui_mut(), event, bytes),
                            },
                        };
                        match result {
                            Ok(msg) => break msg,
                            Err(e) if id == 0 => return Err(e),
                            Err(e) => {
                                pool.detach(
                                    id,
                                    &mut app,
                                    &mut runtime,
                                    terminal.tui_mut(),
                                    &mut queued,
                                    Some(e.to_string()),
                                )?;
                                break Msg::Timer;
                            }
                        }
                    },
                    event = terminal.next(&mut app, pause_input) => match event? {
                        TerminalEvent::Command(command) => break Msg::Command(command),
                        TerminalEvent::Redraw => frames.request(Instant::now(), true),
                        TerminalEvent::Closed => return Ok(Some(Farewell::Bye(String::new()))),
                    }
                }
            };
        }
    };
    let result = tokio::select! {
        biased;
        result = ui => result,
        result = shutdown => result.map(|()| Some(Farewell::Bye(String::new()))),
        result = connection => result.and_then(|()| Err(other("Naive stopped unexpectedly"))),
    };
    terminal.close().await;
    result
}
fn register(app: &mut App, tui: &mut Tui, t: Terminal, host: Option<String>) {
    app.register_terminal(
        t.id,
        TerminalSpec {
            host,
            cwd: t.cwd.0,
            argv: t.argv,
        },
    );
    tui.terminal_process(app, t.id, t.title);
}
fn provider(runtime: &mut Runtime, app: &mut App, p: Provider) {
    runtime.update(
        app,
        Msg::BackendCapabilities(p.name.clone(), p.capabilities),
    );
    runtime.update(app, Msg::BackendOptions(p.name, p.options));
}
impl Client {
    fn new(
        commands: mpsc::UnboundedSender<TerminalCommand>,
    ) -> (Self, mpsc::UnboundedReceiver<Vec<u8>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let client = Self {
            host: None,
            ids: Default::default(),
            drafts: HashMap::new(),
            tx,
            next: 0,
            focus: None,
            subscriptions: HashSet::new(),
            runs: HashMap::new(),
            pending: HashMap::new(),
            viewing: Default::default(),
            failed_attach: HashSet::new(),
            in_flight: HashSet::new(),
            backlog: VecDeque::new(),
            colors: None,
            terminals: commands,
        };
        (client, rx)
    }

    fn send(&mut self, frame: ClientFrame, data: &[u8]) -> io::Result<()> {
        let id = match frame {
            ClientFrame::Request { id, .. } => Some(id),
            ClientFrame::Plugin(_) => None,
        };
        self.backlog.push_back((id, wire::encode(&frame, data)?));
        self.flush()
    }

    fn acknowledge(&mut self, id: u64) -> io::Result<()> {
        self.in_flight.remove(&id);
        self.flush()
    }

    fn flush(&mut self) -> io::Result<()> {
        while let Some((id, bytes)) = self
            .backlog
            .pop_front_if(|(id, _)| id.is_none() || self.in_flight.len() < REQUEST_WINDOW)
        {
            if let Some(id) = id {
                self.in_flight.insert(id);
            }
            if self.tx.send(bytes).is_err() && self.host.is_none() {
                return Err(other("Workspace disconnected"));
            }
        }
        Ok(())
    }

    fn binary(&mut self, request: C, data: &[u8], pending: Option<Pending>) -> io::Result<()> {
        self.next += 1;
        if let Some(pending) = pending {
            self.pending.insert(self.next, pending);
        }
        self.send(
            ClientFrame::Request {
                id: self.next,
                request,
            },
            data,
        )
    }
    fn request(&mut self, request: C, pending: Option<Pending>) -> io::Result<()> {
        let pending = pending.or(match request {
            C::SubscribeSession { session: uuid, .. } | C::LoadOlder(uuid) => {
                Some(Pending::History(uuid))
            }
            _ => None,
        });
        self.binary(request, &[], pending)
    }
    fn terminal_batch(&mut self, batch: &mut Vec<TerminalCommand>) -> io::Result<()> {
        let mut commands = batch.drain(..).peekable();
        while let Some(command) = commands.next() {
            match command {
                TerminalCommand::Write(id, mut bytes) => {
                    while let Some(TerminalCommand::Write(_, more)) = commands.next_if(|next| {
                        matches!(next, TerminalCommand::Write(other, data)
                            if *other == id && bytes.len() + data.len() <= 64 * 1024)
                    }) {
                        bytes.extend(more);
                    }
                    self.binary(
                        C::TerminalInput {
                            id,
                            len: bytes.len() as u32,
                        },
                        &bytes,
                        None,
                    )?;
                }
                TerminalCommand::Resize(id, size) => {
                    self.request(
                        C::TerminalResize {
                            id,
                            size: terminal::size(size),
                        },
                        None,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn sync_terminals(&mut self, app: &App, tui: &mut Tui) -> io::Result<()> {
        for terminal in app.terminals() {
            let ResourceId::Terminal(id) = terminal.resource else {
                continue;
            };
            let Some(&wire) = self.ids.wire.get(&id) else {
                continue;
            };
            if app.terminal_visible(terminal.resource) {
                if !self.failed_attach.contains(&id) && self.viewing.insert(id) {
                    self.request(C::AttachTerminal(wire), Some(Pending::Attach(id)))?;
                    if self.host.is_some() {
                        tui.begin_terminal_attach(id);
                    }
                }
            } else {
                self.failed_attach.remove(&id);
                if self.viewing.remove(&id) {
                    tui.detach_terminal(id);
                    for pending in self.pending.values_mut() {
                        if matches!(pending, Pending::Attach(tid) if *tid == id) {
                            *pending = Pending::Expired;
                        }
                    }
                    self.request(C::DetachTerminal(wire), None)?;
                }
            }
        }
        Ok(())
    }
    fn loading(&self, session: Uuid) -> bool {
        self.pending.values().any(|p| {
            matches!(
                p,
                Pending::History(uuid) | Pending::Prefetch { session: uuid, .. } if *uuid == session
            )
        })
    }

    fn command(&mut self, command: WorkspaceCommand) -> io::Result<()> {
        use WorkspaceCommand as W;
        let request = match command {
            W::CreateSession {
                host: _,
                uuid,
                cwd,
                parent_uuid,
                meta,
                prepare,
            } => C::CreateSession {
                uuid: Some(uuid),
                cwd: HostPath(cwd),
                parent_uuid,
                meta,
                prepare,
            },
            W::PrepareCheckout { session } => C::PrepareCheckout(session),
            W::DeleteSession { session } => C::DeleteSession(session),
            W::SetTitle { session, title } => C::SetTitle { session, title },
            W::PromoteSession { session } => C::PromoteSession { session },
            W::SetStage { session, stage } => C::SetStage { session, stage },
            W::SetBackend {
                session,
                backend,
                options,
                remember,
            } => C::SetBackend {
                session,
                backend,
                options,
                remember,
            },
            W::MoveSession {
                session,
                cwd,
                project,
            } => C::MoveSession {
                session,
                cwd: HostPath(cwd),
                project: project.map(HostPath),
            },
            W::SetLink {
                session,
                key,
                value,
            } => C::SetLink {
                session,
                key,
                value,
            },
            W::MarkRead {
                session,
                completed_at,
            } => C::MarkRead {
                session,
                through: completed_at,
            },
            W::Submit {
                session,
                run,
                text,
                origin,
            } => {
                self.runs.remove(&session);
                return self.request(
                    C::Submit {
                        session,
                        text,
                        origin,
                    },
                    Some(Pending::Submit(run)),
                );
            }
        };
        self.request(request, None)
    }

    #[cfg(test)]
    fn sync(&mut self, app: &mut App, effect: &Effect) -> io::Result<()> {
        app.mark_focused_read();
        for command in app.take_workspace_commands() {
            self.command(command)?;
        }
        self.sync_view(app, effect)
    }
    fn sync_view(&mut self, app: &mut App, effect: &Effect) -> io::Result<()> {
        let focus = app
            .current()
            .filter(|s| s.host == self.host)
            .map(|s| s.uuid);
        if focus != self.focus {
            self.focus = focus;
            self.request(C::SetFocus { session: focus }, None)?;
        }
        self.sync_subscriptions(app, effect)
    }

    fn sync_subscriptions(&mut self, app: &mut App, effect: &Effect) -> io::Result<()> {
        let visible: HashSet<_> = app
            .visible_sessions()
            .filter(|id| app.sessions()[id.index()].host == self.host)
            .map(|id| app.sessions()[id.index()].uuid)
            .collect();
        let candidate = app
            .prefetch_candidate()
            .map(|id| app.sessions()[id.index()].uuid);
        let mut wanted = visible.clone();
        for pending in self.pending.values() {
            if let Pending::Prefetch { session, picker } = pending
                && (!picker || candidate == Some(*session))
            {
                wanted.insert(*session);
            }
        }
        let old = std::mem::replace(&mut self.subscriptions, wanted);
        for &uuid in &old {
            if self.subscriptions.contains(&uuid) {
                continue;
            }
            let mut canceled = false;
            for pending in self.pending.values_mut() {
                match pending {
                    Pending::History(session) if *session == uuid => {
                        *pending = Pending::Expired;
                    }
                    Pending::Prefetch { session, .. } if *session == uuid => {
                        *pending = Pending::Expired;
                        canceled = true;
                    }
                    _ => {}
                }
            }
            if canceled && let Some(id) = app.session_by_uuid(uuid) {
                app.cancel_prefetch(id);
            }
            self.request(C::UnsubscribeSession(uuid), None)?;
        }
        for &uuid in visible.difference(&old) {
            if matches!(effect, Effect::Agent(Action::LoadHistory { session, cursor: None, .. }) if app.sessions()[session.index()].uuid == uuid)
                || self.loading(uuid)
            {
                continue;
            }
            self.request(
                C::SubscribeSession {
                    session: uuid,
                    follow: false,
                },
                None,
            )?;
        }
        Ok(())
    }
    fn effect(&mut self, app: &mut App, tui: &mut Tui, effect: Effect) -> io::Result<()> {
        match effect {
            Effect::None => Ok(()),
            Effect::Quit => self.request(C::Detach, None),
            Effect::Restart { force, data } => self.request(C::Restart { force, data }, None),
            Effect::Backfill(_) => unreachable!("history backfill runs on the daemon"),
            Effect::Search(token, query) => {
                self.request(C::SearchTurns(query), Some(Pending::Search(token)))
            }
            Effect::Relations(token, request) => {
                self.request(C::TurnRelations(request), Some(Pending::Relations(token)))
            }
            Effect::Sync(id) => self.request(
                C::SyncHistory(app.sessions()[id.index()].uuid),
                Some(Pending::Sync(id)),
            ),
            Effect::Discover(id) => self.request(C::ListProjects, Some(Pending::Discover(id))),
            Effect::Open(id, path) => {
                let path = if self.host.is_some() || path.starts_with("~") {
                    path
                } else {
                    std::env::current_dir()?.join(path)
                };
                self.request(C::ResolvePath(HostPath(path)), Some(Pending::Open(id)))
            }
            Effect::Connect(name, _) => self.request(C::Connect(name), None),
            Effect::CloseTerminal(id) => match self.ids.wire.get(&id) {
                Some(&wire) => self.request(C::CloseTerminal(wire), None),
                None => Ok(()),
            },
            Effect::Terminal(spec, placement) => {
                let existing = match placement {
                    TerminalPlacement::Resume(resource, _) => Some(resource),
                    TerminalPlacement::Reuse | TerminalPlacement::Split(_) => app
                        .terminals()
                        .iter()
                        .find(|t| t.spec == spec)
                        .map(|t| t.resource),
                    _ => None,
                };
                if existing.is_some() {
                    if let Err(reason) = app.show_terminal(spec, placement) {
                        app.notify(reason.into());
                    }
                    return Ok(());
                }
                if let Err(reason) = app.check_terminal_placement(placement) {
                    app.notify(reason.into());
                    return Ok(());
                }
                self.request(
                    C::OpenTerminal {
                        cwd: HostPath(spec.cwd),
                        argv: spec.argv,
                        size: terminal::size(tui.terminal_size()),
                    },
                    Some(Pending::Terminal(placement)),
                )
            }
            Effect::Agent(action) => {
                let id = action.session();
                let session = app.sessions()[id.index()].uuid;
                let run = self
                    .runs
                    .get(&session)
                    .copied()
                    .unwrap_or_else(|| action.run().map_or(0, |r| r.index));
                let request = match action {
                    Action::LoadHistory { follow, .. } => {
                        if app.sessions()[id.index()].loading_older {
                            C::LoadOlder(session)
                        } else if !follow && self.loading(session) {
                            return Ok(());
                        } else if !self.subscriptions.contains(&session) {
                            let picker = app.prefetching() == Some(id);
                            self.subscriptions.insert(session);
                            return self.request(
                                C::SubscribeSession { session, follow },
                                Some(Pending::Prefetch { session, picker }),
                            );
                        } else {
                            C::SubscribeSession { session, follow }
                        }
                    }
                    Action::Submit(_) => return Ok(()),
                    Action::Steer {
                        text,
                        origin,
                        run: local,
                    } => {
                        return self.request(
                            C::Steer {
                                session,
                                run,
                                text,
                                origin,
                            },
                            Some(Pending::Steer(local, None)),
                        );
                    }
                    Action::Interrupt(_) => C::Interrupt { session, run },
                    Action::Respond(r) => C::RespondRequest {
                        session,
                        run,
                        request: r.request,
                        action: r.action,
                        text: r.text,
                    },
                };
                self.request(request, None)
            }
            Effect::Ui(_) => unreachable!(),
        }
    }
    fn suspend_steer(&mut self, app: &mut App, id: SessionId) {
        for pending in self.pending.values_mut() {
            if let Pending::Steer(run, saved @ None) = pending
                && run.session == id
            {
                *saved = app.workspace_mut().take_steer(*run).map(Box::new);
            }
        }
    }
    fn withdraw_pending(&self, app: &mut App, id: SessionId) {
        for pending in self.pending.values() {
            if let Pending::Submit(run) = pending
                && run.session == id
            {
                app.workspace_mut().withdraw_submission(*run);
            }
        }
    }
    fn replay(
        &mut self,
        app: &mut App,
        tui: &mut Tui,
        terminal: Terminal,
        bytes: &[u8],
        pending: Option<Pending>,
    ) -> io::Result<()> {
        let Terminal {
            id,
            cwd,
            argv,
            size,
            title,
        } = terminal;
        let spec = TerminalSpec {
            host: self.host.clone(),
            cwd: cwd.0,
            argv,
        };
        if let Some(Pending::Terminal(placement)) = pending {
            if let Err(reason) = app.show_new_terminal(id, spec, placement) {
                app.notify(reason.into());
                return self.request(
                    C::CloseTerminal(self.ids.wire.get(&id).copied().unwrap_or(id)),
                    None,
                );
            }
            self.viewing.insert(id);
        } else if self.viewing.contains(&id) {
            app.register_terminal(id, spec);
        } else {
            return Ok(());
        }
        tui.attach_terminal(app, id, terminal::grid(size), self.terminals.clone(), bytes)?;
        tui.terminal_process(app, id, title);
        Ok(())
    }
    fn event(
        &mut self,
        app: &mut App,
        runtime: &mut Runtime,
        tui: &mut Tui,
        event: E,
        bytes: Vec<u8>,
    ) -> io::Result<Msg> {
        match event {
            E::SessionReset(snapshot) => self.snapshot(app, *snapshot),
            E::TerminalReset(snapshot) => {
                if !self.pending.values().any(
                    |pending| matches!(pending, Pending::Attach(id) if *id == snapshot.terminal.id),
                ) {
                    self.replay(app, tui, snapshot.terminal, &bytes, None)?;
                }
            }
            E::Reply { id, result } => {
                self.acknowledge(id)?;
                let pending = self.pending.remove(&id);
                let prefetch = match pending {
                    Some(Pending::Prefetch { session, .. }) => Some(session),
                    _ => None,
                };
                let mut reply = None;
                match (result, pending) {
                    (_, Some(Pending::Expired)) => return Ok(Msg::Wake),
                    (Err(reason), Some(Pending::Attach(tid))) => {
                        if self.viewing.remove(&tid) {
                            tui.detach_terminal(tid);
                            self.failed_attach.insert(tid);
                        }
                        app.notify(reason);
                    }
                    (result, Some(Pending::Search(token))) => {
                        return Ok(Msg::Searched(
                            token,
                            result.and_then(|reply| match reply {
                                R::SearchResults(page) => Ok(page),
                                _ => Err("Unexpected search response".into()),
                            }),
                        ));
                    }
                    (result, Some(Pending::Relations(token))) => {
                        return Ok(Msg::Related(
                            token,
                            result.and_then(|reply| match reply {
                                R::TurnRelations(found) => Ok(found),
                                _ => Err("Unexpected relations response".into()),
                            }),
                        ));
                    }
                    (result, Some(Pending::Sync(sid))) => {
                        return Ok(Msg::HistorySynced(
                            sid,
                            result.and_then(|reply| match reply {
                                R::HistorySynced(n) => Ok(n),
                                _ => Err("Unexpected sync response".into()),
                            }),
                        ));
                    }
                    (Ok(R::Projects(paths)), Some(Pending::Discover(token))) => {
                        return Ok(Msg::Discovered(
                            token,
                            paths.into_iter().map(|p| p.0).collect(),
                        ));
                    }
                    (Ok(R::ResolvedPath(path)), Some(Pending::Open(token))) => {
                        return Ok(Msg::Resolved(token, Ok(path.0)));
                    }
                    (Err(reason), Some(Pending::Discover(token))) => {
                        app.notify(reason);
                        return Ok(Msg::Discovered(token, vec![]));
                    }
                    (Err(reason), Some(Pending::Open(token))) => {
                        return Ok(Msg::Resolved(token, Err(reason)));
                    }
                    (
                        Err(reason),
                        Some(Pending::History(uuid) | Pending::Prefetch { session: uuid, .. }),
                    ) => {
                        if self.subscriptions.contains(&uuid)
                            && let Some(session) = app.session_by_uuid(uuid)
                            && let Some(conversation) =
                                app.sessions()[session.index()].conversation.clone()
                        {
                            reply = Some(Msg::Agent(AgentEvent::History {
                                session,
                                conversation,
                                older: None,
                                result: Err(reason),
                            }));
                        }
                    }
                    (result, Some(Pending::Steer(run, saved))) => {
                        let ws = app.workspace_mut();
                        if let Some(item) = saved {
                            ws.resolve_steer(run, *item, result.is_ok());
                        } else if result.is_err()
                            && let Some(item) = ws.take_steer(run)
                        {
                            ws.resolve_steer(run, item, false);
                        }
                        if let Err(reason) = result {
                            app.notify(reason);
                        }
                    }
                    (Err(reason), Some(Pending::Submit(run))) => {
                        let uuid = app.sessions()[run.session.index()].uuid;
                        app.workspace_mut().withdraw_submission(run);
                        if self.subscriptions.contains(&uuid) {
                            self.request(
                                C::SubscribeSession {
                                    session: uuid,
                                    follow: false,
                                },
                                None,
                            )?;
                        }
                        if self.runs.contains_key(&uuid) {
                            app.notify("Another client submitted first · draft restored".into());
                        } else {
                            app.notify(reason);
                        }
                    }
                    (Err(reason), _) => app.notify(reason),
                    (Ok(R::TerminalOpened(snapshot)), pending) if !snapshot.exited => {
                        self.replay(app, tui, snapshot.terminal, &bytes, pending)?;
                    }
                    (Ok(R::SessionSnapshot(snapshot)), _) => {
                        self.snapshot(app, snapshot);
                    }
                    (
                        Ok(R::Older {
                            session,
                            turns,
                            has_older,
                        }),
                        _,
                    ) => {
                        if let Some(id) = app.session_by_uuid(session)
                            && app.sessions()[id.index()].loading_older
                        {
                            return Ok(Msg::Stored(naive_client::StoredPage {
                                session: id,
                                turns: turns.into_iter().map(|turn| turn.into_turn(id)).collect(),
                                before: has_older.then_some(0),
                                recovered: None,
                                join_index: None,
                                failed: None,
                            }));
                        }
                    }
                    _ => {}
                }
                if let Some(uuid) = prefetch
                    && !app
                        .visible_sessions()
                        .any(|id| app.sessions()[id.index()].uuid == uuid)
                    && self.subscriptions.remove(&uuid)
                {
                    self.request(C::UnsubscribeSession(uuid), None)?;
                }
                if let Some(msg) = reply {
                    return Ok(msg);
                }
            }
            E::SessionUpdated(summary) => {
                let new = app.session_by_uuid(summary.uuid).is_none();
                let id = self.summary(app, *summary);
                if app.awaiting_terminal(id) {
                    runtime.enqueue(app.start_terminal(id));
                }
                if new {
                    runtime.emit_session(app, id, naive_runtime::SessionEvent::Create);
                }
            }
            E::SessionDeleted(uuid) => {
                self.subscriptions.remove(&uuid);
                if let Some(id) = app.session_by_uuid(uuid) {
                    app.forget(id);
                }
            }
            E::ProviderUpdated(p) => {
                if let Some(host) = &self.host {
                    runtime
                        .host_providers(host, vec![p.name.clone()])
                        .map_err(other)?;
                }
                self.provider(runtime, app, p);
            }
            E::TurnStarted(uuid, live) => {
                if let Some(id) = app.session_by_uuid(uuid) {
                    self.withdraw_pending(app, id);
                    self.runs.insert(uuid, live.live().run().index);
                    if app.sessions()[id.index()].queued() {
                        let n = app.sessions()[id.index()].has_older();
                        app.workspace_mut().replace_history(id, vec![], n);
                    }
                    app.observe_turn(id, *live);
                }
            }
            E::TurnSteered {
                session,
                run,
                text,
                origin,
            } => {
                if self.runs.get(&session) == Some(&run)
                    && let Some(id) = app.session_by_uuid(session)
                    && let Some(t) = app.sessions()[id.index()].active_turn()
                {
                    let local = t.id;
                    self.suspend_steer(app, id);
                    app.observe_steer(local, text, origin);
                }
            }
            E::AgentEvent(uuid, mut e) => {
                if let Some(id) = app.session_by_uuid(uuid) {
                    match &e {
                        AgentEvent::Title { .. } | AgentEvent::History { .. } => {}
                        AgentEvent::Turn { run, .. }
                        | AgentEvent::Signal { run, .. }
                        | AgentEvent::Background { run, .. }
                        | AgentEvent::Context { run, .. }
                        | AgentEvent::Options { run, .. }
                        | AgentEvent::Directory { run, .. } => {
                            if self.runs.get(&uuid) != Some(&run.index) {
                                return Ok(Msg::Wake);
                            }
                        }
                    }
                    let s = &app.sessions()[id.index()];
                    let run = if matches!(
                        e,
                        AgentEvent::Turn {
                            change: naive_client::Change::Joined(..),
                            ..
                        }
                    ) {
                        RunId {
                            session: id,
                            index: s.turns.len(),
                        }
                    } else {
                        s.latest().map_or(RunId::session(id), |t| t.id)
                    };
                    if matches!(
                        e,
                        AgentEvent::Turn {
                            change: naive_client::Change::Finished(_),
                            ..
                        }
                    ) {
                        self.suspend_steer(app, id);
                    }
                    e.readdress(run);
                    return Ok(Msg::Agent(e));
                }
            }
            E::ReadOnly(uuid, locked) => {
                if let Some(id) = app.session_by_uuid(uuid) {
                    app.set_read_only(id, locked);
                }
            }
            E::Window { token, message } => {
                let (command, accepted) = crate::ipc::Request::local(message, tui, app, runtime)?;
                self.request(C::WindowResult { token, accepted }, None)?;
                if let Some(cmd) = command {
                    return Ok(Msg::Command(cmd));
                }
            }
            E::StorageFailed if self.host.is_some() => {
                app.notify("Remote workspace storage failed".into())
            }
            E::StorageFailed => {
                self.pending.retain(|_, p| {
                    !matches!(
                        p,
                        Pending::Sync(_) | Pending::Search(_) | Pending::Relations(_)
                    )
                });
                return Ok(Msg::StorageFailed);
            }
            E::TerminalAlert(id, alert) => {
                return Ok(Msg::Terminal(vec![naive_client::TerminalEvent {
                    terminal: ResourceId::Terminal(id),
                    visible: false,
                    focused: false,
                    alert,
                }]));
            }
            E::Notice(text) => app.notify(text),
            E::Plugin(message) => {
                runtime
                    .receive_host_plugin(self.host.as_deref(), &message)
                    .map_err(other)?;
                return Ok(Msg::Timer);
            }
            E::TerminalOpened(t) => register(app, tui, t, self.host.clone()),
            E::TerminalTitle { id, title } => tui.terminal_process(app, id, title),
            E::TerminalOutput { id, .. } => {
                tui.feed_terminal(app, id, bytes);
                return Ok(Msg::Terminal(tui.terminal_events(app)));
            }
            E::TerminalResized { id, size, .. } => tui.resize_terminal(id, terminal::grid(size))?,
            E::TerminalExited { id, .. } => {
                self.failed_attach.remove(&id);
                self.viewing.remove(&id);
                tui.feed_terminal(app, id, vec![]);
            }
            E::CheckImages(mut keys) => {
                keys.retain(|k| naive_backend::reuse_image(k));
                self.request(C::CachedImages(keys), None)?;
            }
            _ => {}
        }
        runtime.projection_changed();
        Ok(Msg::Wake)
    }
}

#[cfg(test)]
mod tests;
