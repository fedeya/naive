//! Connections of a workspace to the processes that host its agents. New turns
//! go to the one it started. Those of earlier workspaces finish what they were
//! doing, and then exit.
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
    wire::{Reply, Request, VERSION},
};
use crate::protocol;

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
}

type Shared = Arc<Mutex<Names>>;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap()
}

struct Link {
    out: mpsc::UnboundedSender<Request>,
    /// Ends once everything was sent and the other side closed.
    task: JoinHandle<()>,
}

pub struct Links {
    names: Shared,
    /// The last one hosts new turns.
    links: Vec<Link>,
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
}

/// The sockets of every process that hosts agents for one workspace.
fn sockets(prefix: &Path) -> Vec<PathBuf> {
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

/// Return None if nothing there can continue.
async fn find(path: &Path) -> Option<Found> {
    let Ok(mut stream) = UnixStream::connect(path).await else {
        // Left by a crash. Only the owner of the workspace gets here.
        let _ = std::fs::remove_file(path);
        return None;
    };
    let mut turns = Vec::new();
    let mut described = Vec::new();
    let state = async {
        if !matches!(receive(&mut stream).await?, Reply::Welcome(VERSION)) {
            return Err(io::Error::other("Other version"));
        }
        loop {
            match receive(&mut stream).await? {
                Reply::Turn(session, turn) => turns.push((session, *turn)),
                Reply::Capabilities(name, c) => described.push(Msg::BackendCapabilities(name, c)),
                Reply::Options(name, o) => described.push(Msg::BackendOptions(name, o)),
                Reply::Ready => return Ok(()),
                _ => {}
            }
        }
    };
    if matches!(timeout(STATE, state).await, Ok(Ok(()))) {
        return Some(Found {
            stream,
            turns,
            described,
        });
    }
    // Its turns end here. The provider keeps what they did so far.
    let _ = protocol::send(&mut stream, &Request::Stop).await;
    None
}

async fn receive(stream: &mut UnixStream) -> io::Result<Reply> {
    protocol::receive(stream, protocol::AGENTS)
        .await?
        .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

fn spawn(socket: &Path) -> io::Result<Child> {
    Command::new(env::current_exe()?)
        .arg("agents")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // The log of the workspace.
        .stderr(Stdio::inherit())
        .spawn()
}

async fn connect(child: &mut Child, socket: &Path) -> io::Result<UnixStream> {
    let deadline = Instant::now() + START;
    loop {
        if let Ok(mut stream) = UnixStream::connect(socket).await {
            if !matches!(receive(&mut stream).await?, Reply::Welcome(VERSION)) {
                return Err(io::Error::other("Naive was rebuilt while it started"));
            }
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
        app: &mut App,
    ) -> io::Result<(Self, mpsc::Receiver<Event>, mpsc::Receiver<Call>)> {
        let (events, received) = mpsc::channel(256);
        let (calls, called) = mpsc::channel(32);
        let mut links = Self {
            names: Shared::default(),
            links: Vec::new(),
            providers: Arc::default(),
        };
        let mut finished = Vec::new();
        for path in sockets(prefix) {
            let Some(found) = find(&path).await else {
                continue;
            };
            for msg in found.described {
                // Valid until this workspace's own connection replaces it.
                if let Msg::BackendCapabilities(name, _) = &msg {
                    lock(&links.providers).insert(name.clone());
                }
                app.update(msg);
            }
            let (out, requests) = mpsc::unbounded_channel();
            for (uuid, turn) in found.turns {
                finished.extend(links.adopt(app, uuid, turn, &out));
            }
            let reader = links.reader(false, &out, &events, &calls);
            let task = tokio::spawn(pump(found.stream, requests, reader));
            links.links.push(Link { out, task });
        }
        links.start(registry, prefix, &events, &calls)?;
        if !finished.is_empty() {
            // More than the channel holds could have ended in the meantime.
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
        // Another window can own the session by now. Its history shows the turn.
        let run = app
            .session_by_uuid(uuid)
            .and_then(|session| app.adopt(session, turn));
        let Some(run) = run else {
            if outcome.is_some() {
                let _ = out.send(Request::Forget(uuid, there));
            } else if app.session_by_uuid(uuid).is_none() {
                // The workspace crashed before saving this session, so nobody
                // can ever answer or stop its agent.
                let _ = out.send(Request::Action {
                    session: uuid,
                    provider,
                    action: Action::Interrupt(here),
                });
            }
            return None;
        };
        let mut names = lock(&self.names);
        names.sessions.insert(uuid, run.session);
        names.runs.insert(run, (self.links.len(), there));
        outcome.map(|outcome| AgentEvent::Turn {
            run,
            change: Change::Finished(outcome),
        })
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
        events: &mpsc::Sender<Event>,
        calls: &mpsc::Sender<Call>,
    ) -> io::Result<()> {
        let started = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
        let mut socket = prefix.as_os_str().to_owned();
        socket.push(format!("-{started:x}-{:x}.agents", std::process::id()));
        let socket = PathBuf::from(socket);
        let mut child = spawn(&socket)?;
        let (out, requests) = mpsc::unbounded_channel();
        let _ = out.send(Request::Open(registry.providers()));
        // Read the options again, in case the adapters changed.
        for name in lock(&self.providers).iter() {
            let _ = out.send(Request::Connect(name.clone()));
        }
        let reader = self.reader(true, &out, events, calls);
        let task = tokio::spawn(async move {
            match connect(&mut child, &socket).await {
                Ok(stream) => pump(stream, requests, reader).await,
                Err(error) => {
                    // Refuse further requests before reporting those already here.
                    drop(requests);
                    reader.lost(&format!("{error} · Restart Naive")).await;
                }
            }
        });
        self.links.push(Link { out, task });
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
        self.links.last().expect("open starts a process")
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
        let current = self.links.len() - 1;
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
            match &action {
                Action::Submit(s) => {
                    names.runs.insert(s.run, (index, s.run.index));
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
            action,
        };
        self.links[index].out.send(request).map_err(|error| {
            let Request::Action { mut action, .. } = error.0 else {
                unreachable!()
            };
            action.readdress(run.unwrap_or(RunId::session(session)));
            lock(&self.names).loads.remove(&session);
            failure(action, LOST.into())
        })
    }

    pub fn settle(&mut self, app: &App, run: RunId) {
        let session = &app.sessions()[run.session.index()];
        if session.active_turn().is_some_and(|turn| turn.id == run) {
            return;
        }
        if let Some((index, there)) = lock(&self.names).runs.remove(&run) {
            let forget = Request::Forget(session.uuid, there);
            let _ = self.links[index].out.send(forget);
        }
    }

    pub async fn close(self, keep: bool) {
        let mut tasks = Vec::new();
        for (index, link) in self.links.into_iter().enumerate() {
            let busy = lock(&self.names).runs.values().any(|(i, _)| *i == index);
            if !(keep && busy) {
                let _ = link.out.send(Request::Stop);
            }
            tasks.push(link.task);
        }
        // Everything sent so far arrives before the next workspace connects.
        let _ = timeout(SHUTDOWN + Duration::from_secs(1), async {
            for task in tasks {
                let _ = task.await;
            }
        })
        .await;
    }
}

/// Stop agents left without a workspace. Return whether there were any.
pub async fn stop(prefix: &Path, force: bool) -> io::Result<bool> {
    let mut stopped = false;
    for path in sockets(prefix) {
        let Some(mut found) = find(&path).await else {
            continue;
        };
        let running = found.turns.iter().any(|(_, turn)| turn.outcome.is_none());
        if running && !force {
            return Err(io::Error::other(
                "Agents still running · `naive stop --force` ends that work",
            ));
        }
        protocol::send(&mut found.stream, &Request::Stop).await?;
        let _ = timeout(SHUTDOWN + Duration::from_secs(1), async {
            while receive(&mut found.stream).await.is_ok() {}
        })
        .await;
        stopped = true;
    }
    Ok(stopped)
}

async fn pump(
    stream: UnixStream,
    mut requests: mpsc::UnboundedReceiver<Request>,
    mut reader: Reader,
) {
    let (mut input, mut output) = stream.into_split();
    let writer = tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            if protocol::send(&mut output, &request).await.is_err() {
                return;
            }
        }
    });
    while let Ok(Some(reply)) = protocol::receive(&mut input, protocol::AGENTS).await {
        reader.reply(reply).await;
    }
    // Refuse further requests before reporting those already sent.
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
            // The turns of an earlier process report their own end.
            Reply::Disconnected(name, reason) if current => Event::Disconnected(name, reason),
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
        // Without a receiver the workspace is closing.
        let _ = self.events.send(event).await;
    }

    /// Address an event to this workspace's own session and turn.
    fn translate(&self, uuid: Uuid, mut event: AgentEvent) -> Option<AgentEvent> {
        let mut names = lock(&self.names);
        let session = names.sessions.get(&uuid).copied();
        if let AgentEvent::Turn { run, change } = &event {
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
            names.runs.insert(run, (self.index, there));
            event.readdress(run);
        } else {
            let session = session?;
            if matches!(event, AgentEvent::History { .. }) {
                names.loads.remove(&session);
            }
            event.readdress(RunId::session(session));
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

    /// Nothing else will arrive for the work of this process.
    async fn lost(self, reason: &str) {
        let mut events = Vec::new();
        {
            let mut names = lock(&self.names);
            for (run, (index, _)) in &names.runs {
                if *index == self.index {
                    events.push(Event::Agent(AgentEvent::Turn {
                        run: *run,
                        change: Change::Finished(Outcome::Failed(reason.into())),
                    }));
                }
            }
            names.loads.retain(|session, (index, conversation)| {
                if *index != self.index {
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
        }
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
            // The earlier workspace had two turns before this one.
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
                links.links.push(Link { out, task });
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
            let event = AgentEvent::Turn { run, change };
            let reply = Reply::Agent(self.uuid(), event);
            protocol::send(&mut self.old, &reply).await.unwrap();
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
        let request = protocol::receive(stream, protocol::AGENTS);
        let request = timeout(Duration::from_secs(5), request).await.unwrap();
        request.unwrap().unwrap()
    }

    #[tokio::test]
    async fn an_adopted_turn_stays_in_its_process_and_the_next_one_moves() {
        let mut f = Fixture::new();
        // Each process numbers turns in its own way.
        assert_eq!(f.run.index, 0);
        f.links
            .send(&f.app, "p".into(), Action::Interrupt(f.run))
            .unwrap();
        let Request::Action {
            action: Action::Interrupt(run),
            session,
            ..
        } = request(&mut f.old).await
        else {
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
            f.links.settle(&f.app, f.run);
        }
        let forget = request(&mut f.old).await;
        assert!(matches!(forget, Request::Forget(uuid, 2) if uuid == f.uuid()));

        let next = submit(&mut f.app, f.parent, "Next");
        f.links.send(&f.app, "p".into(), next).unwrap();
        let Request::Action {
            action: Action::Submit(next),
            ..
        } = request(&mut f.new).await
        else {
            panic!("expected a prompt")
        };
        assert_eq!(next.text, "Next");
    }

    #[tokio::test]
    async fn a_subagent_is_followed_where_its_parent_runs() {
        let mut f = Fixture::new();
        let effect = f.app.create_child(
            f.parent,
            ChildOptions {
                native_id: Some("child".into()),
                background: true,
                ..ChildOptions::default()
            },
        );
        let Effect::Agent(follow @ Action::LoadHistory { follow: true, .. }) = effect else {
            panic!("{effect:?}")
        };
        f.links.send(&f.app, "p".into(), follow).unwrap();
        let follow = request(&mut f.old).await;
        assert!(matches!(
            follow,
            Request::Action {
                action: Action::LoadHistory { .. },
                ..
            }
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
            AgentEvent::Turn { run, change: Change::Finished(Outcome::Failed(_)) } if run == f.run
        ));
        let lost = f.links.send(&f.app, "p".into(), Action::Interrupt(f.run));
        assert!(matches!(*lost.unwrap_err(), AgentEvent::Turn { run, .. } if run == f.run));
        assert!(matches!(request(&mut f.new).await, Request::Action { .. }));
        assert!(f.events.try_recv().is_err());
    }
}
