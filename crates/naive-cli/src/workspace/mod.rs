#[cfg(unix)]
pub mod client;
pub(crate) mod services;
mod terminal;
pub mod wire;
use crate::Agents;
use naive_client::{
    Action, AgentEvent, App, Command, Effect, History, Msg, NewSession, OptionSpec, Response,
    RunId, SessionId, Settings, Uuid,
};
use naive_core::WorkspaceCommand as W;
use naive_protocol::{
    ClientFrame, ClientRequest as C, DaemonEvent as E, DaemonReply as R, HostPath, Provider,
    SessionSnapshot, SessionSummary,
};
use naive_runtime::Runtime;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    path::PathBuf,
};
use tokio::sync::mpsc;
use wire::Outbox;

const CLOSE_TIMEOUT: tokio::time::Duration = tokio::time::Duration::from_secs(1);

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
type Answer = Result<(R, Vec<u8>), String>;
fn ok() -> Answer {
    Ok((R::Ok, vec![]))
}
pub enum Input {
    Join(u64, u64, Outbox, bool),
    Left(u64),
    Title(u64, String),
    Frame(u64, ClientFrame, Vec<u8>),
    Stop(u64, bool, Outbox),
    Done(u64, u64, Answer),
}
#[derive(Debug, PartialEq, Eq)]
pub enum InputOutcome {
    Unchanged,
    Dirty,
    Stop,
}

struct Peer {
    remote: bool,
    out: Outbox,
    failed: bool,
    sessions: HashMap<Uuid, usize>,
    terminals: HashMap<u64, terminal::Viewer>,
    colors: [Option<[u8; 3]>; 2],
    checks: VecDeque<Vec<String>>,
}
impl Peer {
    fn session(&mut self, uuid: Uuid, event: &E) -> bool {
        match self.out.session(uuid, event) {
            Ok(reset) => reset,
            Err(_) => {
                self.failed = true;
                false
            }
        }
    }
    fn send(&mut self, event: &E, data: &[u8]) {
        if self.failed {
            return;
        }
        self.failed = self.out.send(event, data).is_err();
    }
    fn send_image(&mut self, event: &E, data: &[u8]) {
        if self.failed {
            return;
        }
        self.failed = self.out.image(event, data).is_err();
    }
    fn reply(&mut self, id: u64, answer: Answer) {
        let (result, data) = match answer {
            Ok((reply, data)) => (Ok(reply), data),
            Err(reason) => (Err(reason), vec![]),
        };
        self.send(&E::Reply { id, result }, &data)
    }
    fn images(&mut self, keys: Vec<String>) {
        if !keys.is_empty() {
            self.send(&E::CheckImages(keys.clone()), &[]);
            self.checks.push_back(keys);
        }
    }
}

fn client_options(app: &App, backend: &str, specs: &[OptionSpec]) -> Vec<OptionSpec> {
    fn apply(specs: &mut [OptionSpec], defaults: &Settings) {
        for spec in specs {
            if let Some(value) = defaults.get(&spec.id)
                && spec.choices.iter().any(|choice| choice.id == *value)
            {
                spec.default.clone_from(value);
            }
            for choice in &mut spec.choices {
                apply(&mut choice.options, defaults);
            }
        }
    }

    let mut options = specs.to_vec();
    if let Some(defaults) = app.option_defaults.get(backend) {
        apply(&mut options, &defaults.values);
    }
    options
}

fn session_snapshot(s: &naive_core::Session, default: &str) -> SessionSnapshot {
    SessionSnapshot {
        session: s.uuid,
        turns: s.completed().collect(),
        has_older: s.has_older(),
        queued_prompt: s.latest().filter(|_| s.queued()).map(|t| t.prompt.clone()),
        live: s.shared_turn(default).map(Box::new),
    }
}
enum HistoryLoad {
    Recent,
    Follow,
    Older,
}

struct PendingHistory {
    id: u64,
    older_only: bool,
    follow: bool,
    load: Option<HistoryLoad>,
}

impl PendingHistory {
    fn start(&mut self, app: &mut App, runtime: &mut Runtime, id: SessionId) {
        if !app.sessions()[id.index()].syncing
            && let Some(load) = self.load.take()
        {
            runtime.emit(match load {
                HistoryLoad::Recent => app.load_history(id),
                HistoryLoad::Follow if app.history_unsupported(app.backend(id)) => {
                    app.load_history(id)
                }
                HistoryLoad::Follow => app.follow_history(id),
                HistoryLoad::Older => app.load_older(id, 10),
            });
        }
    }
}

#[derive(Default)]
struct Projection {
    locks: Option<naive_store::Locks>,
    known: HashMap<Uuid, (u64, SessionSummary)>,
    published_revision: Option<u64>,
    locked: HashSet<Uuid>,
    providers: HashMap<String, Provider>,
    runs: HashSet<RunId>,
    resets: HashSet<(u64, Uuid)>,
}

#[derive(Default)]
struct HistoryRequests {
    pending: HashMap<(u64, Uuid), PendingHistory>,
    lookups: HashMap<Uuid, (u64, u64)>,
    syncing: HashMap<SessionId, (u64, u64)>,
    sync_reply: Option<(u64, u64, Answer)>,
}

pub struct Hub {
    id: Uuid,
    peers: HashMap<u64, Peer>,
    pub tx: mpsc::Sender<Input>,
    pub rx: mpsc::Receiver<Input>,
    pty: mpsc::UnboundedSender<(u64, naive_pty::PtyEvent)>,
    pub output: mpsc::UnboundedReceiver<(u64, naive_pty::PtyEvent)>,
    next_window: u64,
    windows: HashMap<(u64, u64), crate::ipc::Request>,
    next_shell: u64,
    shells: HashMap<u64, terminal::Shell>,
    projection: Projection,
    history: HistoryRequests,
    pub restart: Option<(bool, Option<String>)>,
}

/// How long a new daemon waits for its first client before exiting when idle.
#[cfg(unix)]
const GRACE: tokio::time::Duration = tokio::time::Duration::from_secs(10);

#[cfg(unix)]
pub enum ServerEvent {
    Peer(Box<Input>),
    Output(u64, naive_pty::PtyEvent),
    Accepted,
}

#[cfg(unix)]
pub struct Server {
    listener: Option<crate::daemon::Listener>,
    grace: Option<tokio::time::Instant>,
    tasks: tokio::task::JoinSet<()>,
    last_id: u64,
    pub hub: Hub,
}

#[cfg(unix)]
impl Server {
    pub fn open(lock: &crate::daemon::Lock, locks: Option<naive_store::Locks>) -> io::Result<Self> {
        let mut hub = Hub::new();
        hub.projection.locks = locks;
        Ok(Self {
            listener: Some(lock.listen()?),
            grace: Some(tokio::time::Instant::now() + GRACE),
            tasks: tokio::task::JoinSet::new(),
            last_id: 0,
            hub,
        })
    }

    pub async fn next_event(&mut self) -> ServerEvent {
        let Some(listener) = &self.listener else {
            return std::future::pending().await;
        };
        tokio::select! {
            Some(input) = self.hub.rx.recv() => ServerEvent::Peer(Box::new(input)),
            Some((id, event)) = self.hub.output.recv() => ServerEvent::Output(id, event),
            (stream, remote) = listener.accept() => {
                while self.tasks.try_join_next().is_some() {}
                self.last_id += 1;
                let id = self.last_id;
                let tx = self.hub.tx.clone();
                self.tasks.spawn(async move {
                    let _ = wire::serve(stream, id, tx, remote).await;
                });
                ServerEvent::Accepted
            }
            _ = tokio::time::sleep_until(self.grace.unwrap_or_else(tokio::time::Instant::now)), if self.grace.is_some() => {
                ServerEvent::Accepted
            }
        }
    }

    pub fn finished(&mut self, idle: bool) -> bool {
        let attached = self.hub.attached();
        if attached
            || self
                .grace
                .is_some_and(|until| until <= tokio::time::Instant::now())
        {
            self.grace = None;
        }
        !attached && self.grace.is_none() && idle
    }

    /// Notify connected peers, unlink sockets, and wait briefly for peer tasks to flush.
    pub async fn close(mut self) {
        self.hub.close();
        self.listener = None;
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
            while self.tasks.join_next().await.is_some() {}
        })
        .await;
    }
}
impl Hub {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(128);
        let (pty, output) = mpsc::unbounded_channel();
        Self {
            id: Uuid::now_v7(),
            peers: Default::default(),
            tx,
            rx,
            pty,
            output,
            next_window: 0,
            windows: HashMap::new(),
            next_shell: 0,
            shells: Default::default(),
            projection: Default::default(),
            history: Default::default(),
            restart: None,
        }
    }
    pub fn has_locked(&self) -> bool {
        !self.projection.locked.is_empty()
    }

    pub async fn scan_ownership(&mut self, app: &App) {
        use naive_core::SessionLocks;
        let Some(locks) = self
            .projection
            .locks
            .clone()
            .filter(|_| app.has_external_locks())
        else {
            return self.refresh_ownership(app);
        };
        let sessions: Vec<_> = app
            .live_sessions()
            .filter(|s| s.host.is_none())
            .map(|s| s.uuid)
            .collect();
        let reserved = tokio::task::spawn_blocking(move || {
            locks.refresh_reserved();
            sessions
                .into_iter()
                .filter(|uuid| locks.reserved(*uuid))
                .collect::<HashSet<_>>()
        })
        .await;
        match reserved {
            Ok(reserved) => self.publish_ownership(app, &reserved),
            Err(error) => eprintln!("Could not refresh session locks · {error}"),
        }
    }

    pub fn refresh_ownership(&mut self, app: &App) {
        if !app.has_external_locks() && self.projection.locked.is_empty() {
            return;
        }
        app.refresh_external_locks();
        self.publish_ownership(app, &HashSet::new());
    }

    fn publish_ownership(&mut self, app: &App, reserved: &HashSet<Uuid>) {
        for s in app.live_sessions() {
            let locked = reserved.contains(&s.uuid) || app.read_only(s.id);
            let changed = if locked {
                self.projection.locked.insert(s.uuid)
            } else {
                self.projection.locked.remove(&s.uuid)
            };
            if changed {
                self.broadcast(&E::ReadOnly(s.uuid, locked));
            }
        }
    }
    pub fn attached(&self) -> bool {
        !self.peers.is_empty()
    }
    pub fn broadcast(&mut self, event: &E) {
        for p in self.peers.values_mut() {
            p.send(event, &[])
        }
    }
    pub fn close(&mut self) {
        self.broadcast(&E::Bye("Naive stopped".into()));
        self.peers.clear();
    }
    fn plugins(&mut self, runtime: &mut Runtime) {
        for msg in runtime.drain_plugins() {
            let event = E::Plugin(msg.message);
            if let Some(id) = msg.peer_id {
                if let Some(p) = self.peers.get_mut(&id) {
                    p.send(&event, &[])
                }
            } else {
                self.broadcast(&event)
            }
        }
    }
    fn disconnect(&mut self, id: u64, runtime: &mut Runtime) {
        self.plugins(runtime);
        if let Some(peer) = self.peers.remove(&id) {
            for shell in peer.terminals.into_keys() {
                self.reclaim(shell, id);
            }
            self.windows.retain(|(peer, _), _| *peer != id);
            self.history.pending.retain(|(peer, _), _| *peer != id);
            let _ = runtime.disconnect_peer(id);
        }
    }
    /// Show viewers a message that this process is about to apply. Both use the
    /// duration that this sets on a finished turn without one.
    pub fn before(&mut self, app: &App, msg: &mut Msg) {
        let (name, caps, options) = match msg {
            Msg::Searched(token, result) => {
                if let Some((peer, id)) = self.history.lookups.remove(token)
                    && let Some(p) = self.peers.get_mut(&peer)
                {
                    p.reply(
                        id,
                        std::mem::replace(result, Ok(Default::default()))
                            .map(|page| (R::SearchResults(page), vec![])),
                    );
                }
                return;
            }
            Msg::Related(token, result) => {
                if let Some((peer, id)) = self.history.lookups.remove(token)
                    && let Some(p) = self.peers.get_mut(&peer)
                {
                    p.reply(
                        id,
                        std::mem::replace(result, Ok(vec![]))
                            .map(|found| (R::TurnRelations(found), vec![])),
                    );
                }
                return;
            }
            Msg::HistorySynced(sid, result) => {
                if matches!(result, Ok(1..)) {
                    let uuid = app.sessions()[sid.index()].uuid;
                    for &peer in self.peers.keys() {
                        if let Some(request) = self.history.pending.get_mut(&(peer, uuid)) {
                            request.older_only = false;
                        } else {
                            self.projection.resets.insert((peer, uuid));
                        }
                    }
                }
                if let Some((peer, id)) = self.history.syncing.remove(sid) {
                    self.history.sync_reply = Some((
                        peer,
                        id,
                        result.clone().map(|n| (R::HistorySynced(n), vec![])),
                    ));
                }
                return;
            }
            Msg::StorageFailed => {
                self.history.lookups.clear();
                self.history.syncing.clear();
                return self.broadcast(&E::StorageFailed);
            }
            Msg::BackendCapabilities(n, c) => (n, Some(*c), None),
            Msg::BackendOptions(n, o) => (n, None, Some(o)),
            Msg::Agent(event) => {
                let Some(s) = app.workspace().get(event.session()) else {
                    return;
                };
                if matches!(event, AgentEvent::History { .. }) {
                    return;
                }
                if let AgentEvent::Turn {
                    run,
                    change: naive_client::Change::Finished(_),
                    duration_ms: duration_ms @ None,
                    ..
                } = event
                {
                    let run = s.local_run(*run);
                    *duration_ms = s
                        .active_turn()
                        .filter(|t| t.id == run)
                        .and_then(|t| t.elapsed_ms());
                }
                let event = E::AgentEvent(s.uuid, event.clone());
                let keys = services::images(&event);
                for (&peer, p) in &mut self.peers {
                    let Some(count) = p.sessions.get_mut(&s.uuid) else {
                        continue;
                    };
                    if self
                        .history
                        .pending
                        .get(&(peer, s.uuid))
                        .is_some_and(|request| !request.older_only)
                    {
                        continue;
                    }
                    if matches!(
                        event,
                        E::AgentEvent(
                            _,
                            AgentEvent::Turn {
                                change: naive_client::Change::Finished(_),
                                ..
                            }
                        )
                    ) {
                        *count += 1;
                    }
                    if p.session(s.uuid, &event) {
                        self.projection.resets.insert((peer, s.uuid));
                    } else {
                        p.images(keys.clone());
                    }
                }
                return;
            }
            _ => return,
        };
        let p = self
            .projection
            .providers
            .entry(name.clone())
            .or_insert_with(|| Provider {
                name: name.clone(),
                offline: None,
                capabilities: naive_client::Capabilities {
                    history: false,
                    interrupt: false,
                    steer: false,
                    respond: false,
                },
                options: vec![],
            });
        if let Some(c) = caps {
            p.capabilities = c;
        }
        if let Some(o) = options {
            p.options = client_options(app, name, o);
        }
        let event = E::ProviderUpdated(p.clone());
        self.broadcast(&event);
    }
    pub fn publish(&mut self, app: &mut App, runtime: &mut Runtime) -> bool {
        if self.attached()
            && let Some(text) = app.take_notice()
        {
            self.broadcast(&E::Notice(text));
        }
        self.plugins(runtime);
        let revision = app.workspace().summary_revision();
        if self.projection.published_revision != Some(revision) {
            self.projection.published_revision = Some(revision);
            for s in app.sessions() {
                let uuid = s.uuid;
                if s.deleted {
                    self.projection.locked.remove(&uuid);
                    if self.projection.known.remove(&uuid).is_some() {
                        self.broadcast(&E::SessionDeleted(uuid));
                    }
                    continue;
                }
                if self
                    .projection
                    .known
                    .get(&uuid)
                    .is_some_and(|(known_rev, _)| *known_rev == s.summary_revision)
                {
                    continue;
                }
                let summary = SessionSummary::from_session(app.workspace(), s);
                let changed = self
                    .projection
                    .known
                    .get(&uuid)
                    .is_none_or(|(_, old)| old != &summary);
                self.projection
                    .known
                    .insert(uuid, (s.summary_revision, summary.clone()));
                if changed {
                    self.broadcast(&E::SessionUpdated(Box::new(summary)));
                }
                if let Some(turn) = s.active_turn()
                    && self.projection.runs.insert(turn.id)
                    && let Some(shared) = s.shared_turn(&app.default_backend)
                {
                    let event = E::TurnStarted(uuid, Box::new(shared));
                    for (&peer, p) in &mut self.peers {
                        if p.sessions.contains_key(&uuid)
                            && self
                                .history
                                .pending
                                .get(&(peer, uuid))
                                .is_none_or(|request| request.older_only)
                            && p.session(uuid, &event)
                        {
                            self.projection.resets.insert((peer, uuid));
                        }
                    }
                }
            }
            self.projection.runs.retain(|run| {
                app.workspace()
                    .get(run.session)
                    .and_then(|s| s.active_turn())
                    .is_some_and(|t| t.id == *run)
            });
        }
        for (peer, uuid) in self.projection.resets.drain() {
            let Some(p) = self.peers.get_mut(&peer) else {
                continue;
            };
            let Some(count) = p.sessions.get_mut(&uuid) else {
                continue;
            };
            let Some(s) = app
                .session_by_uuid(uuid)
                .and_then(|id| app.workspace().get(id))
            else {
                continue;
            };
            let snapshot = session_snapshot(s, &app.default_backend);
            *count = snapshot.turns.len();
            let event = E::SessionReset(Box::new(snapshot));
            p.images(services::images(&event));
            p.session(uuid, &event);
        }
        if let Some((peer, id, answer)) = self.history.sync_reply.take()
            && let Some(p) = self.peers.get_mut(&peer)
        {
            p.reply(id, answer);
        }
        self.history.pending.retain(|&(peer, uuid), request| {
            let Some(p) = self.peers.get_mut(&peer) else {
                return false;
            };
            let id = request.id;
            let older = request.older_only;
            let Some(sid) = app.session_by_uuid(uuid) else {
                p.reply(id, Err("Unknown session".into()));
                return false;
            };
            let Some(count) = p.sessions.get_mut(&uuid) else {
                p.reply(id, Err("Subscription ended".into()));
                return false;
            };
            request.start(app, runtime, sid);
            let s = &app.sessions()[sid.index()];
            if s.syncing || s.pagination.history == History::Loading || s.pagination.loading_older {
                return true;
            }
            let notice = if request.follow {
                app.history_available(app.backend(sid)).err()
            } else if !older && s.pagination.older_failed && s.turns.is_empty() {
                s.meta
                    .conversation
                    .as_ref()
                    .and_then(|c| app.history_available(&c.provider).err())
            } else {
                None
            };
            if s.pagination.history != History::Ready
                && let Some(reason) = notice
            {
                p.reply(id, Err(reason));
                return false;
            }
            if let History::Failed(reason) = &s.pagination.history {
                p.reply(id, Err(reason.clone()));
                return false;
            }
            if older && s.pagination.older_failed && s.completed().count() <= *count {
                p.reply(id, Err("Failed to load earlier history".into()));
                return false;
            }
            let reply = if older {
                let mut turns: Vec<_> = s.completed().collect();
                turns.truncate(turns.len().saturating_sub(*count));
                *count += turns.len();
                R::Older {
                    session: uuid,
                    turns,
                    has_older: s.has_older(),
                }
            } else {
                let snapshot = session_snapshot(s, &app.default_backend);
                *count = snapshot.turns.len();
                R::SessionSnapshot(snapshot)
            };
            let event = E::Reply {
                id,
                result: Ok(reply),
            };
            p.images(services::images(&event));
            p.send(&event, &[]);
            if let Some(reason) = notice {
                p.send(&E::Notice(reason), &[]);
            }
            false
        });
        self.drop_failed(runtime)
    }
    pub fn drop_failed(&mut self, runtime: &mut Runtime) -> bool {
        let failed: Vec<_> = self
            .peers
            .iter()
            .filter_map(|(&id, p)| p.failed.then_some(id))
            .collect();
        for &id in &failed {
            self.disconnect(id, runtime);
        }
        !failed.is_empty()
    }
    pub async fn input(
        &mut self,
        input: Input,
        app: &mut App,
        runtime: &mut Runtime,
        agents: &mut Agents,
        control: Option<PathBuf>,
        work: Option<String>,
    ) -> InputOutcome {
        let mut outcome = InputOutcome::Unchanged;
        self.plugins(runtime);
        match input {
            Input::Stop(id, force, out) => {
                let result = if force {
                    Ok(R::Ok)
                } else if agents.unavailable() {
                    Err(
                        "An agent process did not respond · try :restart or `naive stop --force`"
                            .into(),
                    )
                } else if let Some(work) = work {
                    Err(format!(
                        "{work} still running · `naive stop --force` ends that work"
                    ))
                } else {
                    Ok(R::Ok)
                };
                let stop = result.is_ok();
                let _ = out.send(&E::Reply { id, result }, &[]);
                return if stop {
                    InputOutcome::Stop
                } else {
                    InputOutcome::Unchanged
                };
            }
            Input::Join(peer, id, out, remote) => {
                let mut p = Peer {
                    remote,
                    out,
                    failed: false,
                    sessions: Default::default(),
                    terminals: Default::default(),
                    colors: Default::default(),
                    checks: Default::default(),
                };
                p.reply(
                    id,
                    Ok((
                        R::Welcome {
                            version: naive_protocol::VERSION,
                            daemon_id: self.id,
                            storage_failed: app.storage_failed(),
                            default_backend: Some(app.default_backend.clone()),
                            backends: runtime.backend_names().unwrap_or_default(),
                            host_label: if remote { "remote" } else { "local" }.into(),
                            capabilities: naive_protocol::WorkspaceCapabilities {
                                remote,
                                control: if remote {
                                    None
                                } else {
                                    control.map(naive_protocol::HostPath)
                                },
                                sync_history: !remote,
                                search_turns: !remote,
                                turn_relations: !remote,
                            },
                            providers: app
                                .providers()
                                .map(|(name, capabilities, options)| Provider {
                                    name: name.to_owned(),
                                    capabilities,
                                    options: client_options(app, name, options),
                                    offline: None,
                                })
                                .collect(),
                            sessions: app
                                .live_sessions()
                                .map(|s| SessionSummary::from_session(app.workspace(), s))
                                .collect(),
                            terminals: self.shells.values().map(|s| s.info()).collect(),
                        },
                        vec![],
                    )),
                );
                self.scan_ownership(app).await;
                for &uuid in &self.projection.locked {
                    p.send(&E::ReadOnly(uuid, true), &[]);
                }
                self.peers.insert(peer, p);
                if runtime.connect_scoped_peer(peer, remote).is_err() {
                    self.disconnect(peer, runtime);
                }
            }
            Input::Title(id, title) => {
                if let Some(shell) = self.shells.get_mut(&id) {
                    shell.title.clone_from(&title);
                    self.broadcast(&E::TerminalTitle { id, title });
                }
            }
            Input::Left(peer) => self.disconnect(peer, runtime),
            Input::Done(peer, id, result) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.reply(id, result)
                }
            }
            Input::Frame(peer, frame, data) => {
                let Some(remote) = self.peers.get(&peer).map(|p| p.remote) else {
                    return InputOutcome::Unchanged;
                };
                let ClientFrame::Request { id, request } = frame else {
                    let ClientFrame::Plugin(message) = frame else {
                        unreachable!()
                    };
                    if runtime.receive_plugin(Some(peer), &message).is_err() {
                        self.disconnect(peer, runtime);
                    }
                    return InputOutcome::Unchanged;
                };
                let control = if remote { None } else { control };
                match request {
                    C::Stop { .. }
                    | C::Restart { .. }
                    | C::WindowResult { .. }
                    | C::SearchTurns(_)
                    | C::TurnRelations(_)
                    | C::SyncHistory(_)
                        if remote =>
                    {
                        if let Some(p) = self.peers.get_mut(&peer) {
                            p.reply(
                                id,
                                Err("Local workspace control is unavailable remotely".into()),
                            );
                        }
                    }
                    C::Detach => {
                        let message = work
                            .map_or_else(String::new, |w| format!("Detached · {w} still running"));
                        if let Some(p) = self.peers.get_mut(&peer) {
                            p.send(&E::Bye(message), &[]);
                        }
                        self.disconnect(peer, runtime);
                    }
                    C::ListProjects | C::ResolvePath(_) => {
                        let tx = self.tx.clone();
                        tokio::spawn(async move {
                            let result = services::handle(request).await;
                            let _ = tx.send(Input::Done(peer, id, result)).await;
                        });
                    }
                    C::SearchTurns(_) | C::TurnRelations(_) if app.storage_failed() => {
                        if let Some(p) = self.peers.get_mut(&peer) {
                            p.reply(id, Err("Local history storage is unavailable".into()));
                        }
                    }
                    C::SearchTurns(query) => {
                        let token = Uuid::now_v7();
                        self.history.lookups.insert(token, (peer, id));
                        runtime.emit(Effect::Search(token, query));
                    }
                    C::TurnRelations(request) => {
                        let token = Uuid::now_v7();
                        self.history.lookups.insert(token, (peer, id));
                        runtime.emit(Effect::Relations(token, request));
                    }
                    C::SyncHistory(uuid) => {
                        let result =
                            app.session_by_uuid(uuid)
                                .ok_or("Unknown session")
                                .and_then(|sid| {
                                    if self.history.syncing.contains_key(&sid)
                                        || app.sessions()[sid.index()].syncing
                                    {
                                        return Err("Session is busy");
                                    }
                                    self.history.syncing.insert(sid, (peer, id));
                                    runtime.emit(Effect::Sync(sid));
                                    Ok(())
                                });
                        if let Err(reason) = result
                            && let Some(p) = self.peers.get_mut(&peer)
                        {
                            p.reply(id, Err(reason.into()))
                        }
                    }
                    C::SubscribeSession { session: uuid, .. } | C::LoadOlder(uuid) => {
                        let older = matches!(request, C::LoadOlder(_));
                        let Some(sid) = app.session_by_uuid(uuid) else {
                            if let Some(p) = self.peers.get_mut(&peer) {
                                p.reply(id, Err("Unknown session".into()));
                            }
                            return InputOutcome::Unchanged;
                        };
                        let Some(p) = self.peers.get_mut(&peer) else {
                            return InputOutcome::Unchanged;
                        };
                        let count = p.sessions.entry(uuid).or_default();
                        let s = &app.sessions()[sid.index()];
                        let load = if matches!(request, C::SubscribeSession { follow: true, .. }) {
                            Some(HistoryLoad::Follow)
                        } else if !older || s.pagination.history == History::Unloaded {
                            Some(HistoryLoad::Recent)
                        } else if s.turns.len() <= *count + usize::from(s.active_turn().is_some()) {
                            Some(HistoryLoad::Older)
                        } else {
                            None
                        };
                        let mut pending = PendingHistory {
                            id,
                            older_only: older,
                            follow: matches!(load, Some(HistoryLoad::Follow)),
                            load,
                        };
                        pending.start(app, runtime, sid);
                        if let Some(prev) = self.history.pending.insert((peer, uuid), pending) {
                            p.reply(prev.id, Err("Subscription replaced".into()));
                        }
                    }
                    C::CloseTerminal(shell) => self.close_shell(peer, id, shell),
                    C::TerminalColors(_)
                    | C::OpenTerminal { .. }
                    | C::AttachTerminal(_)
                    | C::DetachTerminal(_)
                    | C::TerminalInput { .. }
                    | C::TerminalResize { .. } => {
                        let result = self.terminal(peer, request, data, control, app).await;
                        if let Some(p) = self.peers.get_mut(&peer) {
                            p.reply(id, result);
                        }
                    }
                    _ => {
                        let edited = match &request {
                            C::Session(W::SetBackend { session, .. })
                            | C::Session(W::SetTitle { session, .. })
                            | C::Session(W::PromoteSession { session })
                            | C::Session(W::SetStage { session, .. })
                            | C::Session(W::SetLink { session, .. }) => Some(*session),
                            _ => None,
                        };
                        let result = self.request(peer, request, app, runtime, agents).map(
                            |(reply, change)| {
                                outcome = change;
                                (reply, vec![])
                            },
                        );
                        if let Some(p) = self.peers.get_mut(&peer) {
                            if result.is_err()
                                && let Some(s) = edited
                                    .and_then(|uuid| app.session_by_uuid(uuid))
                                    .and_then(|id| app.workspace().get(id))
                            {
                                p.send(
                                    &E::SessionUpdated(Box::new(SessionSummary::from_session(
                                        app.workspace(),
                                        s,
                                    ))),
                                    &[],
                                );
                            }
                            p.reply(id, result);
                        }
                    }
                }
            }
        }
        outcome
    }
    fn request(
        &mut self,
        peer: u64,
        request: C,
        app: &mut App,
        runtime: &mut Runtime,
        agents: &mut Agents,
    ) -> Result<(R, InputOutcome), String> {
        let session = |uuid| {
            app.session_by_uuid(uuid)
                .ok_or_else(|| "Unknown session".to_owned())
        };
        let active = |uuid, index| {
            let id = session(uuid)?;
            app.sessions()[id.index()]
                .active_turn()
                .filter(|t| t.id.index == index)
                .map(|t| t.id)
                .ok_or_else(|| "Turn ended".to_owned())
        };
        let effect = match request {
            C::Restart { force, data } => {
                self.restart = Some((force, data));
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::SetFocus { session } => {
                if runtime.set_peer_focus(peer, session).is_err() {
                    self.disconnect(peer, runtime);
                }
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::UnsubscribeSession(uuid) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.sessions.remove(&uuid);
                }
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::CachedImages(keys) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    services::cached(p, keys)?;
                }
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::Connect(name) => {
                agents.connect(&name);
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::Session(W::CreateSession {
                uuid,
                cwd,
                parent_uuid,
                meta,
                prepare,
                ..
            }) => {
                if app.sessions().iter().any(|s| s.uuid == uuid) {
                    return Err("Duplicate session".into());
                }
                let new = NewSession {
                    host: None,
                    conversation: meta.conversation,
                    project: meta.project,
                    parent: parent_uuid.map(session).transpose()?,
                    stage: meta.stage,
                    backend: meta.backend,
                    options: meta.options,
                    title: meta.title,
                    links: meta.links,
                    prepare,
                    background: true,
                    prompt: None,
                };
                let (id, effect) = app.create_shared(cwd, new, Some(uuid))?;
                runtime.emit(effect);
                runtime.emit_session(app, id, naive_runtime::SessionEvent::Create);
                return Ok((
                    R::SessionCreated(app.sessions()[id.index()].uuid),
                    InputOutcome::Dirty,
                ));
            }
            C::WindowResult { token, accepted } => {
                if let Some(request) = self.windows.remove(&(peer, token)) {
                    request.finish(accepted)
                }
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::Session(W::MarkRead {
                session: uuid,
                completed_at: through,
            }) => {
                let id = session(uuid)?;
                let through = through.min(app.sessions()[id.index()].summary.completed_at);
                if through <= app.sessions()[id.index()].summary.read_at {
                    return Ok((R::Ok, InputOutcome::Unchanged));
                }
                app.workspace_mut().mark_read(id, through);
                Effect::None
            }
            C::Session(W::Submit {
                session: uuid,
                text,
                origin,
                ..
            }) => {
                let id = session(uuid)?;
                if app.sessions()[id.index()].queued() {
                    return Err("A prompt is already queued".into());
                }
                let e = app.submit_shared(id, text, origin);
                if e == Effect::None && !app.sessions()[id.index()].queued() {
                    return Err("Session is not ready".into());
                }
                e
            }
            C::Steer {
                session: uuid,
                run,
                text,
                origin,
            } => {
                let id = active(uuid, run)?.session;
                let e = app.steer(id, text.clone(), origin.clone());
                if e == Effect::None {
                    return Err("Cannot steer this turn".into());
                }
                let event = E::TurnSteered {
                    session: uuid,
                    run,
                    text,
                    origin,
                };
                for (&other, p) in &mut self.peers {
                    if other != peer && p.sessions.contains_key(&uuid) && p.session(uuid, &event) {
                        self.projection.resets.insert((other, uuid));
                    }
                }
                e
            }
            C::Interrupt { session: uuid, run } => {
                runtime.emit(Effect::Agent(Action::Interrupt(active(uuid, run)?)));
                return Ok((R::Ok, InputOutcome::Unchanged));
            }
            C::RespondRequest {
                session: uuid,
                run,
                request,
                action,
                text,
            } => {
                let response = Response {
                    run: active(uuid, run)?,
                    request,
                    action,
                    text,
                };
                Effect::Agent(
                    app.workspace_mut()
                        .respond(response)
                        .ok_or("Request or action is no longer available")?,
                )
            }
            C::Session(W::SetBackend {
                session: uuid,
                backend,
                remember,
                options,
            }) => app
                .change_backend(session(uuid)?, backend, remember, options)
                .ok_or("Cannot change backend")?,
            C::Session(W::SetTitle {
                session: uuid,
                title,
            }) => {
                let id = session(uuid)?;
                let changed = match title {
                    Some(title) => app.set_title(id, title),
                    None => app.clear_title(id),
                };
                if !changed {
                    return Err("Cannot change title".into());
                }
                Effect::None
            }
            C::Session(W::PromoteSession { session: uuid }) => {
                if !app.promote(session(uuid)?) {
                    return Err("Cannot promote session".into());
                }
                Effect::None
            }
            C::Session(W::SetStage {
                session: uuid,
                stage,
            }) => {
                if !app.set_stage(session(uuid)?, stage) {
                    return Err("Cannot change stage".into());
                }
                Effect::None
            }
            C::Session(W::SetLink {
                session: uuid,
                key,
                value,
            }) => {
                if !app.set_link(session(uuid)?, key, value) {
                    return Err("Cannot change link".into());
                }
                Effect::None
            }
            C::Session(W::DeleteSession { session: uuid }) => {
                if !app.delete(session(uuid)?) {
                    return Err("Cannot delete session".into());
                }
                Effect::None
            }
            C::Session(W::MoveSession {
                session: uuid,
                cwd,
                project,
            }) => {
                let project = match project {
                    Some(path) if path == cwd => naive_client::MoveProject::Directory,
                    Some(path) => naive_client::MoveProject::Path(path),
                    None => naive_client::MoveProject::Keep,
                };
                app.relocate(session(uuid)?, cwd, project, false)?.1
            }
            C::Session(W::PrepareCheckout { session: uuid }) => {
                let id = session(uuid)?;
                if !app.begin_setup(id) {
                    return Err("Checkout is not pending".into());
                }
                runtime.prepare(app, id).map_err(err)?;
                Effect::None
            }
            _ => return Err("Invalid workspace request".into()),
        };
        runtime.emit(effect);
        Ok((R::Ok, InputOutcome::Dirty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn daemon_scans_the_stores_shared_reservations() {
        let dir = tempfile::tempdir().unwrap();
        let uuid = Uuid::now_v7();
        let reservation = naive_store::reserve_turn(dir.path(), uuid).unwrap();
        let (mut local, locks) = crate::storage::LocalWorkspace::open_with_locks(dir.path())
            .await
            .unwrap();
        let mut record = naive_core::Record::new();
        record.uuid = Some(uuid);
        local.app.workspace_mut().restore(dir.path().into(), record);
        let mut hub = Hub::new();
        hub.projection.locks = Some(locks.unwrap());
        hub.scan_ownership(&local.app).await;
        assert!(hub.projection.locked.contains(&uuid));
        drop(reservation);
        hub.scan_ownership(&local.app).await;
        assert!(!hub.has_locked() && !local.app.has_external_locks());
        drop(local.saves);
        local.writer.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn refused_metadata_edits_return_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        let id = app.workspace_mut().create(dir.path().into());
        app.set_read_only(id, true);
        let session = app.sessions()[id.index()].uuid;
        for request in [
            C::Session(W::SetBackend {
                session,
                backend: "other".into(),
                remember: true,
                options: Default::default(),
            }),
            C::Session(W::PromoteSession { session }),
            C::Session(W::SetStage {
                session,
                stage: Some("new".into()),
            }),
            C::Session(W::SetTitle {
                session,
                title: Some("new".into()),
            }),
            C::Session(W::SetTitle {
                session,
                title: None,
            }),
            C::Session(W::SetLink {
                session,
                key: "key".into(),
                value: Some("value".into()),
            }),
        ] {
            assert!(
                hub.request(1, request, &mut app, &mut config.runtime, &mut agents)
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn unknown_history_requests_return_session_error() {
        let dir = tempfile::tempdir().unwrap();
        let config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut runtime = config.runtime;
        runtime.attach_bridge().unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        let (out, _wake) = Outbox::new();
        hub.input(
            Input::Join(1, 1, out, false),
            &mut app,
            &mut runtime,
            &mut agents,
            None,
            None,
        )
        .await;
        let session = Uuid::now_v7();
        for (id, request) in [
            (
                2,
                C::SubscribeSession {
                    session,
                    follow: false,
                },
            ),
            (3, C::LoadOlder(session)),
        ] {
            let input = Input::Frame(1, ClientFrame::Request { id, request }, vec![]);
            assert_eq!(
                hub.input(input, &mut app, &mut runtime, &mut agents, None, None)
                    .await,
                InputOutcome::Unchanged
            );
            assert!(hub.peers[&1].out.events().iter().any(|event| {
                matches!(event, E::Reply {id: found, result: Err(reason)} if *found == id && reason == "Unknown session")
            }));
        }
    }

    #[tokio::test]
    async fn submit_queues_a_save_even_while_checkout_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut runtime = config.runtime;
        runtime.attach_bridge().unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        let (out, _wake) = Outbox::new();
        hub.input(
            Input::Join(1, 1, out, false),
            &mut app,
            &mut runtime,
            &mut agents,
            None,
            None,
        )
        .await;
        let mut record = naive_core::Record::new();
        record.pending = true;
        let sid = app.workspace_mut().restore(dir.path().into(), record);
        let session = app.sessions()[sid.index()].uuid;
        for (id, expected) in [(2, InputOutcome::Dirty), (3, InputOutcome::Unchanged)] {
            let request = C::Session(W::Submit {
                session,
                text: "after checkout".into(),
                run: None,
                origin: None,
            });
            let input = Input::Frame(1, ClientFrame::Request { id, request }, vec![]);
            assert_eq!(
                hub.input(input, &mut app, &mut runtime, &mut agents, None, None)
                    .await,
                expected
            );
            assert!(app.sessions()[sid.index()].queued());
        }
    }

    #[tokio::test]
    async fn turn_relations_answer_local_clients_and_stop_after_a_storage_failure() {
        use naive_core::{RelationQuery, RelationRequest};
        let dir = tempfile::tempdir().unwrap();
        let config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut runtime = config.runtime;
        runtime.attach_bridge().unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        let mut wakes = Vec::new();
        for (peer, remote) in [(1, false), (2, true)] {
            let (out, wake) = Outbox::new();
            wakes.push(wake);
            let join = Input::Join(peer, 1, out, remote);
            hub.input(join, &mut app, &mut runtime, &mut agents, None, None)
                .await;
        }
        let reply = |hub: &Hub, peer: u64, id: u64| {
            hub.peers[&peer]
                .out
                .events()
                .into_iter()
                .find_map(|event| match event {
                    E::Reply { id: found, result } if found == id => Some(result),
                    _ => None,
                })
        };
        let ask = |id| {
            let request = C::TurnRelations(RelationRequest::Find(RelationQuery::default()));
            ClientFrame::Request { id, request }
        };
        for (peer, id) in [(1, 7), (2, 7), (1, 8)] {
            let input = Input::Frame(peer, ask(id), vec![]);
            hub.input(input, &mut app, &mut runtime, &mut agents, None, None)
                .await;
        }
        assert!(matches!(reply(&hub, 2, 7), Some(Err(_))));
        assert!(reply(&hub, 1, 7).is_none());
        let [Effect::Relations(token, _), Effect::Relations(second, _)]: [Effect; 2] = runtime
            .update(&mut app, Msg::Wake)
            .effects
            .try_into()
            .unwrap()
        else {
            panic!("expected both local queries")
        };
        assert_ne!(token, second);
        hub.before(&app, &mut Msg::Related(token, Ok(vec![])));
        assert!(matches!(
            reply(&hub, 1, 7),
            Some(Ok(R::TurnRelations(found))) if found.is_empty()
        ));

        let mut failed = Msg::StorageFailed;
        hub.before(&app, &mut failed);
        runtime.update(&mut app, failed);
        assert!(hub.history.lookups.is_empty());
        assert!(
            hub.peers[&1]
                .out
                .events()
                .iter()
                .any(|event| matches!(event, E::StorageFailed))
        );
        let input = Input::Frame(1, ask(9), vec![]);
        hub.input(input, &mut app, &mut runtime, &mut agents, None, None)
            .await;
        assert!(matches!(reply(&hub, 1, 9), Some(Err(reason)) if reason.contains("unavailable")));
    }

    #[tokio::test]
    async fn shared_history_waits_for_sync_before_replying() {
        use naive_client::{ConversationRef, HistoricalTurn, Outcome, Turn};
        let dir = tempfile::tempdir().unwrap();
        let config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut runtime = config.runtime;
        runtime.attach_bridge().unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        app.clear_focus();
        let (out, _wake) = Outbox::new();
        hub.input(
            Input::Join(1, 1, out, false),
            &mut app,
            &mut runtime,
            &mut agents,
            None,
            None,
        )
        .await;
        let turn = |prompt: &str| HistoricalTurn {
            prompt: prompt.into(),
            items: vec![],
            outcome: Outcome::Completed,
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
        };
        for older in [false, true] {
            for result in [Ok(0), Ok(1), Err("offline".to_string())] {
                let conversation = ConversationRef {
                    provider: "demo".into(),
                    native_id: Uuid::now_v7().to_string(),
                };
                let id = app.workspace_mut().restore(
                    dir.path().into(),
                    naive_core::Record {
                        meta: naive_core::SessionMeta {
                            conversation: Some(conversation.clone()),
                            ..Default::default()
                        },
                        activity: 1,
                        ..Default::default()
                    },
                );
                let session = app.sessions()[id.index()].uuid;
                assert!(app.current().is_none());
                let request = if older {
                    let _ = app.workspace_mut().load_history(id);
                    app.workspace_mut().apply(AgentEvent::History {
                        session: id,
                        conversation: conversation.clone(),
                        older: Some("cursor-1".into()),
                        result: Ok(vec![turn("saved")]),
                    });
                    hub.peers.get_mut(&1).unwrap().sessions.insert(session, 1);
                    C::LoadOlder(session)
                } else {
                    C::SubscribeSession {
                        session,
                        follow: false,
                    }
                };
                app.begin_sync(id).unwrap();
                hub.input(
                    Input::Frame(1, ClientFrame::Request { id: 7, request }, vec![]),
                    &mut app,
                    &mut runtime,
                    &mut agents,
                    None,
                    None,
                )
                .await;
                hub.publish(&mut app, &mut runtime);
                let waiting = |hub: &Hub| {
                    assert!(
                        !hub.peers[&1]
                            .out
                            .events()
                            .iter()
                            .any(|e| matches!(e, E::Reply { id: 7, .. } | E::SessionReset(_)))
                    );
                };
                waiting(&hub);
                let added = result == Ok(1);
                if added {
                    app.workspace_mut().append_history(
                        id,
                        vec![Turn::historical(RunId::session(id), turn("new"))],
                        2,
                        1,
                    );
                }
                let mut msg = Msg::HistorySynced(id, result);
                hub.before(&app, &mut msg);
                let update = runtime.update(&mut app, msg);
                hub.publish(&mut app, &mut runtime);
                waiting(&hub);
                let effects = if update.effects.is_empty() {
                    runtime.update(&mut app, Msg::Wake).effects
                } else {
                    update.effects
                };
                assert!(
                    matches!(effects.as_slice(), [Effect::Agent(Action::LoadHistory { session: target, cursor, .. })]
                        if *target == id && cursor.is_some() == older)
                );
                let turns = if older {
                    vec![turn("earlier")]
                } else if added {
                    vec![turn("saved"), turn("new")]
                } else {
                    vec![turn("saved")]
                };
                app.workspace_mut().apply(AgentEvent::History {
                    session: id,
                    conversation,
                    older: None,
                    result: Ok(turns),
                });
                hub.publish(&mut app, &mut runtime);
                let replies = hub.peers[&1].out.events();
                let result = replies
                    .into_iter()
                    .find_map(|e| match e {
                        E::Reply { id: 7, result } => Some(result.unwrap()),
                        _ => None,
                    })
                    .unwrap();
                let turns = match result {
                    R::SessionSnapshot(s) => s.turns,
                    R::Older { turns, .. } if older && !added => turns,
                    _ => panic!("wrong history reply"),
                };
                for turn in &turns {
                    assert!(
                        app.sessions()[id.index()]
                            .turns
                            .iter()
                            .any(|t| Some(t.uuid) == turn.uuid && t.prompt == turn.history.prompt)
                    );
                }
                let expected = match (older, added) {
                    (false, false) => vec!["saved"],
                    (false, true) => vec!["saved", "new"],
                    (true, false) => vec!["earlier"],
                    (true, true) => vec!["earlier", "saved", "new"],
                };
                assert_eq!(
                    turns
                        .iter()
                        .map(|t| t.history.prompt.as_str())
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }

    #[tokio::test]
    async fn unsupported_follow_loads_an_unloaded_session_before_notifying() {
        let dir = tempfile::tempdir().unwrap();
        let config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut runtime = config.runtime;
        runtime.attach_bridge().unwrap();
        let (mut agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        app.workspace_mut().set_local_history(true);
        let id = app.workspace_mut().restore(
            dir.path().into(),
            naive_core::Record {
                meta: naive_core::SessionMeta {
                    conversation: Some(naive_client::ConversationRef {
                        provider: "echo".into(),
                        native_id: "thread".into(),
                    }),
                    ..Default::default()
                },
                activity: 1,
                ..Default::default()
            },
        );
        app.update(Msg::BackendCapabilities(
            "echo".into(),
            naive_core::Capabilities {
                history: false,
                interrupt: false,
                steer: false,
                respond: false,
            },
        ));
        let session = app.sessions()[id.index()].uuid;
        assert_eq!(
            app.sessions()[id.index()].pagination.history,
            History::Unloaded
        );
        let (out, _wake) = Outbox::new();
        let request = C::SubscribeSession {
            session,
            follow: true,
        };
        for input in [
            Input::Join(1, 1, out, false),
            Input::Frame(1, ClientFrame::Request { id: 7, request }, vec![]),
        ] {
            hub.input(input, &mut app, &mut runtime, &mut agents, None, None)
                .await;
        }
        hub.publish(&mut app, &mut runtime);
        assert_eq!(
            app.sessions()[id.index()].pagination.history,
            History::Loading
        );
        assert!(matches!(
            runtime.update(&mut app, Msg::Wake).effects.as_slice(),
            [Effect::Agent(Action::LoadHistory { session: target, follow: false, .. })] if *target == id
        ));
        let turn = naive_client::HistoricalTurn {
            prompt: "saved".into(),
            items: vec![],
            outcome: naive_client::Outcome::Completed,
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
        };
        app.update(Msg::Stored(naive_core::StoredPage {
            session: id,
            turns: vec![naive_client::Turn::historical(RunId::session(id), turn)],
            before: None,
            failed: None,
            join_index: None,
            recovered: None,
        }));
        hub.publish(&mut app, &mut runtime);
        let events = hub.peers[&1].out.events();
        assert!(events.iter().any(|event| matches!(event,
            E::Reply { id: 7, result: Ok(R::SessionSnapshot(snapshot)) }
            if snapshot.session == session && snapshot.turns[0].history.prompt == "saved"
        )));
        assert!(events.iter().any(|event| matches!(event,
            E::Notice(reason) if reason == "echo does not support history"
        )));
    }

    #[tokio::test]
    async fn older_history_failure_returns_an_error_instead_of_empty_page() {
        check_older_failure(false).await;
    }

    #[tokio::test]
    async fn turn_started_reaches_a_peer_while_older_history_fails() {
        check_older_failure(true).await;
    }

    async fn check_older_failure(submit: bool) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        let conversation = naive_client::ConversationRef {
            provider: "demo".into(),
            native_id: "thread-1".into(),
        };
        let id = app.workspace_mut().restore(
            dir.path().into(),
            naive_core::Record {
                meta: naive_core::SessionMeta {
                    conversation: Some(conversation.clone()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let uuid = app.sessions()[id.index()].uuid;
        let _ = app.workspace_mut().load_history(id);
        app.workspace_mut()
            .apply(naive_client::AgentEvent::History {
                session: id,
                conversation: conversation.clone(),
                older: Some("cursor-1".into()),
                result: Ok(vec![naive_client::HistoricalTurn {
                    provider_change: None,
                    native_turn_id: None,
                    prompt: "first".into(),
                    items: Vec::new(),
                    outcome: naive_client::Outcome::Completed,
                    duration_ms: None,
                }]),
            });
        assert!(app.workspace_mut().load_older(id).is_some());
        let (out, _wake) = Outbox::new();
        let peer = Peer {
            remote: false,
            out,
            failed: false,
            sessions: HashMap::from([(uuid, 1)]),
            terminals: HashMap::new(),
            colors: [None, None],
            checks: VecDeque::new(),
        };
        hub.peers.insert(1, peer);
        hub.history.pending.insert(
            (1, uuid),
            PendingHistory {
                id: 7,
                older_only: true,
                follow: false,
                load: None,
            },
        );

        if submit {
            assert!(matches!(
                app.submit_shared(id, "next".into(), None),
                Effect::Agent(Action::Submit(_))
            ));
            hub.publish(&mut app, &mut config.runtime);
            assert!(
                hub.peers[&1].out.events().iter().any(|event| {
                    matches!(event, E::TurnStarted(session, _) if *session == uuid)
                })
            );
        }
        app.workspace_mut()
            .apply(naive_client::AgentEvent::History {
                session: id,
                conversation,
                older: None,
                result: Err("offline".into()),
            });
        let s = app.workspace().get(id).unwrap();
        assert_eq!(s.pagination.history, History::Ready);
        assert!(s.pagination.older_failed);

        hub.publish(&mut app, &mut config.runtime);

        assert!(hub.peers[&1].out.events().into_iter().any(|event| {
            matches!(
                event,
                E::Reply {
                    id: 7,
                    result: Err(reason),
                } if !reason.is_empty()
            )
        }));
    }

    #[test]
    fn summary_revision_skips_streaming_deltas_and_publishes_summary_mutations() {
        let mut config = naive_runtime::config::Source::Bundled
            .load_as(naive_runtime::Role::Daemon)
            .unwrap();
        let mut hub = Hub::new();
        let mut app = App::default();
        app.open("/work".into());
        let id = app.current().unwrap().id;
        let uuid = app.sessions()[id.index()].uuid;
        let (out, _wake) = Outbox::new();
        hub.peers.insert(
            1,
            Peer {
                remote: false,
                out,
                failed: false,
                sessions: HashMap::from([(uuid, 0)]),
                terminals: HashMap::new(),
                colors: [None, None],
                checks: VecDeque::new(),
            },
        );
        hub.publish(&mut app, &mut config.runtime);
        let _ = hub.peers[&1].out.events();

        let Effect::Agent(Action::Submit(submission)) = app.submit_shared(id, "hello".into(), None)
        else {
            panic!("expected submit");
        };
        hub.publish(&mut app, &mut config.runtime);
        let events = hub.peers[&1].out.events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, E::TurnStarted(u, _) if *u == uuid))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, E::SessionUpdated(s) if s.uuid == uuid))
        );

        app.workspace_mut().apply(AgentEvent::turn(
            submission.run,
            naive_client::Change::Started(naive_client::ConversationRef {
                provider: "codex".into(),
                native_id: "thread-1".into(),
            }),
        ));
        hub.publish(&mut app, &mut config.runtime);
        assert!(
            hub.peers[&1]
                .out
                .events()
                .iter()
                .any(|e| matches!(e, E::SessionUpdated(s) if s.uuid == uuid))
        );

        let rev_before_delta = app.workspace().summary_revision();
        assert!(app.workspace_mut().apply(AgentEvent::turn(
            submission.run,
            naive_client::Change::Delta {
                item: "msg-1".into(),
                text: "streaming token".into(),
            },
        )));
        assert_eq!(app.workspace().summary_revision(), rev_before_delta);
        hub.publish(&mut app, &mut config.runtime);
        assert!(hub.peers[&1].out.events().is_empty());

        app.workspace_mut().apply(AgentEvent::turn(
            submission.run,
            naive_client::Change::Requested(naive_client::Request {
                data: serde_json::Value::Null,
                id: "req-1".into(),
                kind: "approval".into(),
                title: "Approve".into(),
                description: String::new(),
                actions: vec![naive_client::RequestAction {
                    id: "allow".into(),
                    label: "Allow".into(),
                    detail: None,
                }],
                responding: false,
            }),
        ));
        assert_ne!(app.workspace().summary_revision(), rev_before_delta);
        hub.publish(&mut app, &mut config.runtime);
        assert!(
            hub.peers[&1]
                .out
                .events()
                .iter()
                .any(|e| matches!(e, E::SessionUpdated(s) if s.uuid == uuid && s.active_turn == Some(naive_core::AdvertisedTurn::NeedsInput)))
        );

        app.workspace_mut().apply(AgentEvent::turn(
            submission.run,
            naive_client::Change::Finished(naive_client::Outcome::Completed),
        ));
        hub.publish(&mut app, &mut config.runtime);
        assert!(
            hub.peers[&1]
                .out
                .events()
                .iter()
                .any(|e| matches!(e, E::SessionUpdated(s) if s.uuid == uuid && s.activity == 1))
        );

        assert!(app.set_title(id, "Renamed".into()));
        hub.publish(&mut app, &mut config.runtime);
        assert!(
            hub.peers[&1].out.events().iter().any(
                |e| matches!(e, E::SessionUpdated(s) if s.title.as_deref() == Some("Renamed"))
            )
        );

        assert!(app.delete(id));
        hub.publish(&mut app, &mut config.runtime);
        assert!(
            hub.peers[&1]
                .out
                .events()
                .iter()
                .any(|e| matches!(e, E::SessionDeleted(u) if *u == uuid))
        );
    }
}
