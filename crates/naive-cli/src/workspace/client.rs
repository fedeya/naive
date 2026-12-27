use super::*;
use crate::{Frames, server};
use naive_client::{LastResult, ResourceId, SessionId, Summary, TerminalPlacement, TerminalSpec};
use naive_protocol::{SessionStatus as S, Terminal};
use naive_runtime::config;
use naive_tui::{Farewell, TerminalCommand, Tui};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, sleep_until},
};

struct Client {
    tx: mpsc::Sender<Vec<u8>>,
    next: u64,
    known: HashMap<Uuid, SessionSummary>,
    queued: HashSet<Uuid>,
    focus: Option<Uuid>,
    subscriptions: HashSet<Uuid>,
    runs: HashMap<Uuid, usize>,
    pending: HashMap<u64, Pending>,
    viewing: HashSet<u64>,
    colors: Option<[Option<[u8; 3]>; 2]>,
    terminals: mpsc::UnboundedSender<TerminalCommand>,
}
enum Pending {
    History(Uuid),
    Prefetch { session: Uuid, picker: bool },
    ExpiredHistory,
    Discover(u64),
    Open(u64),
    Terminal(TerminalPlacement),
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
    let welcome = match crate::daemon::exchange(&mut stream, &hello, local_socket).await {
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
    if storage_failed {
        app.update(Msg::StorageFailed);
    }
    app.keymap = config.keymap;
    app.panels = config.panels;
    app.titles = config.titles;
    app.default_backend = config.backends.default;
    app.option_defaults = config.backends.options;
    let (tx, rx) = mpsc::channel(256);
    let (commands, mut input) = mpsc::unbounded_channel();
    let mut client = Client::new(tx, commands);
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
    let (mut reader, writer) = tokio::io::split(stream);
    let (incoming, mut events) = mpsc::channel(64);
    let connection = async move {
        let receive = async {
            loop {
                let event = wire::read::<E>(&mut reader).await?;
                let len = match &event {
                    E::Reply {
                        result: Ok(R::TerminalOpened(t)),
                        ..
                    }
                    | E::TerminalReset(t) => t.len,
                    E::Reply {
                        result: Ok(R::File { len, .. }),
                        ..
                    }
                    | E::TerminalOutput { len, .. } => *len,
                    E::Image(h) => h.png.saturating_add(h.source),
                    _ => 0,
                };
                let bytes = wire::payload(&mut reader, len).await?;
                if let E::Image(h) = &event {
                    naive_protocol::frame::image(&mut bytes.as_slice(), h)?;
                    let header: naive_backend::ImageHeader =
                        serde_json::from_value(serde_json::to_value(h)?)?;
                    header.receive(&mut bytes.as_slice()).await?;
                }
                let ending = matches!(event, E::Bye(_) | E::Restart(..));
                if incoming.send((event, bytes)).await.is_err() {
                    return Ok::<_, io::Error>(());
                }
                if ending {
                    return std::future::pending().await;
                }
            }
        };
        tokio::select! {r=receive=>r,r=wire::write(writer,rx)=>r}
    };
    let (server_side, console) = tokio::io::duplex(65536);
    let (mut connections, mut tui) =
        server::Connections::open(server::Listener::Once(Some(server_side)), None)?;
    tui.appearance = config.appearance;
    for t in terminals {
        register(&mut app, &mut tui, t);
    }
    let (mut processes, jobs) = crate::process::Processes::interactive();
    let ui = async {
        let mut frames = Frames::default();

        let mut sockets = crate::net::Net::new();
        let mut restart = None;
        let mut msg = Msg::Command(first);
        loop {
            let immediate = matches!(msg, Msg::Command(_));
            let update = runtime.update(&mut app, msg);
            if update.redraw {
                frames.request(Instant::now(), immediate);
            }
            for request in runtime.process_requests() {
                processes.apply(
                    request,
                    tui.directory().unwrap_or(std::path::Path::new(".")),
                );
            }
            for request in runtime.net_requests() {
                sockets.apply(request);
            }
            if let Some(text) = runtime.take_clipboard()
                && let Err(reason) = tui.copy(text)
            {
                app.notify(reason.into());
            }
            let colors = Tui::terminal_colors(&runtime);
            if client.colors != Some(colors) {
                client.colors = Some(colors);
                client.request(C::TerminalColors(colors), None)?;
            }
            client.sync(&mut app, &update.effect)?;
            match update.effect {
                Effect::Restart { .. } if remote => {
                    app.notify("Restart is only available on the local computer".into());
                    frames.request(Instant::now(), true);
                }
                Effect::Restart { force: false, data } if processes.len() > 0 => {
                    restart = Some((Instant::now() + crate::PATIENCE, data))
                }
                effect => client.effect(&mut app, &mut tui, effect)?,
            }
            for message in runtime.drain_plugins() {
                client.send(ClientFrame::Plugin(message.message), &[])?;
            }
            msg = loop {
                if let Some((deadline, _)) = &restart
                    && (*deadline <= Instant::now() || processes.len() == 0)
                {
                    if processes.len() == 0 {
                        let data = restart.take().and_then(|(_, data)| data);
                        client.request(C::Restart { force: false, data }, None)?;
                    } else {
                        restart = None;
                        app.notify("Cannot restart · client processes still running".into());
                        frames.request(Instant::now(), true);
                    }
                }
                if tui.is_attached() {
                    connections.finished(true, false);
                }
                if frames.take_due(Instant::now()) {
                    tui.draw(&mut app, &mut runtime);
                    client.sync_terminals(&app, &mut tui)?;
                }
                let timer = runtime.next_timer().map(Instant::from_std);
                tokio::select! {
                    _ = sleep_until(restart.as_ref().map_or_else(Instant::now, |p| p.0)), if restart.is_some() => {}
                    _ = connections.next() => {}
                    _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => break Msg::Timer,
                    _ = sleep_until(frames.due.unwrap_or_else(Instant::now)), if frames.due.is_some() => {}
                    (id, event) = processes.next() => break Msg::Process(id, event),
                    (id, event) = sockets.next() => break Msg::Net(id, event),
                    Some(command) = input.recv() => match command {
                        TerminalCommand::Write(id, bytes) => client.binary(C::TerminalInput { id, len: bytes.len() as u32 }, &bytes, None)?,
                        TerminalCommand::Resize(id, size) => client.request(C::TerminalResize { id, size: terminal::size(size) }, None)?,
                    },
                    Some((event, bytes)) = events.recv() => match event {
                        E::Bye(text) => return Ok(Some(Farewell::Bye(text))),
                        E::Window { .. } if remote => continue,
                        E::Restart(..) if remote => return Err(other("Remote workspace restarted")),
                        E::Restart(path, data) => return Ok(Some(Farewell::Restart(path.0, data))),
                        event => break client.event(&mut app, &mut runtime, &mut tui, event, bytes)?
                    },
                    command = tui.next_command(&mut app), if !tui.awaiting_terminal(&app) => match command {
                        Some(command) => break Msg::Command(command),
                        None => frames.request(Instant::now(), true),
                    }
                }
            };
        }
    };
    let shutdown = crate::signals()?;
    crate::attach::attach(console, jobs, async {
        tokio::select! {
            biased;
            result = ui => result,
            result = shutdown => { result?; Ok(Some(Farewell::Bye(String::new()))) }
            result = connection => { result?; Err(other("Naive stopped unexpectedly")) }
        }
    })
    .await
}
fn register(app: &mut App, tui: &mut Tui, t: Terminal) {
    app.register_terminal(
        t.id,
        TerminalSpec {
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
    fn new(tx: mpsc::Sender<Vec<u8>>, commands: mpsc::UnboundedSender<TerminalCommand>) -> Self {
        Self {
            tx,
            next: 0,
            known: HashMap::new(),
            queued: HashSet::new(),
            focus: None,
            subscriptions: HashSet::new(),
            runs: HashMap::new(),
            pending: HashMap::new(),
            viewing: Default::default(),
            colors: None,
            terminals: commands,
        }
    }

    fn send(&self, frame: ClientFrame, data: &[u8]) -> io::Result<()> {
        self.tx.try_send(wire::encode(&frame, data)?).map_err(other)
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
    fn summary(&mut self, app: &mut App, s: SessionSummary) -> SessionId {
        let summary = Summary {
            completed_at: s.completed_at,
            read_at: if s.unread { 0 } else { s.completed_at },
            result: match s.status {
                S::Completed => Some(LastResult::Completed),
                S::Interrupted => Some(LastResult::Interrupted),
                S::Failed => Some(LastResult::Failed),
                _ => None,
            },
        };
        let record = naive_core::Record {
            uuid: Some(s.uuid),
            project: s.project.as_ref().map(|p| p.0.clone()),
            pending: matches!(s.status, S::Pending | S::Preparing | S::Queued)
                || s.setup_error.is_some(),
            title: s.title.clone(),
            conversation: s.conversation.clone(),
            activity: s.activity,
            summary,
            updated_at: s.updated_at,
            options: s.options.clone(),
            backend: s.backend.clone(),
            stage: s.stage.clone(),
            links: s.links.clone(),
            parent: s.parent_uuid.and_then(|uuid| app.session_by_uuid(uuid)),
            context: s.context,
            ..naive_core::Record::new()
        };
        let id = if let Some(id) = app.session_by_uuid(s.uuid) {
            app.workspace_mut().project(id, s.cwd.0.clone(), record);
            id
        } else {
            app.workspace_mut().restore(s.cwd.0.clone(), record)
        };
        use naive_client::{AdvertisedTurn, Setup};
        let advertised = match s.status {
            S::Queued => Some(AdvertisedTurn::Queued),
            S::Sending => Some(AdvertisedTurn::Sending),
            S::Running if s.needs_input => Some(AdvertisedTurn::NeedsInput),
            S::Running => Some(AdvertisedTurn::Running),
            _ => None,
        };
        if advertised.is_none()
            && !self.subscriptions.contains(&s.uuid)
            && app.sessions()[id.index()].active_turn().is_some()
            && !self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Submit(run) if run.session == id))
        {
            self.suspend_steer(app, id);
            self.runs.remove(&s.uuid);
            app.workspace_mut().discard_active_turn(id);
        }
        if s.setup_error.is_some() && app.sessions()[id.index()].queued() {
            if self.queued.remove(&s.uuid) {
                app.workspace_mut().restore_queued(id);
            } else {
                app.workspace_mut().replace_history(id, vec![], false);
            }
        }
        let setup = match &s.setup_error {
            Some(reason) => Some(Setup::Failed(reason.clone())),
            None if matches!(s.status, S::Preparing | S::Queued) => Some(Setup::Running {
                since: std::time::Instant::now(),
                step: None,
            }),
            None if matches!(s.status, S::Pending) => Some(Setup::Deferred),
            _ => None,
        };
        app.workspace_mut()
            .advertise(id, advertised, setup, s.background);
        self.known.insert(s.uuid, s);
        id
    }
    fn sync_terminals(&mut self, app: &App, tui: &mut Tui) -> io::Result<()> {
        for terminal in app.terminals() {
            let ResourceId::Terminal(id) = terminal.resource else {
                continue;
            };
            if app.terminal_visible(terminal.resource) {
                if self.viewing.insert(id) {
                    self.request(C::AttachTerminal(id), None)?;
                }
            } else if self.viewing.remove(&id) {
                tui.detach_terminal(id);
                self.request(C::DetachTerminal(id), None)?;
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

    fn sync(&mut self, app: &mut App, effect: &Effect) -> io::Result<()> {
        for s in app.sessions() {
            let uuid = s.uuid;
            if s.deleted {
                if self.known.remove(&uuid).is_some() {
                    self.request(C::DeleteSession(uuid), None)?;
                }
                continue;
            }
            if !s.queued() {
                self.queued.remove(&uuid);
            }
            if let Some(old) = self.known.get_mut(&uuid)
                && old.unread
                && app.current().is_some_and(|s| s.uuid == uuid)
            {
                let read = old.mark_read();
                old.unread = false;
                self.request(read, None)?;
            }
            if let Some(old) = self.known.get(&uuid)
                && old.title == s.title
                && old.parent_uuid.is_some() == s.parent.is_some()
                && old.stage == s.stage
                && old.backend == s.backend
                && old.options == s.options
                && old.cwd.0 == s.directory
                && old.links == s.links
                && (!s.queued() || self.queued.contains(&uuid) || matches!(old.status, S::Queued))
            {
                continue;
            }
            let new = SessionSummary::from_session(app.workspace(), s);
            let mut requests = vec![];
            if let Some(old) = self.known.get(&uuid) {
                if old.title != new.title {
                    requests.push(C::SetTitle {
                        session: uuid,
                        title: new.title.clone(),
                    });
                }
                if new.parent_uuid.is_none()
                    && old
                        .parent_uuid
                        .is_some_and(|parent| self.known.contains_key(&parent))
                {
                    requests.push(C::PromoteSession { session: uuid });
                }
                if old.stage != new.stage {
                    requests.push(C::SetStage {
                        session: uuid,
                        stage: new.stage.clone(),
                    });
                }
                if old.backend != new.backend || old.options != new.options {
                    requests.push(C::SetBackend {
                        session: uuid,
                        backend: app.backend(s.id).to_owned(),
                        remember: old.backend == new.backend || s.remember_backend,
                        options: new.options.clone(),
                    });
                }
                if old.cwd != new.cwd {
                    requests.push(C::MoveSession {
                        session: uuid,
                        cwd: new.cwd.clone(),
                    });
                }
                for key in old
                    .links
                    .keys()
                    .chain(new.links.keys().filter(|k| !old.links.contains_key(*k)))
                {
                    if old.links.get(key) != new.links.get(key) {
                        requests.push(C::SetLink {
                            session: uuid,
                            key: key.clone(),
                            value: new.links.get(key).cloned(),
                        });
                    }
                }
            } else {
                requests.push(C::CreateSession {
                    uuid: Some(uuid),
                    cwd: new.cwd.clone(),
                    project: new.project.clone(),
                    parent_uuid: new.parent_uuid,
                    stage: new.stage.clone(),
                    backend: new.backend.clone(),
                    options: new.options.clone(),
                    title: new.title.clone(),
                    links: new.links.clone(),
                    prepare: s.setup.is_some(),
                    conversation: new.conversation.clone(),
                });
                if app.awaiting_terminal(s.id) && s.setup.is_some() {
                    requests.push(C::PrepareCheckout(uuid));
                }
            }
            if s.queued()
                && !self
                    .known
                    .get(&uuid)
                    .is_some_and(|old| matches!(old.status, S::Queued))
                && self.queued.insert(uuid)
            {
                requests.push(C::Submit {
                    session: uuid,
                    text: s.latest().unwrap().prompt.clone(),
                    origin: None,
                });
            }
            self.known.insert(uuid, new);
            for request in requests {
                let pending = matches!(request, C::Submit { .. })
                    .then(|| Pending::Submit(s.latest().unwrap().id));
                self.request(request, pending)?;
            }
        }
        let focus = app.current().map(|s| s.uuid);
        if focus != self.focus {
            self.focus = focus;
            self.request(C::SetFocus { session: focus }, None)?;
        }
        let visible: HashSet<_> = app
            .visible_sessions()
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
        let old = std::mem::replace(&mut self.subscriptions, wanted.clone());
        for &uuid in old.difference(&wanted) {
            let mut canceled = false;
            for pending in self.pending.values_mut() {
                match pending {
                    Pending::History(session) if *session == uuid => {
                        *pending = Pending::ExpiredHistory;
                    }
                    Pending::Prefetch { session, .. } if *session == uuid => {
                        *pending = Pending::ExpiredHistory;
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
            Effect::Discover(id) => self.request(C::ListProjects, Some(Pending::Discover(id))),
            Effect::Open(id, path) => {
                let path = if path.starts_with("~") {
                    path
                } else {
                    std::env::current_dir()?.join(path)
                };
                self.request(C::ResolvePath(HostPath(path)), Some(Pending::Open(id)))
            }
            Effect::Connect(name) => self.request(C::Connect(name), None),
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
                    Action::LoadHistory { cursor, follow, .. } => {
                        if cursor.is_some() {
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
                    Action::Submit(s) => {
                        self.runs.remove(&session);
                        return self.request(
                            C::Submit {
                                session,
                                text: s.text,
                                origin: s.origin,
                            },
                            Some(Pending::Submit(s.run)),
                        );
                    }
                    Action::Steer { text, run: local } => {
                        let (origin, text) = naive_client::Origin::detach(text);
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
        let spec = TerminalSpec { cwd: cwd.0, argv };
        if let Some(Pending::Terminal(placement)) = pending {
            if let Err(reason) = app.show_new_terminal(id, spec, placement) {
                app.notify(reason.into());
                return self.request(C::CloseTerminal(id), None);
            }
            self.viewing.insert(id);
        } else if self.viewing.contains(&id) {
            app.register_terminal(id, spec);
        } else {
            return Ok(());
        }
        tui.attach_terminal(id, terminal::grid(size), self.terminals.clone(), bytes)?;
        tui.terminal_process(app, id, title);
        Ok(())
    }
    fn snapshot(&mut self, app: &mut App, snapshot: SessionSnapshot) {
        let uuid = snapshot.session;
        if let Some(id) = app.session_by_uuid(uuid) {
            let submitting = self
                .pending
                .values()
                .any(|p| matches!(p,Pending::Submit(run) if run.session==id));
            if !submitting || snapshot.live.is_some() || snapshot.queued_prompt.is_some() {
                self.suspend_steer(app, id);
                self.withdraw_pending(app, id);
                self.runs.remove(&uuid);
                app.workspace_mut()
                    .replace_history(id, snapshot.turns, snapshot.has_older);
                if let Some(text) = snapshot.queued_prompt {
                    app.workspace_mut().observe_queue(id, text);
                }
                if let Some(live) = snapshot.live {
                    self.runs.insert(uuid, live.live().run().index);
                    app.observe_turn(id, *live);
                }
            }
        }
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
                self.replay(app, tui, snapshot.terminal, &bytes, None)?;
            }
            E::Reply { id, result } => {
                let pending = self.pending.remove(&id);
                let prefetch = match pending {
                    Some(Pending::Prefetch { session, .. }) => Some(session),
                    _ => None,
                };
                let mut reply = None;
                match (result, pending) {
                    (_, Some(Pending::ExpiredHistory)) => return Ok(Msg::Wake),
                    (Ok(R::Projects(paths)), Some(Pending::Discover(token))) => {
                        return Ok(Msg::Discovered(
                            token,
                            paths.into_iter().map(|p| p.0).collect(),
                        ));
                    }
                    (Ok(R::ResolvedPath(path)), Some(Pending::Open(token))) => {
                        return Ok(Msg::Resolved(token, Ok(path.0)));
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
                        self.queued.remove(&uuid);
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
                            && let Some(conversation) =
                                app.sessions()[id.index()].conversation.clone()
                        {
                            return Ok(Msg::Agent(AgentEvent::History {
                                session: id,
                                conversation,
                                older: has_older.then(|| "daemon".into()),
                                result: Ok(turns),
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
                self.known.remove(&uuid);
                self.subscriptions.remove(&uuid);
                if let Some(id) = app.session_by_uuid(uuid) {
                    app.forget(id);
                }
            }
            E::ProviderUpdated(p) => provider(runtime, app, p),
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
            E::StorageFailed => return Ok(Msg::StorageFailed),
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
                runtime.receive_plugin(None, &message).map_err(other)?;
                return Ok(Msg::Timer);
            }
            E::TerminalOpened(t) => register(app, tui, t),
            E::TerminalTitle { id, title } => tui.terminal_process(app, id, title),
            E::TerminalOutput { id, .. } => {
                tui.feed_terminal(app, id, bytes);
                return Ok(Msg::Terminal(tui.terminal_events(app)));
            }
            E::TerminalResized { id, size, .. } => tui.resize_terminal(id, terminal::grid(size))?,
            E::TerminalExited { id, .. } => {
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
