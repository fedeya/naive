//! One process accepts new turns. Any others finish their outstanding work.
use std::{
    collections::{HashMap, HashSet},
    env, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, MutexGuard},
    time::UNIX_EPOCH,
};

use naive_backend::{Event, Registry, failure};
use naive_client::{
    Action, AgentEvent, App, Change, ConversationRef, LiveTurn, Msg, Outcome, RunId, SessionId,
    Uuid,
};
use naive_mcp::Call;
use tokio::{
    net::UnixStream,
    process::{Child, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Duration, Instant, sleep, timeout},
};

use super::{
    SHUTDOWN,
    wire::{self, Handoff, Reply, Request, VERSION, compatible},
};

const START: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(10);
/// How long a process can take to describe its turns.
const STATE: Duration = Duration::from_secs(5);
const LOST: &str = "The agent process stopped · Restart Naive";

/// Everything that names a session or a turn in the other processes.
#[derive(Default)]
struct Names {
    sessions: HashMap<Uuid, SessionId>,
    /// Which link runs a turn, and its index over there.
    runs: HashMap<RunId, (usize, usize)>,
    loads: HashMap<SessionId, (usize, ConversationRef)>,
    latest: HashMap<SessionId, (usize, usize, RunId)>,
}

type Shared = Arc<Mutex<Names>>;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Link {
    out: mpsc::UnboundedSender<Request>,
    retained: Mutex<Option<Vec<Uuid>>>,
    /// Ends once everything was sent and the other side closed.
    task: JoinHandle<()>,
}

fn live_sessions(app: &App) -> Vec<Uuid> {
    app.sessions()
        .iter()
        .filter(|s| !s.deleted)
        .map(|s| s.uuid)
        .collect()
}

pub struct Links {
    names: Shared,
    links: Vec<Link>,
    current: usize,
    /// First free turn index on the reused process.
    offset: usize,
    /// Connections can cache instructions and MCP servers per conversation.
    submitted: HashSet<(SessionId, String)>,
    pending: Vec<(u64, RunId)>,
    pub(super) unavailable: bool,
    providers: Arc<Mutex<HashSet<String>>>,
}

struct Reader {
    index: usize,
    names: Shared,
    events: mpsc::Sender<Event>,
    calls: mpsc::Sender<Call>,
    out: mpsc::WeakUnboundedSender<Request>,
    /// Providers used through the link for new turns.
    providers: Option<Arc<Mutex<HashSet<String>>>>,
}

/// The state of a process that an earlier workspace started.
struct Found {
    stream: UnixStream,
    turns: Vec<(Uuid, LiveTurn)>,
    described: Vec<Msg>,
    handoff: Option<Handoff>,
}

/// The sockets of every process that hosts agents for one workspace.
async fn sockets(prefix: &Path) -> io::Result<Vec<PathBuf>> {
    let prefix = prefix.to_owned();
    Ok(tokio::task::spawn_blocking(move || socket_paths(&prefix)).await?)
}

fn socket_paths(prefix: &Path) -> Vec<PathBuf> {
    let Some((dir, name)) = prefix.parent().zip(prefix.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|e| e == "agents")
                && path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&*name))
        })
        .collect();
    paths.sort();
    paths
}

async fn dial(path: &Path) -> io::Result<Option<UnixStream>> {
    match UnixStream::connect(path).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            let _ = tokio::fs::remove_file(path).await;
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

async fn welcome(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> io::Result<u32> {
    match receive(stream).await? {
        Reply::Welcome(version) => Ok(version),
        _ => Err(io::Error::other("Missing agent greeting")),
    }
}

/// Legacy JSON greetings have a zero kind byte before the length. A compact
/// Welcome(u32) is 13–22 bytes, so only a legacy prefix reads as length zero.
async fn find(path: &Path) -> io::Result<Option<Found>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let Some(mut stream) = dial(path).await? else {
        return Ok(None);
    };
    let mut prefix = [0; 4];
    stream.read_exact(&mut prefix).await?;
    let legacy = prefix == [0; 4];
    if legacy {
        prefix[3] = stream.read_u8().await?;
    }
    let version = welcome(&mut prefix.as_slice().chain(&mut stream)).await?;
    if legacy || !compatible(version) {
        if legacy {
            stream.write_u8(0).await?;
        }
        wire::send(&mut stream, &Request::Stop).await?;
        return Ok(None);
    }
    wire::send(&mut stream, &Request::Attach).await?;
    let mut turns = Vec::new();
    let mut described = Vec::new();
    let mut handoff = None;
    loop {
        match receive(&mut stream).await? {
            Reply::Turn(session, turn) => turns.push((session, *turn)),
            Reply::Capabilities(name, c) => described.push(Msg::BackendCapabilities(name, c)),
            Reply::Options(name, o) => described.push(Msg::BackendOptions(name, o)),
            Reply::Handoff(offer) => handoff = Some(offer),
            Reply::Ready => break,
            _ => {}
        }
    }
    Ok(Some(Found {
        stream,
        turns,
        described,
        handoff,
    }))
}

async fn receive(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> io::Result<Reply> {
    while let Some(reply) = wire::receive(stream).await? {
        match reply {
            Reply::Image(header) => naive_media::receive_image(*header, stream).await?,
            other => return Ok(other),
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

fn spawn(socket: &Path, data: &Path) -> io::Result<Child> {
    Command::new(env::current_exe()?)
        .arg("agents")
        .arg(socket)
        .arg("--data")
        .arg(data)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
}

async fn connect(child: &mut Child, socket: &Path) -> io::Result<UnixStream> {
    let deadline = Instant::now() + START;
    loop {
        if let Ok(mut stream) = UnixStream::connect(socket).await {
            if timeout(
                deadline.saturating_duration_since(Instant::now()),
                welcome(&mut stream),
            )
            .await??
                != VERSION
            {
                return Err(io::Error::other("Naive was rebuilt while it started"));
            }
            wire::send(&mut stream, &Request::Attach).await?;
            return Ok(stream);
        }
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!("Agent process failed · {status}")));
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        sleep(RETRY).await;
    }
}

impl Links {
    pub async fn open(
        registry: &Registry,
        prefix: &Path,
        data: &Path,
        app: &mut App,
    ) -> io::Result<(Self, mpsc::Receiver<Event>, mpsc::Receiver<Call>)> {
        let (events, received) = mpsc::channel(256);
        let (calls, called) = mpsc::channel(32);
        let mut links = Self {
            names: Shared::default(),
            links: Vec::new(),
            current: 0,
            offset: 0,
            submitted: HashSet::new(),
            pending: Vec::new(),
            unavailable: false,
            providers: Arc::default(),
        };
        let mut finished = Vec::new();
        let mut reused = false;
        let mut probes = Vec::new();
        let executable = wire::Executable::current().await;
        for path in sockets(prefix).await?.into_iter().rev() {
            probes.push(tokio::spawn(
                async move { timeout(STATE, find(&path)).await? },
            ));
        }
        for probe in probes {
            let mut found = match probe.await? {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(error) => {
                    eprintln!("Could not reconnect to an agent process · {error}");
                    links.unavailable = true;
                    continue;
                }
            };
            let (out, requests) = mpsc::unbounded_channel();
            let current = match found.handoff {
                Some(offer) if !reused && offer.accepts(registry, executable) => {
                    links.current = links.links.len();
                    links.offset = offer.next;
                    true
                }
                Some(_) => {
                    let _ = out.send(Request::Retire);
                    false
                }
                None => false,
            };
            if !reused {
                for msg in found.described {
                    if let Msg::BackendCapabilities(name, _) = &msg {
                        lock(&links.providers).insert(name.clone());
                    }
                    app.update(msg);
                }
            }
            reused |= current;
            found
                .turns
                .sort_by_key(|(_, turn)| std::cmp::Reverse(turn.run().index));
            for (uuid, turn) in found.turns {
                finished.extend(links.adopt(app, uuid, turn, &out));
            }
            let reader = links.reader(current, &out, &events, &calls);
            let task = tokio::spawn(pump(found.stream, requests, reader));
            links.links.push(Link {
                out,
                retained: Mutex::new(None),
                task,
            });
        }
        links.retain(app);
        if !reused {
            links.current = links.links.len();
            links.start(registry, prefix, data, live_sessions(app), &events, &calls)?;
        }
        if !finished.is_empty() {
            tokio::spawn(async move {
                for event in finished {
                    if events.send(Event::Agent(event)).await.is_err() {
                        return;
                    }
                }
            });
        }
        Ok((links, received, called))
    }

    /// Continue a turn in this workspace. Return its end if it already came.
    fn adopt(
        &self,
        app: &mut App,
        uuid: Uuid,
        mut turn: LiveTurn,
        out: &mpsc::UnboundedSender<Request>,
    ) -> Option<AgentEvent> {
        let (here, provider) = (turn.run(), turn.provider.clone());
        let (there, outcome) = (here.index, turn.outcome.take());
        let run = app
            .session_by_uuid(uuid)
            .and_then(|session| app.adopt(session, turn));
        let Some(run) = run else {
            if outcome.is_some() {
                let _ = out.send(Request::Forget(uuid, there));
            } else if app.session_by_uuid(uuid).is_none() {
                let _ = out.send(Request::Action {
                    session: uuid,
                    provider,
                    action: Box::new(Action::Interrupt(here)),
                });
            }
            return None;
        };
        let mut names = lock(&self.names);
        names.sessions.insert(uuid, run.session);
        names.runs.insert(run, (self.links.len(), there));
        names
            .latest
            .insert(run.session, (self.links.len(), there, run));
        outcome.map(|outcome| AgentEvent::turn(run, Change::Finished(outcome)))
    }

    fn reader(
        &self,
        current: bool,
        out: &mpsc::UnboundedSender<Request>,
        events: &mpsc::Sender<Event>,
        calls: &mpsc::Sender<Call>,
    ) -> Reader {
        Reader {
            index: self.links.len(),
            names: self.names.clone(),
            events: events.clone(),
            calls: calls.clone(),
            out: out.downgrade(),
            providers: current.then(|| self.providers.clone()),
        }
    }

    /// Start the process for new turns now, before an update can replace the
    /// executable. Nothing waits for it.
    fn start(
        &mut self,
        registry: &Registry,
        prefix: &Path,
        data: &Path,
        live: Vec<Uuid>,
        events: &mpsc::Sender<Event>,
        calls: &mpsc::Sender<Call>,
    ) -> io::Result<()> {
        let started = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
        let mut socket = prefix.as_os_str().to_owned();
        socket.push(format!("-{started:x}-{:x}.agents", std::process::id()));
        let socket = PathBuf::from(socket);
        let mut child = spawn(&socket, data)?;
        let (out, requests) = mpsc::unbounded_channel();
        let _ = out.send(Request::Open(registry.providers()));
        for name in lock(&self.providers).iter() {
            let _ = out.send(Request::Connect(name.clone()));
        }
        let reader = self.reader(true, &out, events, calls);
        let task = tokio::spawn(async move {
            match connect(&mut child, &socket).await {
                Ok(stream) => {
                    tokio::spawn(async move {
                        let _ = child.wait().await;
                    });
                    pump(stream, requests, reader).await;
                }
                Err(error) => {
                    let _ = child.start_kill();
                    tokio::spawn(async move {
                        let _ = child.wait().await;
                    });
                    drop(requests);
                    reader.lost(&format!("{error} · Restart Naive")).await;
                }
            }
        });
        self.links.push(Link {
            out,
            retained: Mutex::new(Some(live)),
            task,
        });
        Ok(())
    }

    pub fn connect(&mut self, provider: &str) {
        lock(&self.providers).insert(provider.into());
        let _ = self
            .current()
            .out
            .send(Request::Connect(provider.to_owned()));
    }

    fn current(&self) -> &Link {
        &self.links[self.current]
    }

    /// A subagent runs in the process of the turn that started it.
    fn family(&self, app: &App, session: SessionId, provider: &str) -> Option<usize> {
        let names = lock(&self.names);
        let mut parent = app.sessions()[session.index()].parent;
        while let Some(id) = parent {
            let owner = names.runs.iter().find(|(run, _)| run.session == id);
            if let Some((_, (link, _))) = owner
                && app.backend(id) == provider
            {
                return Some(*link);
            }
            parent = app.sessions()[id.index()].parent;
        }
        None
    }

    pub fn send(
        &mut self,
        app: &App,
        provider: String,
        mut action: Action,
    ) -> Result<(), Box<AgentEvent>> {
        let session = action.session();
        let uuid = app.sessions()[session.index()].uuid;
        let current = self.current;
        let run = action.run();
        let index = match &action {
            Action::Submit(_) | Action::LoadHistory { follow: false, .. } => current,
            Action::LoadHistory { .. } => self.family(app, session, &provider).unwrap_or(current),
            Action::Steer { run, .. }
            | Action::Interrupt(run)
            | Action::Respond(naive_client::Response { run, .. }) => {
                let owner = lock(&self.names).runs.get(run).copied();
                let Some((index, there)) = owner else {
                    return Err(failure(action, "The turn already ended".into()));
                };
                let to = RunId {
                    index: there,
                    ..*run
                };
                action.readdress(to);
                index
            }
        };
        {
            let mut names = lock(&self.names);
            names.sessions.insert(uuid, session);
            match &mut action {
                Action::Submit(s) => {
                    if self.offset > 0
                        && self.submitted.insert((session, provider.clone()))
                        && let Some(config) = &mut s.integration
                    {
                        config["refresh"] = true.into();
                    }
                    let there = self.offset + s.run.index;
                    names.runs.insert(s.run, (index, there));
                    names.latest.insert(session, (index, there, s.run));
                    action.readdress(RunId {
                        session,
                        index: there,
                    });
                }
                Action::LoadHistory { conversation, .. } => {
                    names.loads.insert(session, (index, conversation.clone()));
                }
                _ => {}
            }
        }
        if index == current {
            lock(&self.providers).insert(provider.clone());
        }
        let request = Request::Action {
            session: uuid,
            provider,
            action: Box::new(action),
        };
        self.links[index].out.send(request).map_err(|error| {
            let Request::Action { mut action, .. } = error.0 else {
                unreachable!()
            };
            action.readdress(run.unwrap_or(RunId::session(session)));
            lock(&self.names).loads.remove(&session);
            failure(*action, LOST.into())
        })
    }

    pub fn settle(&mut self, app: &App, run: RunId, revision: u64) {
        let session = &app.sessions()[run.session.index()];
        if session.active_turn().is_some_and(|turn| turn.id == run) {
            return;
        }
        self.pending.push((revision, session.provider_run(run)));
    }

    /// A coalesced save also covers all preceding snapshots.
    pub fn committed(&mut self, app: &App, revision: u64) {
        let mut names = lock(&self.names);
        self.pending.retain(|&(at, run)| {
            if at > revision {
                return true;
            }
            if let Some((index, there)) = names.runs.remove(&run) {
                let uuid = app.sessions()[run.session.index()].uuid;
                let _ = self.links[index].out.send(Request::Forget(uuid, there));
            }
            false
        });
    }

    pub fn retain(&self, app: &App) {
        let live = live_sessions(app);
        for link in &self.links {
            let mut last = lock(&link.retained);
            if last.as_deref() == Some(live.as_slice()) {
                continue;
            }
            if link.out.send(Request::Retain(live.clone())).is_ok() {
                *last = Some(live.clone());
            }
        }
    }

    pub async fn close(self, keep: bool) {
        let mut tasks = Vec::new();
        for (index, link) in self.links.into_iter().enumerate() {
            let busy = lock(&self.names).runs.values().any(|(i, _)| *i == index);
            if keep && index == self.current {
                let _ = link.out.send(Request::Park);
            } else if !(keep && busy) {
                let _ = link.out.send(Request::Stop);
            }
            tasks.push(link.task);
        }
        let _ = timeout(SHUTDOWN + Duration::from_secs(1), async {
            for task in tasks {
                let _ = task.await;
            }
        })
        .await;
    }
}

/// Stop agents left without a workspace. A probe never receives their tools.
pub async fn stop(prefix: &Path, force: bool) -> io::Result<bool> {
    let mut stopped = false;
    for path in sockets(prefix).await? {
        let Some(mut stream) = timeout(STATE, dial(&path)).await?? else {
            continue;
        };
        if !force {
            if !compatible(timeout(STATE, welcome(&mut stream)).await.map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent process did not respond · use `naive stop --force` to end its work",
                )
            })??) {
                return Err(io::Error::other(
                    "Unknown agent version · use `naive stop --force` to end its work",
                ));
            }
            wire::send(&mut stream, &Request::StopIfIdle).await?;
            if let Some(reply) = timeout(STATE, wire::receive::<Reply>(&mut stream)).await?? {
                return Err(io::Error::other(match reply {
                    Reply::Busy => {
                        "Agents still running or awaiting recovery · `naive stop --force` ends that work"
                    }
                    _ => "Unexpected reply from agent process",
                }));
            }
        } else {
            wire::send(&mut stream, &Request::Stop).await?;
            if timeout(SHUTDOWN + Duration::from_secs(1), drain(&mut stream))
                .await
                .is_err()
            {
                terminate(&mut stream).await?;
            }
        }
        stopped = true;
    }
    Ok(stopped)
}

async fn drain(stream: &mut UnixStream) {
    let _ = tokio::io::copy(stream, &mut tokio::io::sink()).await;
}

/// Only --force reaches here. Never trust a PID from a filename or message.
async fn terminate(stream: &mut UnixStream) -> io::Result<()> {
    use rustix::process::{Pid, Signal, getpid, getsid, getuid, kill_process};
    let peer = stream.peer_cred()?;
    let pid = peer
        .pid()
        .filter(|&id| id > 1)
        .and_then(Pid::from_raw)
        .filter(|&pid| {
            pid != getpid() && peer.uid() == getuid().as_raw() && getsid(Some(pid)) == Ok(pid)
        })
        .ok_or_else(|| io::Error::other("Cannot verify the stalled agent process"))?;
    kill_process(pid, Signal::CONT)?;
    if timeout(SHUTDOWN + Duration::from_secs(1), drain(stream))
        .await
        .is_err()
    {
        kill_process(pid, Signal::KILL)?;
    }
    Ok(())
}

async fn pump(
    stream: UnixStream,
    mut requests: mpsc::UnboundedReceiver<Request>,
    mut reader: Reader,
) {
    let (mut input, mut output) = stream.into_split();
    let writer = tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            if wire::send(&mut output, &request).await.is_err() {
                return;
            }
        }
    });
    while let Ok(reply) = receive(&mut input).await {
        reader.reply(reply).await;
    }
    writer.abort();
    let _ = writer.await;
    reader.lost(LOST).await;
}

impl Reader {
    async fn reply(&mut self, reply: Reply) {
        let current = self.providers.is_some();
        let event = match reply {
            Reply::Capabilities(name, capabilities) if current => {
                Event::Capabilities(name, capabilities)
            }
            Reply::Options(name, options) if current => Event::Options(name, options),
            Reply::Disconnected(name, reason) => {
                for event in self.failed_reads(Some(&name), &reason) {
                    let _ = self.events.send(event).await;
                }
                if !current {
                    return;
                }
                Event::Disconnected(name, reason)
            }
            Reply::CheckImages(keys) => {
                if let Some(out) = self.out.upgrade() {
                    let _ = out.send(Request::CachedImages(crate::transport::cached(keys)));
                }
                return;
            }
            Reply::Agent(session, event) => match self.translate(session, event) {
                Some(event) => Event::Agent(event),
                None => return,
            },
            Reply::ToolCall {
                id,
                session,
                name,
                args,
            } => return self.call(id, session, name, args).await,
            _ => return,
        };
        let _ = self.events.send(event).await;
    }

    /// Address an event to this workspace's own session and turn.
    fn translate(&self, uuid: Uuid, mut event: AgentEvent) -> Option<AgentEvent> {
        let mut names = lock(&self.names);
        let session = names.sessions.get(&uuid).copied();
        if let AgentEvent::Turn { run, change, .. } = &event {
            let there = run.index;
            let known = names
                .runs
                .iter()
                .find(|(run, at)| Some(run.session) == session && **at == (self.index, there))
                .map(|(run, _)| *run);
            let joined = matches!(change, Change::Joined(..))
                .then_some(session)
                .flatten()
                .map(|session| RunId {
                    session,
                    index: there,
                });
            let Some(run) = known.or(joined) else {
                if matches!(change, Change::Finished(_))
                    && let Some(out) = self.out.upgrade()
                {
                    let _ = out.send(Request::Forget(uuid, there));
                }
                return None;
            };
            if known.is_none() {
                names.latest.insert(run.session, (self.index, there, run));
                names.runs.insert(run, (self.index, there));
            }
            event.readdress(run);
        } else {
            let session = session?;
            let run = match &event {
                AgentEvent::History { .. } => {
                    names.loads.remove(&session);
                    RunId::session(session)
                }
                AgentEvent::Title { .. } => RunId::session(session),
                AgentEvent::Signal { run, .. }
                | AgentEvent::Background { run, .. }
                | AgentEvent::Directory { run, .. }
                | AgentEvent::Context { run, .. }
                | AgentEvent::Options { run, .. } => {
                    let &(index, there, here) = names.latest.get(&session)?;
                    if (index, there) != (self.index, run.index) {
                        return None;
                    }
                    here
                }
                AgentEvent::Turn { .. } => unreachable!(),
            };
            event.readdress(run);
        }
        Some(event)
    }

    async fn call(&self, id: u64, session: Uuid, name: String, args: serde_json::Value) {
        let session = lock(&self.names).sessions.get(&session).copied();
        let (reply, result) = oneshot::channel();
        if let Some(session) = session {
            let call = Call {
                session,
                name,
                args,
                reply,
            };
            let _ = self.calls.send(call).await;
        } else {
            let _ = reply.send(Err("Unknown session".into()));
        }
        let out = self.out.clone();
        tokio::spawn(async move {
            let result = result
                .await
                .unwrap_or_else(|_| Err("Naive tool cancelled".into()));
            if let Some(out) = out.upgrade() {
                let _ = out.send(Request::ToolResult(id, result));
            }
        });
    }

    fn failed_reads(&self, provider: Option<&str>, reason: &str) -> Vec<Event> {
        let mut events = Vec::new();
        let mut names = lock(&self.names);
        names.loads.retain(|session, (index, conversation)| {
            if *index != self.index || provider.is_some_and(|name| name != conversation.provider) {
                return true;
            }
            events.push(Event::Agent(AgentEvent::History {
                session: *session,
                conversation: conversation.clone(),
                older: None,
                result: Err(reason.into()),
            }));
            false
        });
        events
    }

    /// Nothing else will arrive for the work of this process.
    async fn lost(self, reason: &str) {
        let mut events = Vec::new();
        {
            let names = lock(&self.names);
            for (run, (index, _)) in &names.runs {
                if *index == self.index {
                    events.push(Event::Agent(AgentEvent::turn(
                        *run,
                        Change::Finished(Outcome::Failed(reason.into())),
                    )));
                }
            }
        }
        events.extend(self.failed_reads(None, reason));
        if let Some(providers) = &self.providers {
            for name in lock(providers).iter() {
                events.push(Event::Disconnected(name.clone(), reason.into()));
            }
        }
        for event in events {
            if self.events.send(event).await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{ChildOptions, Command, Effect};

    /// A workspace connected to the process of an earlier one and to its own.
    struct Fixture {
        links: Links,
        app: App,
        old: UnixStream,
        new: UnixStream,
        events: mpsc::Receiver<Event>,
        parent: SessionId,
        run: RunId,
    }

    fn submit(app: &mut App, session: SessionId, text: &str) -> Action {
        app.dispatch(Command::SetDraft {
            session,
            text: text.into(),
        });
        match app.dispatch(Command::SubmitDraft(session)) {
            Effect::Agent(action) => action,
            effect => panic!("{effect:?}"),
        }
    }

    impl Fixture {
        fn new() -> Self {
            let mut app = App::default();
            app.default_backend = "p".into();
            app.open("/before".into());
            let session = app.current().unwrap().id;
            let Action::Submit(mut submission) = submit(&mut app, session, "Work") else {
                unreachable!()
            };
            submission.run.index = 2;
            let turn = LiveTurn::submitted("p".into(), &submission);

            app.open("/work".into());
            let parent = app.current().unwrap().id;
            let uuid = app.current().unwrap().uuid;
            let mut links = Links {
                names: Shared::default(),
                links: Vec::new(),
                current: 1,
                offset: 0,
                submitted: HashSet::new(),
                pending: Vec::new(),
                unavailable: false,
                providers: Arc::default(),
            };
            let (events, received) = mpsc::channel(16);
            let (calls, _) = mpsc::channel(1);
            let mut ends = Vec::new();
            let mut turn = Some(turn);
            for current in [false, true] {
                let (here, there) = UnixStream::pair().unwrap();
                let (out, requests) = mpsc::unbounded_channel();
                if let Some(turn) = turn.take() {
                    assert!(links.adopt(&mut app, uuid, turn, &out).is_none());
                }
                let reader = links.reader(current, &out, &events, &calls);
                let task = tokio::spawn(pump(here, requests, reader));
                links.links.push(Link {
                    out,
                    retained: Mutex::new(None),
                    task,
                });
                ends.push(there);
            }
            let run = app.sessions()[parent.index()].active_turn().unwrap().id;
            Self {
                links,
                app,
                new: ends.pop().unwrap(),
                old: ends.pop().unwrap(),
                events: received,
                parent,
                run,
            }
        }

        fn uuid(&self) -> Uuid {
            self.app.sessions()[self.parent.index()].uuid
        }

        /// Report a change of the adopted turn from its process.
        async fn change(&mut self, change: Change) {
            let mut run = self.run;
            run.index = 2;
            let event = AgentEvent::turn(run, change);
            let reply = Reply::Agent(self.uuid(), event);
            wire::send(&mut self.old, &reply).await.unwrap();
        }

        async fn event(&mut self) -> AgentEvent {
            let event = timeout(Duration::from_secs(5), self.events.recv()).await;
            match event.unwrap().unwrap() {
                Event::Agent(event) => event,
                _ => panic!("expected an agent event"),
            }
        }
    }

    async fn request(stream: &mut UnixStream) -> Request {
        let request = wire::receive(stream);
        let request = timeout(Duration::from_secs(5), request).await.unwrap();
        request.unwrap().unwrap()
    }

    #[tokio::test]
    async fn an_adopted_turn_stays_in_its_process_and_the_next_one_moves() {
        let mut f = Fixture::new();
        assert_eq!(f.run.index, 0);
        f.links
            .send(&f.app, "p".into(), Action::Interrupt(f.run))
            .unwrap();
        let Request::Action {
            action, session, ..
        } = request(&mut f.old).await
        else {
            panic!("expected an interrupt")
        };
        let Action::Interrupt(run) = *action else {
            panic!("expected an interrupt")
        };
        assert_eq!((session, run.index), (f.uuid(), 2));

        let thread = ConversationRef {
            provider: "p".into(),
            native_id: "n".into(),
        };
        for change in [
            Change::Started(thread),
            Change::Finished(Outcome::Completed),
        ] {
            f.change(change).await;
            let event = f.event().await;
            assert!(matches!(event, AgentEvent::Turn { run, .. } if run == f.run));
            f.app.update(Msg::Agent(event));
            f.links.settle(&f.app, f.run, 4);
        }
        f.links.committed(&f.app, 3);
        assert!(lock(&f.links.names).runs.contains_key(&f.run));
        f.links.committed(&f.app, 5);
        let forget = request(&mut f.old).await;
        assert!(matches!(forget, Request::Forget(uuid, 2) if uuid == f.uuid()));

        let next = submit(&mut f.app, f.parent, "Next");
        f.links.send(&f.app, "p".into(), next).unwrap();
        let Request::Action { action, .. } = request(&mut f.new).await else {
            panic!("expected a prompt")
        };
        let Action::Submit(next) = *action else {
            panic!("expected a prompt")
        };
        assert_eq!(next.text, "Next");
    }

    #[tokio::test]
    async fn a_reconnected_host_receives_the_origin_of_a_plugin_steer() {
        let mut f = Fixture::new();
        let steer = Action::Steer {
            run: f.run,
            text: "Also this".into(),
            origin: Some(naive_client::Origin(serde_json::json!({"kind":"report"}))),
        };
        f.links.send(&f.app, "p".into(), steer).unwrap();
        let Request::Action { action, .. } = request(&mut f.old).await else {
            panic!("expected a steer")
        };
        let Action::Steer { run, text, origin } = *action else {
            panic!("expected steer")
        };
        assert_eq!(origin.unwrap().0, serde_json::json!({"kind":"report"}));
        assert_eq!((run.index, text.as_str()), (2, "Also this"));
    }

    #[tokio::test]
    async fn a_subagent_is_followed_where_its_parent_runs() {
        let mut f = Fixture::new();
        let (_, effect) = f
            .app
            .create_child(
                f.parent,
                ChildOptions {
                    native_id: Some("child".into()),
                    background: true,
                    ..ChildOptions::default()
                },
            )
            .unwrap();
        let Effect::Agent(follow @ Action::LoadHistory { follow: true, .. }) = effect else {
            panic!("{effect:?}")
        };
        f.links.send(&f.app, "p".into(), follow).unwrap();
        let follow = request(&mut f.old).await;
        assert!(matches!(
            follow,
            Request::Action {action,..} if matches!(*action,Action::LoadHistory{..})
        ));
    }

    fn legacy_host(path: &Path) -> JoinHandle<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::UnixListener::bind(path).unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream
                .write_all(b"\0\0\0\0\x0e{\"Welcome\":12}")
                .await
                .unwrap();
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).await.unwrap();
            assert_eq!(reply, b"\0\0\0\0\x06\"Stop\"");
        })
    }

    #[tokio::test]
    async fn legacy_greeting_is_stopped_without_attaching() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let path = dir.path().join("ws-12.agents");
        let server = legacy_host(&path);
        assert!(find(&path).await.unwrap().is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn incompatible_hosts_are_never_attached() {
        for version in [VERSION - 1, VERSION + 1] {
            let dir = tempfile::tempdir_in("/tmp").unwrap();
            let path = dir.path().join("a-1.agents");
            let listener = tokio::net::UnixListener::bind(&path).unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                wire::send(&mut stream, &Reply::Welcome(version))
                    .await
                    .unwrap();
                assert!(matches!(request(&mut stream).await, Request::Stop));
            });
            assert!(find(&path).await.unwrap().is_none());
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn ordinary_stop_never_stops_an_unknown_version() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = tokio::net::UnixListener::bind(dir.path().join("a-1.agents")).unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = socket.accept().await.unwrap();
            wire::send(&mut stream, &Reply::Welcome(VERSION + 1))
                .await
                .unwrap();
            assert!(
                wire::receive::<Request>(&mut stream)
                    .await
                    .unwrap()
                    .is_none()
            );
        });
        assert!(
            stop(&dir.path().join("a"), false)
                .await
                .unwrap_err()
                .to_string()
                .contains("--force")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn losing_the_new_process_keeps_the_old_provider_usable() {
        let mut f = Fixture::new();
        f.links.connect("p");
        drop(f.new);
        let agents = crate::Agents {
            place: crate::agents::Place::Shared(f.links),
        };
        let event = timeout(Duration::from_secs(5), f.events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(event, Event::Disconnected(..)));
        let message = agents.message(&mut f.app, event);
        f.app.update(message);
        assert_eq!(
            f.app.sessions()[f.parent.index()].active_turn().unwrap().id,
            f.run
        );
        let mut agents = agents;
        agents.send(&f.app, Action::Interrupt(f.run)).unwrap();
        assert!(matches!(
            request(&mut f.old).await,
            Request::Action {action,..} if matches!(*action,Action::Interrupt(_))
        ));
    }

    #[tokio::test]
    async fn losing_a_process_fails_only_its_own_work() {
        let mut f = Fixture::new();
        f.app.open("/other".into());
        let other = f.app.current().unwrap().id;
        let action = submit(&mut f.app, other, "Elsewhere");
        f.links.send(&f.app, "p".into(), action).unwrap();
        drop(std::mem::replace(&mut f.old, UnixStream::pair().unwrap().0));
        let event = f.event().await;
        assert!(matches!(
            event,
            AgentEvent::Turn { run, change: Change::Finished(Outcome::Failed(_)), .. } if run == f.run
        ));
        let lost = f.links.send(&f.app, "p".into(), Action::Interrupt(f.run));
        assert!(matches!(*lost.unwrap_err(), AgentEvent::Turn { run, .. } if run == f.run));
        assert!(matches!(request(&mut f.new).await, Request::Action { .. }));
        assert!(f.events.try_recv().is_err());
    }

    #[tokio::test]
    async fn retain_sends_live_uuids_to_all_attached_hosts() {
        let mut f = Fixture::new();
        f.app.open("/extra".into());
        let extra = f.app.current().unwrap().id;
        assert!(f.app.delete(extra));
        let expected: Vec<Uuid> = f
            .app
            .sessions()
            .iter()
            .filter(|s| !s.deleted)
            .map(|s| s.uuid)
            .collect();
        let agents = crate::Agents {
            place: crate::agents::Place::Shared(f.links),
        };
        agents.retain(&f.app);
        let Request::Retain(live) = request(&mut f.new).await else {
            panic!("expected Request::Retain on current host")
        };
        assert_eq!(live, expected);
        assert!(matches!(request(&mut f.old).await, Request::Retain(live) if live == expected));
        agents.retain(&f.app);
        assert!(
            timeout(
                Duration::from_millis(50),
                wire::receive::<Request>(&mut f.new),
            )
            .await
            .is_err()
        );
        f.app.open("/second".into());
        let second = f.app.current().unwrap().id;
        assert!(f.app.delete(second));
        f.app.open("/third".into());
        let third_uuid = f.app.current().unwrap().uuid;
        agents.retain(&f.app);
        let Request::Retain(updated) = request(&mut f.new).await else {
            panic!("expected updated Request::Retain after session set change")
        };
        assert!(updated.contains(&third_uuid));
    }

    #[tokio::test]
    async fn reconnecting_in_open_reconciles_mcp_grants_immediately() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let prefix = dir.path().join("ws");
        let legacy = legacy_host(&dir.path().join("ws-12.agents"));
        let path = dir.path().join("ws-1.agents");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let mut app = App::default();
        app.open("/keep".into());
        let keep = app.current().unwrap().uuid;
        app.open("/drop".into());
        let drop_id = app.current().unwrap().id;
        assert!(app.delete(drop_id));

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            wire::send(&mut stream, &Reply::Welcome(VERSION))
                .await
                .unwrap();
            assert!(matches!(request(&mut stream).await, Request::Attach));
            wire::send(
                &mut stream,
                &Reply::Handoff(Handoff {
                    executable: super::super::wire::Executable::current().await,
                    providers: Vec::new(),
                    next: 1,
                }),
            )
            .await
            .unwrap();
            wire::send(&mut stream, &Reply::Ready).await.unwrap();
            let Request::Retain(live) = request(&mut stream).await else {
                panic!("expected Request::Retain immediately on reconnect")
            };
            assert_eq!(live, vec![keep]);
            assert!(matches!(request(&mut stream).await, Request::Stop));
        });

        let registry = Registry::from(Vec::new());
        let (links, _, _) = Links::open(&registry, &prefix, dir.path(), &mut app)
            .await
            .unwrap();
        assert!(!links.unavailable);
        assert_eq!(links.links.len(), 1);
        links.close(false).await;
        legacy.await.unwrap();
        server.await.unwrap();
    }
}
