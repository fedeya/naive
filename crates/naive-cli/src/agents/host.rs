//! The process that hosts agents. It owns their backends and MCP server and
//! records every turn until a workspace has seen how it ended. It serves one
//! workspace at a time and outlives it while turns are running.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::pending,
    io,
    path::{Path, PathBuf},
};

use naive_backend::{Event, Host, ImageProofs, Registry};
use naive_client::{
    Action, AgentEvent, Capabilities, Change, LiveTurn, OptionSpec, Outcome, RunId, Uuid,
};
use naive_core::Slots;
use naive_mcp::Call;
use serde_json::Value;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    net::{UnixListener, UnixStream, unix::OwnedReadHalf},
    sync::{mpsc, oneshot},
    time::{Duration, Instant, sleep_until, timeout},
};

use super::{
    SHUTDOWN, integrate,
    wire::{BLOCK, BURST, CONTROL_LIMIT, Executable, Handoff, Reply, Request, VERSION},
};
use crate::protocol;

/// Wait this long for the workspace that started this process.
const START: Duration = Duration::from_secs(30);
/// Keep the results of finished turns for a workspace that crashed.
const RESULTS: Duration = Duration::from_secs(10 * 60);

/// Run until nothing is left to do. `socket` is in a private directory.
#[tokio::main(flavor = "current_thread")]
pub async fn serve(socket: PathBuf) -> io::Result<()> {
    let _ = rustix::process::setsid();
    host(&socket, naive_store::data_dir()?, crate::signals()?).await
}

async fn host(
    socket: &Path,
    data: PathBuf,
    shutdown: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    let listener = UnixListener::bind(socket)?;
    let _socket = Socket(socket);
    let dir = tempfile::Builder::new()
        .prefix("naive-")
        .tempdir_in("/tmp")?;
    let (mcp, calls) = naive_mcp::Server::start(dir.path())?;
    let (host, events) = Host::with_images(Registry::from(Vec::new()));
    let mut agents = Agents::new(host, mcp, data);
    let result = tokio::select! {
        result = shutdown => result,
        () = agents.run(&listener, events, calls) => Ok(()),
    };
    let _ = timeout(SHUTDOWN, agents.host.shutdown()).await;
    result
}

struct Socket<'a>(&'a Path);

impl Drop for Socket<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

struct Client {
    /// Encoded replies.
    out: mpsc::Sender<Encoded>,
    requests: mpsc::Receiver<Request>,
    writer: tokio::task::JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

#[derive(PartialEq)]
enum Role {
    Starting,
    Current,
    Parked,
    Retiring,
}

struct Agents {
    host: Host,
    mcp: naive_mcp::Server,
    slots: Slots,
    data: PathBuf,
    reservations: HashMap<RunId, std::fs::File>,
    live: HashMap<RunId, LiveTurn>,
    images: naive_backend::TurnImages,
    capabilities: HashMap<String, Capabilities>,
    options: HashMap<String, Vec<OptionSpec>>,
    client: Option<Client>,
    role: Role,
    executable: Option<Executable>,
    /// New submissions must never alias an old turn or its late events.
    next: usize,
    /// Without a client or a running turn, exit at this time.
    waiting: Instant,
    asked: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
    /// Tools called while no workspace was attached.
    queued: VecDeque<Call>,
    serial: u64,
}

impl Agents {
    fn new(host: Host, mcp: naive_mcp::Server, data: PathBuf) -> Self {
        Self {
            host,
            mcp,
            slots: Slots::default(),
            data,
            reservations: HashMap::new(),
            live: HashMap::new(),
            images: Default::default(),
            capabilities: HashMap::new(),
            options: HashMap::new(),
            client: None,
            role: Role::Starting,
            executable: Executable::current(),
            next: 0,
            waiting: Instant::now() + START,
            asked: HashMap::new(),
            queued: VecDeque::new(),
            serial: 0,
        }
    }

    async fn run(
        &mut self,
        listener: &UnixListener,
        mut events: mpsc::Receiver<(Event, ImageProofs)>,
        mut calls: mpsc::Receiver<Call>,
    ) {
        let mut incoming = std::pin::pin!(hello(listener));
        loop {
            let attached = self.client.is_some();
            if self.role == Role::Retiring && self.live.is_empty() {
                return;
            }
            let busy = self.live.values().any(|turn| turn.outcome.is_none());
            tokio::select! {
                result = &mut incoming, if !attached => {
                    incoming.set(hello(listener));
                    match result {
                        Ok((stream, Request::Attach)) => self.attach(stream).await,
                        Ok((_, Request::Stop)) => return,
                        Ok((mut stream, Request::StopIfIdle)) => {
                            if self.live.is_empty() { return; }
                            let _ = protocol::send(&mut stream, &Reply::Busy).await;
                        }
                        _ => {}
                    }
                }
                request = async {
                    match &mut self.client {
                        Some(client) => client.requests.recv().await,
                        None => pending().await,
                    }
                } => match request {
                    Some(Request::Stop) => return,
                    Some(request) => self.request(request).await,
                    None => self.detach(),
                },
                Some((event, images)) = events.recv() => self.event(event, images).await,
                Some(call) = calls.recv() => self.call(call).await,
                () = sleep_until(self.waiting), if !attached && !busy => return,
            }
        }
    }

    async fn attach(&mut self, stream: UnixStream) {
        let (input, output) = stream.into_split();
        let (out, replies) = mpsc::channel(256);
        let (tx, requests) = mpsc::channel(64);
        let (answers, cached) = mpsc::channel(1);
        let writer = tokio::spawn(write(output, replies, cached));
        tokio::spawn(read(input, tx, answers));
        self.client = Some(Client {
            out,
            requests,
            writer,
        });
        match self.role {
            Role::Starting => self.role = Role::Current,
            Role::Parked => {
                self.send(Reply::Handoff(Handoff {
                    executable: self.executable.filter(|_| self.host.reusable()),
                    providers: self.host.registry.providers(),
                    next: self.next,
                }))
                .await;
                self.role = Role::Current;
            }
            _ => {}
        }
        for (name, capabilities) in self.capabilities.clone() {
            self.send(Reply::Capabilities(name, capabilities)).await;
        }
        for (name, options) in self.options.clone() {
            self.send(Reply::Options(name, options)).await;
        }
        let mut sent = HashSet::new();
        for (run, turn) in std::mem::take(&mut self.live) {
            let proofs = self.images.for_turn(&turn);
            let reply = Reply::Turn(self.slots.uuid(run.session), Box::new(turn));
            let mut encoded = encode_with(&reply, proofs);
            encoded.images.retain(|key| sent.insert(key.clone()));
            self.write(encoded).await;
            if let Reply::Turn(_, turn) = reply {
                self.live.insert(run, *turn);
            }
        }
        self.send(Reply::Ready).await;
        while self.client.is_some()
            && let Some(call) = self.queued.pop_front()
        {
            self.call(call).await;
        }
    }

    fn retire(&mut self) {
        self.role = Role::Retiring;
        self.host.retire();
    }

    fn detach(&mut self) {
        self.client = None;
        if self.role == Role::Current {
            self.retire();
        }
        self.waiting = Instant::now() + if self.live.is_empty() { START } else { RESULTS };
        for (_, reply) in self.asked.drain() {
            let _ = reply.send(Err(
                "Naive restarted during this call. Check whether it took effect before retrying"
                    .into(),
            ));
        }
    }

    async fn send(&self, reply: Reply) {
        if self.client.is_some() {
            self.write(encode(&reply)).await;
        }
    }

    async fn write(&self, reply: Encoded) {
        if let Some(client) = &self.client {
            let _ = client.out.send(reply).await;
        }
    }

    async fn request(&mut self, request: Request) {
        match request {
            Request::Stop | Request::StopIfIdle | Request::Attach | Request::CachedImages(_) => {}
            Request::Park => self.role = Role::Parked,
            Request::Retire => self.retire(),
            Request::Open(providers) => self.host.registry = providers.into(),
            Request::Connect(name) => {
                let _ = self.host.connect(&name);
            }
            Request::Action {
                session,
                provider,
                action,
            } => {
                let mut action = *action;
                let session = self.slots.id(session);
                let index = action.run().map_or(0, |run| run.index);
                let run = RunId { session, index };
                action.readdress(run);
                if let Action::Submit(submission) = &action {
                    self.next = self.next.max(index + 1);
                    let turn = LiveTurn::submitted(provider.clone(), submission);
                    self.images.forget(run);
                    self.live.insert(run, turn);
                    match naive_store::reserve_turn(&self.data, self.slots.uuid(session)) {
                        Ok(file) => {
                            self.reservations.insert(run, file);
                        }
                        Err(error) => {
                            self.agent(*naive_backend::failure(action, error.to_string()))
                                .await;
                            return;
                        }
                    }
                } else if let Some(turn) = self.live.get_mut(&run) {
                    turn.request(&action);
                }
                let sent = match integrate(&self.mcp, &mut action) {
                    Ok(()) => self.host.send(&provider, action),
                    Err(error) => Err(naive_backend::failure(action, error)),
                };
                if let Err(event) = sent {
                    self.agent(*event).await;
                }
            }
            Request::ToolResult(id, result) => {
                if let Some(reply) = self.asked.remove(&id) {
                    let _ = reply.send(result);
                }
            }
            Request::Forget(session, index) => {
                let session = self.slots.id(session);
                let run = RunId { session, index };
                self.images.forget(run);
                self.live.remove(&run);
                self.reservations.remove(&run);
            }
        }
    }

    async fn event(&mut self, event: Event, images: ImageProofs) {
        match event {
            Event::Capabilities(name, capabilities) => {
                self.capabilities.insert(name.clone(), capabilities);
                self.send(Reply::Capabilities(name, capabilities)).await;
            }
            Event::Options(name, options) => {
                self.options.insert(name.clone(), options.clone());
                self.send(Reply::Options(name, options)).await;
            }
            Event::Agent(event) => self.publish(event, images).await,
            Event::Disconnected(name, reason) => {
                let lost: Vec<_> = self
                    .live
                    .iter()
                    .filter(|(_, turn)| turn.provider == name && turn.outcome.is_none())
                    .map(|(run, _)| *run)
                    .collect();
                for run in lost {
                    let change = Change::Finished(Outcome::Failed(reason.clone()));
                    self.agent(AgentEvent::turn(run, change)).await;
                }
                self.send(Reply::Disconnected(name, reason)).await;
            }
        }
    }

    async fn agent(&mut self, event: AgentEvent) {
        self.publish(event, ImageProofs::default()).await;
    }

    async fn publish(&mut self, event: AgentEvent, images: ImageProofs) {
        if let AgentEvent::Turn { run, change, .. } = &event {
            if matches!(change, Change::Joined(..)) {
                self.images.forget(*run);
            } else if self.live.get(run).is_some_and(|t| t.outcome.is_none()) {
                self.images.record(*run, change, &images);
            }
        }
        let reply = Reply::Agent(self.slots.uuid(event.session()), event);
        let encoded = self.client.is_some().then(|| encode_with(&reply, images));
        let Reply::Agent(_, event) = reply else {
            unreachable!()
        };
        if let AgentEvent::Turn {
            run,
            change,
            duration_ms,
        } = event
        {
            if let Change::Joined(conversation, prompt) = change {
                self.next = self.next.max(run.index + 1);
                let turn = LiveTurn::joined(run, conversation, prompt);
                self.live.insert(run, turn);
            } else if let Some(turn) = self.live.get_mut(&run).filter(|t| t.outcome.is_none()) {
                turn.apply_timed(change, duration_ms);
                if self.client.is_none() && turn.outcome.is_some() {
                    self.waiting = Instant::now() + RESULTS;
                }
            } else {
                return;
            }
        }
        if let Some(encoded) = encoded {
            self.write(encoded).await;
        }
    }

    async fn call(&mut self, call: Call) {
        if call.reply.is_closed() {
            return;
        }
        if self.client.is_none() {
            self.queued.push_back(call);
            return;
        }
        self.serial += 1;
        self.asked.retain(|_, reply| !reply.is_closed());
        self.asked.insert(self.serial, call.reply);
        let message = Reply::ToolCall {
            id: self.serial,
            session: self.slots.uuid(call.session),
            name: call.name,
            args: call.args,
        };
        self.send(message).await;
    }
}

async fn hello(listener: &UnixListener) -> io::Result<(UnixStream, Request)> {
    let (mut stream, _) = listener.accept().await?;
    protocol::send(&mut stream, &Reply::Welcome(VERSION)).await?;
    let request = timeout(START, protocol::receive(&mut stream, protocol::AGENTS))
        .await??
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    Ok((stream, request))
}

struct Encoded {
    proofs: ImageProofs,
    json: Vec<u8>,
    images: Vec<String>,
    session: Option<Uuid>,
}

fn encode(reply: &Reply) -> Encoded {
    encode_with(reply, ImageProofs::default())
}

fn encode_with(reply: &Reply, proofs: ImageProofs) -> Encoded {
    fn collect(value: &Value, keys: &mut Vec<String>, proofs: &ImageProofs) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(key)) = map.get("graphic")
                    && !keys.contains(key)
                    && (proofs.contains(key) || naive_backend::can_export_image(key))
                {
                    keys.push(key.clone());
                }
                for child in map.values() {
                    collect(child, keys, proofs);
                }
            }
            Value::Array(array) => {
                for child in array {
                    collect(child, keys, proofs);
                }
            }
            _ => {}
        }
    }
    let mut images = Vec::new();
    match reply {
        Reply::Turn(_, turn) => {
            for data in turn.data() {
                collect(data, &mut images, &proofs);
            }
            images.retain(|key| proofs.contains(key));
        }
        Reply::Agent(_, event) => match event {
            AgentEvent::Turn { change, .. } => match change {
                Change::Item(item) => collect(&item.info.data, &mut images, &proofs),
                Change::Requested(request) => collect(&request.data, &mut images, &proofs),
                _ => {}
            },
            AgentEvent::History {
                result: Ok(turns), ..
            } => {
                for item in turns.iter().flat_map(|turn| &turn.items) {
                    collect(&item.info.data, &mut images, &proofs);
                }
            }
            AgentEvent::Signal { data, .. } => collect(data, &mut images, &proofs),
            _ => {}
        },
        _ => {}
    }
    Encoded {
        proofs,
        session: reply.live_session(),
        json: serde_json::to_vec(reply).expect("replies only have string keys"),
        images,
    }
}

const LOOKAHEAD: usize = 16;
const LOOKAHEAD_BYTES: usize = 128 << 10;

struct Queue {
    incoming: mpsc::Receiver<Encoded>,
    held: VecDeque<Encoded>,
}

struct Replies {
    queue: Queue,
    answers: mpsc::Receiver<Vec<String>>,
    pending: bool,
}

impl Queue {
    async fn wait_for_image<T>(
        &mut self,
        out: &mut (impl AsyncWrite + Unpin),
        session: Uuid,
        work: impl Future<Output = io::Result<T>>,
    ) -> io::Result<T> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                biased;
                result = &mut work => return result,
                Some(event) = self.control(session, true) => {
                    protocol::send_encoded(out, &event.json).await?;
                }
            }
        }
    }

    async fn next(&mut self) -> Option<Encoded> {
        match self.held.pop_front() {
            Some(reply) => Some(reply),
            None => self.incoming.recv().await,
        }
    }

    /// Keep the first unsent reply of each session ahead of all its successors.
    /// Global messages (including disconnects) are barriers for every session.
    async fn control(&mut self, session: Uuid, wait: bool) -> Option<Encoded> {
        let mut bytes = 0;
        for i in 0..LOOKAHEAD {
            if i == self.held.len() {
                let next = if wait {
                    self.incoming.recv().await?
                } else {
                    self.incoming.try_recv().ok()?
                };
                self.held.push_back(next);
            }
            let reply = &self.held[i];
            let other = reply.session?;
            if other != session
                && reply.images.is_empty()
                && reply.json.len() <= CONTROL_LIMIT as usize
                && !self
                    .held
                    .iter()
                    .take(i)
                    .any(|earlier| earlier.session == Some(other))
            {
                return self.held.remove(i);
            }
            bytes += reply.json.len();
            if bytes >= LOOKAHEAD_BYTES {
                break;
            }
        }
        None
    }
}

impl Replies {
    async fn check(
        &mut self,
        out: &mut (impl AsyncWrite + Unpin),
        session: Uuid,
        images: &mut Vec<String>,
    ) -> io::Result<()> {
        if self.pending && self.answers.try_recv().is_err() {
            return Ok(());
        }
        protocol::send(out, &Reply::CheckImages(images.clone())).await?;
        self.pending = true;
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            tokio::select! {
                biased;
                () = sleep_until(deadline) => break,
                answer = self.answers.recv() => {
                    if let Some(keys) = answer {
                        self.pending = false;
                        images.retain(|key| !keys.contains(key));
                    }
                    break;
                }
                Some(event) = self.queue.control(session, true) => {
                    protocol::send_encoded(out, &event.json).await?;
                }
            }
        }
        Ok(())
    }

    async fn send(
        &mut self,
        out: &mut (impl AsyncWrite + Unpin),
        mut reply: Encoded,
    ) -> io::Result<()> {
        let mut offers = reply.proofs.offers(&reply.images);
        reply
            .images
            .retain(|key| offers.contains(key) || naive_backend::can_export_image(key));
        if let Some(session) = reply.session
            && !reply.images.is_empty()
        {
            self.check(out, session, &mut reply.images).await?;
            offers.retain(&reply.images);
        }
        for key in reply.images {
            let image = if let Some(session) = reply.session
                && offers.contains(&key)
            {
                self.queue
                    .wait_for_image(out, session, offers.image(&key))
                    .await?
            } else if offers.contains(&key) {
                offers.image(&key).await?
            } else {
                naive_backend::export_image(&key)
            };
            let Some(image) = image else {
                continue;
            };
            let data = [
                image.png.as_bytes(),
                image.source.as_deref().unwrap_or_default(),
            ];
            if let Some(session) = reply.session {
                protocol::send(out, &Reply::LiveImage(session, Box::new(image.header))).await?;
                for block in data.into_iter().flat_map(|part| part.chunks(BLOCK)) {
                    for _ in 0..BURST {
                        let Some(event) = self.queue.control(session, false).await else {
                            break;
                        };
                        out.write_u32(0).await?;
                        protocol::send_encoded(out, &event.json).await?;
                    }
                    out.write_u32(block.len() as u32).await?;
                    out.write_all(block).await?;
                }
            } else {
                protocol::send(out, &Reply::Image(Box::new(image.header))).await?;
                for part in data {
                    out.write_all(part).await?;
                }
            }
            offers.release(&key);
        }
        protocol::send_encoded(out, &reply.json).await
    }
}

async fn write(
    mut out: impl AsyncWrite + Unpin,
    incoming: mpsc::Receiver<Encoded>,
    answers: mpsc::Receiver<Vec<String>>,
) {
    let mut replies = Replies {
        queue: Queue {
            incoming,
            held: VecDeque::new(),
        },
        answers,
        pending: false,
    };
    while let Some(reply) = replies.queue.next().await {
        if replies.send(&mut out, reply).await.is_err() {
            return;
        }
    }
}

async fn read(
    mut input: OwnedReadHalf,
    requests: mpsc::Sender<Request>,
    answers: mpsc::Sender<Vec<String>>,
) {
    while let Ok(Some(request)) = protocol::receive(&mut input, protocol::AGENTS).await {
        if let Request::CachedImages(keys) = request {
            let _ = answers.try_send(keys);
        } else if requests.send(request).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{Response, Uuid};
    use naive_core::Workspace;
    use serde_json::json;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        task::JoinHandle,
    };

    /// An agent that reports its MCP credentials and waits for an answer.
    const ADAPTER: &str = r#"
        return {
          capabilities = { respond = true },
          connect = function()
            local current
            return {
              retire = function() current:notice("Retiring") end,
              submit = function(run, text, _, _, _, integration)
                current = run
                run:started("thread")
                if integration.server then
                  run:final("env", naive.json.encode(integration.server.env))
                end
                run:request {
                  id = "ask", kind = "approval", title = "Approval", description = text,
                  actions = { { id = "yes", label = "Yes" } },
                }
              end,
              respond = function(run)
                run:final("done", "Finished")
                run:finish("completed", nil, 154000)
              end,
            }
          end,
        }
    "#;

    struct Fixture {
        dir: tempfile::TempDir,
        task: JoinHandle<io::Result<()>>,
        session: Uuid,
        run: RunId,
        action: Option<Action>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir_in("/tmp").unwrap();
            std::fs::write(dir.path().join("sample.lua"), ADAPTER).unwrap();
            let socket = dir.path().join("test.agents");
            let data = dir.path().to_owned();
            std::fs::create_dir(data.join("sessions")).unwrap();
            let task = tokio::spawn(async move { host(&socket, data, pending()).await });
            let mut ws = Workspace::default();
            let id = ws.create("/work".into());
            ws.set_draft(id, "Go".into());
            let mut submission = ws.submit(id).unwrap();
            submission.integration = Some(Box::new(json!({
                "tools": [{ "name": "links", "inputSchema": { "type": "object" } }]
            })));
            Self {
                task,
                session: ws.get(id).unwrap().uuid,
                run: submission.run,
                action: Some(Action::Submit(submission)),
                dir,
            }
        }

        async fn connect(&self) -> UnixStream {
            let socket = self.dir.path().join("test.agents");
            let connected = async {
                loop {
                    if let Ok(stream) = UnixStream::connect(&socket).await {
                        return stream;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            let mut stream = timeout(Duration::from_secs(5), connected).await.unwrap();
            assert!(matches!(next(&mut stream).await, Reply::Welcome(VERSION)));
            ask(&mut stream, Request::Attach).await;
            stream
        }

        fn action(&self, action: Action) -> Request {
            Request::Action {
                session: self.session,
                provider: "sample".into(),
                action: Box::new(action),
            }
        }

        async fn submit(&mut self) -> UnixStream {
            let mut client = self.connect().await;
            assert!(matches!(next(&mut client).await, Reply::Ready));
            let path = self.dir.path().join("?.lua");
            let provider = json!({ "name": "sample", "module": "sample", "path": path, "dirs": [], "flags": {} });
            let providers = vec![serde_json::from_value(provider).unwrap()];
            ask(&mut client, Request::Open(providers)).await;
            let submit = self.action.take().unwrap();
            ask(&mut client, self.action(submit)).await;
            client
        }

        /// Submit the prompt from a first workspace, up to its approval.
        async fn begin(&mut self) -> (UnixStream, Value) {
            let mut client = self.submit().await;
            let mut env = Value::Null;
            loop {
                match next(&mut client).await {
                    Reply::Agent(_, AgentEvent::Turn { change, .. }) => match change {
                        Change::Final { text, .. } => env = serde_json::from_str(&text).unwrap(),
                        Change::Requested(_) => return (client, env),
                        _ => {}
                    },
                    Reply::Capabilities(..) => {}
                    reply => panic!("{reply:?}"),
                }
            }
        }

        /// Read the state that another workspace finds.
        async fn turns(&self, client: &mut UnixStream) -> Vec<LiveTurn> {
            let mut turns = Vec::new();
            loop {
                match next(client).await {
                    Reply::Turn(session, turn) => {
                        assert_eq!(session, self.session);
                        turns.push(*turn);
                    }
                    Reply::Ready => return turns,
                    _ => {}
                }
            }
        }

        fn answer(&self) -> Request {
            self.action(Action::Respond(Response {
                run: self.run,
                request: "ask".into(),
                action: "yes".into(),
                text: None,
            }))
        }

        async fn exits(self) {
            let ended = timeout(Duration::from_secs(5), self.task).await;
            ended.unwrap().unwrap().unwrap();
            assert!(!self.dir.path().join("test.agents").exists());
        }
    }

    async fn next(client: &mut UnixStream) -> Reply {
        let reply = protocol::receive(client, protocol::AGENTS);
        let reply = timeout(Duration::from_secs(5), reply).await.unwrap();
        reply.unwrap().expect("the host closed the connection")
    }

    async fn ask(client: &mut UnixStream, request: Request) {
        protocol::send(client, &request).await.unwrap();
    }

    #[tokio::test]
    async fn repeated_images_follow_workspace_hits_and_evictions() {
        let mut fixture = Fixture::new();
        let dir = fixture.dir.path();
        image::RgbImage::new(37, 29)
            .save(dir.join("chart.png"))
            .unwrap();
        image::RgbImage::new(29, 37)
            .save(dir.join("other.png"))
            .unwrap();
        std::fs::write(
            dir.join("sample.lua"),
            r#"
            return { connect = function() return {
                submit = function(run)
                    run:started("thread")
                    local image = naive.thumbnail { path = "CHART" }
                    local other = naive.thumbnail { path = "OTHER" }
                    for i = 1, 4 do
                        run:item { id = "chart", title = tostring(i), kind = "tool",
                            status = "completed", data = { thumbnail = image, thumbnail_index = 1,
                                images = { { index = 2, thumbnail = image }, { index = 3, thumbnail = other } } } }
                    end
                end,
            } end }
            "#
            .replace("CHART", dir.join("chart.png").to_str().unwrap())
            .replace("OTHER", dir.join("other.png").to_str().unwrap()),
        )
        .unwrap();
        let mut client = fixture.submit().await;
        for hits in [0, 2, 1, 0] {
            let keys = loop {
                match next(&mut client).await {
                    Reply::Capabilities(..)
                    | Reply::Agent(
                        _,
                        AgentEvent::Turn {
                            change: Change::Started(_),
                            ..
                        },
                    ) => {}
                    Reply::CheckImages(keys) => break keys,
                    other => panic!("unexpected {other:?}"),
                }
            };
            assert_eq!(keys.len(), 2);
            assert_ne!(keys[0], keys[1]);
            ask(&mut client, Request::CachedImages(keys[..hits].to_vec())).await;
            for _ in hits..keys.len() {
                let Reply::LiveImage(session, header) = next(&mut client).await else {
                    panic!("missing image")
                };
                assert_eq!(session, fixture.session);
                header
                    .receive_with(super::super::link::Blocks {
                        input: &mut client,
                        session,
                        deliver: async |_event: Reply| panic!("unexpected event"),
                    })
                    .await
                    .unwrap();
            }
            let Reply::Agent(
                _,
                AgentEvent::Turn {
                    change: Change::Item(item),
                    ..
                },
            ) = next(&mut client).await
            else {
                panic!("missing tool result")
            };
            let data = &item.info.data;
            assert_eq!(data["images"][0]["thumbnail"], data["thumbnail"]);
            assert_eq!(data["images"][1]["index"], 3);
            for thumbnail in [&data["thumbnail"], &data["images"][1]["thumbnail"]] {
                assert!(keys.iter().any(|key| thumbnail["graphic"] == *key));
            }
        }
        ask(&mut client, Request::Stop).await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn late_cache_answers_never_suppress_the_next_transfer() {
        let (sender, mut peer) = UnixStream::pair().unwrap();
        let (_, mut output) = sender.into_split();
        let (tx, answers) = mpsc::channel(1);
        let (_send, incoming) = mpsc::channel(1);
        let mut checks = Replies {
            queue: Queue {
                incoming,
                held: VecDeque::new(),
            },
            answers,
            pending: false,
        };
        let mut keys = vec![String::from("a")];
        checks
            .check(&mut output, Uuid::nil(), &mut keys)
            .await
            .unwrap();
        assert!(matches!(next(&mut peer).await, Reply::CheckImages(_)));
        assert_eq!(keys, ["a"]);
        checks
            .check(&mut output, Uuid::nil(), &mut keys)
            .await
            .unwrap();
        tx.send(keys.clone()).await.unwrap();
        keys.push("b".into());
        let (result, ()) = tokio::join!(checks.check(&mut output, Uuid::nil(), &mut keys), async {
            let Reply::CheckImages(offered) = next(&mut peer).await else {
                panic!()
            };
            assert_eq!(offered, ["a", "b"]);
            tx.send(vec!["b".into()]).await.unwrap();
        });
        result.unwrap();
        assert_eq!(keys, ["a"]);
    }

    #[tokio::test]
    async fn a_waiting_image_allows_other_sessions_to_progress_until_it_is_ready() {
        let first = Uuid::now_v7();
        let other = Uuid::now_v7();
        let (tx, incoming) = mpsc::channel(8);
        let mut queue = Queue {
            incoming,
            held: VecDeque::new(),
        };
        let mut slots = Slots::default();
        for owner in [first, other, other, other] {
            let id = RunId::session(slots.id(owner));
            tx.try_send(encode(&Reply::Agent(
                owner,
                AgentEvent::turn(id, Change::Notice("notice".into())),
            )))
            .unwrap();
        }
        let mut bytes = Vec::new();
        let mut polls = 0;
        let work = std::future::poll_fn(|_| {
            polls += 1;
            if polls == 3 {
                std::task::Poll::Ready(Ok(()))
            } else {
                std::task::Poll::Pending
            }
        });
        queue.wait_for_image(&mut bytes, first, work).await.unwrap();
        let mut frames = bytes.as_slice();
        for _ in 0..2 {
            assert!(
                matches!(protocol::receive(&mut frames, protocol::AGENTS).await.unwrap(), Some(Reply::Agent(id,_)) if id == other)
            );
        }
        assert!(frames.is_empty());
        assert_eq!(queue.next().await.unwrap().session, Some(first));
        assert_eq!(queue.next().await.unwrap().session, Some(other));
    }

    #[tokio::test]
    async fn adoption_keeps_images_created_by_the_live_turn_without_a_client() {
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let dir = temp.path();
        std::fs::create_dir(dir.join("sessions")).unwrap();
        for width in 90..93 {
            image::RgbImage::new(width, 7)
                .save(dir.join(format!("{width}.png")))
                .unwrap();
        }
        std::fs::write(dir.join("sample.lua"), r#"
            return { connect = function() return {
                submit = function(run, _, cwd)
                    run:started("thread")
                    local function emit(id, picture)
                        run:item { id = id, title = "Chart", kind = "tool", status = "running",
                            data = { chart = picture } }
                    end
                    local function create(i) return assert(run.thumbnail {path = cwd .. "/" .. i .. ".png"}) end
                    local a = create(90)
                    emit("kept", a)
                    emit("same", a)
                    local old = create(91)
                    emit("replace", old)
                    emit("copy", naive.json.decode(naive.json.encode(old)))
                    emit("replace", create(92))
                    run:notice("ready")
                end
            } end }
        "#).unwrap();
        let provider = json!({"name":"sample","module":"sample","path":dir.join("?.lua"),"dirs":[],"flags":{}});
        let (host, mut events) = Host::with_images(Registry::from(vec![
            serde_json::from_value(provider).unwrap(),
        ]));
        let (server, _calls) = naive_mcp::Server::start(dir).unwrap();
        let mut agents = Agents::new(host, server, dir.into());
        let mut ws = Workspace::default();
        let id = ws.create(dir.into());
        let session = ws.get(id).unwrap().uuid;
        ws.set_draft(id, "Go".into()).unwrap();
        let submit = ws.submit(id).unwrap();
        let index = submit.run.index;
        agents
            .request(Request::Action {
                session,
                provider: "sample".into(),
                action: Box::new(Action::Submit(submit)),
            })
            .await;
        loop {
            let (event, images) = timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap();
            let ready = matches!(
                &event,
                Event::Agent(AgentEvent::Turn {
                    change: Change::Notice(_),
                    ..
                })
            );
            if let Event::Disconnected(_, reason) = &event {
                panic!("{reason}")
            }
            agents.event(event, images).await;
            if ready {
                break;
            }
        }
        for expected in [2, 0] {
            let (out, mut client) = UnixStream::pair().unwrap();
            agents.attach(out).await;
            let mut widths = vec![];
            let mut turns = 0;
            loop {
                match next(&mut client).await {
                    Reply::Image(header) => {
                        let info = serde_json::to_value(header).unwrap();
                        widths.push(info["original"][0].as_u64().unwrap());
                        let mut bytes = vec![0; info["png"].as_u64().unwrap() as usize];
                        tokio::io::AsyncReadExt::read_exact(&mut client, &mut bytes)
                            .await
                            .unwrap();
                    }
                    Reply::Turn(owner, _) => {
                        assert_eq!(owner, session);
                        turns += 1;
                    }
                    Reply::Capabilities(..) => {}
                    Reply::Ready => break,
                    other => panic!("unexpected {other:?}"),
                }
            }
            widths.sort();
            eprintln!("adoption images {widths:?}");
            assert_eq!(widths, [90, 92][..expected]);
            assert_eq!(turns, usize::from(expected > 0));
            agents.request(Request::Forget(session, index)).await;
            agents.detach();
        }
    }

    #[tokio::test]
    async fn a_long_unattended_turn_gets_the_full_recovery_window() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let (mcp, _calls) = naive_mcp::Server::start(dir.path()).unwrap();
        let (host, _events) = Host::new(Registry::from(Vec::new()));
        let mut agents = Agents::new(host, mcp, dir.path().into());
        let run = RunId::session(agents.slots.id(Uuid::nil()));
        let thread = naive_client::ConversationRef {
            provider: "sample".into(),
            native_id: "thread".into(),
        };
        agents
            .live
            .insert(run, LiveTurn::joined(run, thread, "Work".into()));
        agents.detach();
        agents.waiting = Instant::now();
        let finished = Instant::now();
        agents
            .agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed)))
            .await;
        assert!(agents.waiting >= finished + RESULTS);
    }

    #[tokio::test]
    async fn a_turn_that_ends_unattended_waits_until_a_workspace_records_it() {
        let mut fixture = Fixture::new();
        let (mut client, _) = fixture.begin().await;
        ask(&mut client, fixture.answer()).await;
        drop(client);
        let mut client = fixture.connect().await;
        let turns = fixture.turns(&mut client).await;
        assert_eq!(turns.len(), 1);
        if turns[0].outcome.is_none() {
            while !matches!(
                next(&mut client).await,
                Reply::Agent(
                    _,
                    AgentEvent::Turn {
                        change: Change::Finished(_),
                        ..
                    }
                )
            ) {}
        }
        drop(client);
        let mut client = fixture.connect().await;
        let turns = fixture.turns(&mut client).await;
        assert_eq!(turns[0].outcome, Some(Outcome::Completed));
        let mut viewer = Workspace::default();
        let id = viewer.create("/work".into());
        naive_core::SharedLiveTurn::from(turns.into_iter().next().unwrap())
            .adopt(&mut viewer, id)
            .unwrap();
        assert_eq!(
            viewer.get(id).unwrap().latest().unwrap().duration_ms,
            Some(154000)
        );
        let forget = Request::Forget(fixture.session, fixture.run.index);
        ask(&mut client, forget).await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn tools_wait_for_the_next_workspace_but_never_run_twice() {
        let mut fixture = Fixture::new();
        let (mut client, env) = fixture.begin().await;
        let agent = UnixStream::connect(env["NAIVE_MCP_SOCKET"].as_str().unwrap());
        let (input, mut output) = agent.await.unwrap().into_split();
        let token = env["NAIVE_MCP_TOKEN"].as_str().unwrap();
        output.write_all(token.as_bytes()).await.unwrap();
        let mut lines = BufReader::new(input).lines();
        let mut say = async |message: Value| {
            let line = format!("{message}\n");
            output.write_all(line.as_bytes()).await.unwrap();
        };
        let mut hear = async || -> Value {
            let line = timeout(Duration::from_secs(5), lines.next_line()).await;
            serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
        };
        let call = |id: u32| json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "links", "arguments": {} } });
        say(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" }
        } }))
        .await;
        hear().await;
        say(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;

        say(call(2)).await;
        assert!(matches!(next(&mut client).await, Reply::ToolCall { .. }));
        drop(client);
        let lost = hear().await;
        assert_eq!(lost["result"]["isError"], true, "{lost}");
        assert!(lost.to_string().contains("Naive restarted"));

        say(call(3)).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        let error = crate::agents::stop(&fixture.dir.path().join("test"), false)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("--force"));
        let mut client = fixture.connect().await;
        assert_eq!(fixture.turns(&mut client).await.len(), 1);
        let Reply::ToolCall { id, session, .. } = next(&mut client).await else {
            panic!("expected the queued call")
        };
        assert_eq!(session, fixture.session);
        ask(
            &mut client,
            Request::ToolResult(id, Ok(json!({ "links": 1 }))),
        )
        .await;
        let answer = hear().await;
        assert_eq!(answer["result"]["structuredContent"]["links"], 1);
        ask(&mut client, Request::Stop).await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn a_parked_worker_with_a_removed_module_only_finishes_existing_turns() {
        let mut fixture = Fixture::new();
        let (mut client, _) = fixture.begin().await;
        ask(&mut client, Request::Park).await;
        drop(client);
        std::fs::remove_file(fixture.dir.path().join("sample.lua")).unwrap();
        let mut client = fixture.connect().await;
        let Reply::Handoff(offer) = next(&mut client).await else {
            panic!()
        };
        assert!(offer.executable.is_none());
        assert_eq!(fixture.turns(&mut client).await.len(), 1);
        ask(&mut client, Request::Retire).await;
        assert!(matches!(next(&mut client).await,
            Reply::Agent(_, AgentEvent::Turn { change: Change::Notice(text), .. }) if text == "Retiring"
        ));
        ask(&mut client, fixture.answer()).await;
        while !matches!(
            next(&mut client).await,
            Reply::Agent(
                _,
                AgentEvent::Turn {
                    change: Change::Finished(Outcome::Completed),
                    duration_ms: Some(154000),
                    ..
                }
            )
        ) {}
        ask(
            &mut client,
            Request::Forget(fixture.session, fixture.run.index),
        )
        .await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn an_idle_host_waits_for_a_decision_before_retiring() {
        let fixture = Fixture::new();
        let mut client = fixture.connect().await;
        assert!(matches!(next(&mut client).await, Reply::Ready));
        ask(&mut client, Request::Park).await;
        drop(client);
        let mut client = fixture.connect().await;
        assert!(matches!(next(&mut client).await, Reply::Handoff(_)));
        assert!(matches!(next(&mut client).await, Reply::Ready));
        ask(&mut client, Request::Retire).await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn a_process_without_turns_ends_with_its_workspace() {
        let fixture = Fixture::new();
        drop(fixture.connect().await);
        fixture.exits().await;
    }
}

#[cfg(test)]
mod progress;
