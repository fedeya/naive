//! The process that hosts agents. It owns their backends and MCP server and
//! records every turn until a workspace has seen how it ended. It serves one
//! workspace at a time and outlives it while turns are running.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::pending,
    io,
    path::{Path, PathBuf},
};

use naive_backend::{Event, Host, Registry};
use naive_client::{
    Action, AgentEvent, Capabilities, Change, LiveTurn, OptionSpec, Outcome, RunId, Uuid,
};
use naive_core::Slots;
use naive_mcp::Call;
use serde_json::Value;
use tokio::{
    io::AsyncWriteExt,
    net::{
        UnixListener, UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{mpsc, oneshot},
    time::{Duration, Instant, sleep_until, timeout},
};

use super::{
    SHUTDOWN, integrate,
    wire::{self, Executable, Handoff, Reply, Request, VERSION},
};

/// Wait this long for the workspace that started this process.
const START: Duration = Duration::from_secs(30);
/// Keep the results of finished turns for a workspace that crashed.
const RESULTS: Duration = Duration::from_secs(10 * 60);

/// Run until nothing is left to do. `socket` is in a private directory.
#[tokio::main(flavor = "current_thread")]
pub async fn serve(socket: PathBuf, data: Option<PathBuf>) -> io::Result<()> {
    let _ = rustix::process::setsid();
    let data = match data {
        Some(dir) => dir,
        None => naive_store::data_dir()?,
    };
    host(&socket, data, crate::signals()?).await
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
    let (host, events) = Host::new(Registry::from(Vec::new()));
    let mut agents = Agents::new(host, mcp, data).await;
    let result = tokio::select! {
        result = shutdown => result,
        () = agents.run(&listener, events, calls) => Ok(()),
    };
    if let Some(host) = std::sync::Arc::into_inner(agents.host) {
        let _ = timeout(SHUTDOWN, host.shutdown()).await;
    }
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
}

#[derive(PartialEq)]
enum Role {
    Starting,
    Current,
    Parked,
    Retiring,
}

struct Agents {
    host: std::sync::Arc<Host>,
    mcp: naive_mcp::Server,
    slots: Slots,
    data: PathBuf,
    reservations: HashMap<RunId, naive_store::TurnReservation>,
    live: HashMap<RunId, LiveTurn>,
    capabilities: HashMap<String, Capabilities>,
    options: HashMap<String, Vec<OptionSpec>>,
    signals: HashMap<(String, String), Value>,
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
    async fn new(host: Host, mcp: naive_mcp::Server, data: PathBuf) -> Self {
        Self {
            host: std::sync::Arc::new(host),
            mcp,
            slots: Slots::default(),
            data,
            reservations: HashMap::new(),
            live: HashMap::new(),
            capabilities: HashMap::new(),
            options: HashMap::new(),
            signals: HashMap::new(),
            client: None,
            role: Role::Starting,
            executable: Executable::current().await,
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
        mut events: mpsc::Receiver<Event>,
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
                            let _ = wire::send(&mut stream, &Reply::Busy).await;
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
                Some(event) = events.recv() => self.event(event).await,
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
        tokio::spawn(write(output, replies, cached));
        tokio::spawn(read(input, tx, answers));
        self.client = Some(Client { out, requests });
        match self.role {
            Role::Starting => self.role = Role::Current,
            Role::Parked => {
                let host = self.host.clone();
                let reusable = tokio::task::spawn_blocking(move || host.reusable())
                    .await
                    .unwrap_or(false);
                self.send(Reply::Handoff(Handoff {
                    executable: self.executable.filter(|_| reusable),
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
        for ((name, _), data) in self.signals.clone() {
            self.send(Reply::Signal(name, data)).await;
        }
        let mut sent = HashSet::new();
        for (run, turn) in std::mem::take(&mut self.live) {
            let reply = Reply::Turn(self.slots.uuid(run.session), Box::new(turn));
            let mut encoded = encode(&reply);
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
        let Some(host) = std::sync::Arc::get_mut(&mut self.host) else {
            self.detach();
            return;
        };
        match request {
            Request::Stop | Request::StopIfIdle | Request::Attach | Request::CachedImages(_) => {}
            Request::Park => self.role = Role::Parked,
            Request::Retire => self.retire(),
            Request::Open(providers) => host.registry = providers.into(),
            Request::Connect(name) => {
                let _ = host.connect(&name);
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
                    self.live.insert(run, turn);
                    let data = self.data.clone();
                    let uuid = self.slots.uuid(session);
                    match tokio::task::spawn_blocking(move || {
                        naive_store::reserve_turn(&data, uuid)
                    })
                    .await
                    .map_err(io::Error::other)
                    .and_then(std::convert::identity)
                    {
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
                    Ok(()) => host.send(&provider, action),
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
                self.live.remove(&run);
                self.reservations.remove(&run);
            }
            Request::Retain(live) => {
                let live: HashSet<Uuid> = live.into_iter().collect();
                let slots = &self.slots;
                self.mcp.retain(|id| live.contains(&slots.uuid(id)));
            }
        }
    }

    async fn event(&mut self, event: Event) {
        match event {
            Event::Capabilities(name, capabilities) => {
                self.capabilities.insert(name.clone(), capabilities);
                self.send(Reply::Capabilities(name, capabilities)).await;
            }
            Event::Options(name, options) => {
                self.options.insert(name.clone(), options.clone());
                self.send(Reply::Options(name, options)).await;
            }
            Event::Signal(name, data) => {
                if let Some(kind) = data.get("kind").and_then(Value::as_str) {
                    self.signals
                        .insert((name.clone(), kind.to_owned()), data.clone());
                }
                self.send(Reply::Signal(name, data)).await;
            }
            Event::Agent(event) => self.agent(event).await,
            Event::Disconnected(name, reason) => {
                self.signals.retain(|(provider, _), _| provider != &name);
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

    async fn agent(&mut self, mut event: AgentEvent) {
        if let AgentEvent::Turn {
            run,
            change: Change::Finished(_),
            duration_ms: duration_ms @ None,
            ..
        } = &mut event
        {
            *duration_ms = self.live.get(run).and_then(LiveTurn::elapsed_ms);
        }
        let reply = Reply::Agent(self.slots.uuid(event.session()), event);
        let encoded = self.client.is_some().then(|| encode(&reply));
        let Reply::Agent(_, event) = reply else {
            unreachable!()
        };
        if let AgentEvent::Turn {
            run,
            change,
            duration_ms,
            native_turn_id,
            joined_uuid,
        } = event
        {
            if let Change::Joined(conversation, prompt) = change {
                self.next = self.next.max(run.index + 1);
                let mut turn = LiveTurn::joined(run, conversation, prompt);
                turn.identify(joined_uuid, native_turn_id);
                self.live.insert(run, turn);
            } else if let Some(turn) = self.live.get_mut(&run).filter(|t| t.outcome.is_none()) {
                turn.identify(joined_uuid, native_turn_id);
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
    wire::send(&mut stream, &Reply::Welcome(VERSION)).await?;
    let request = timeout(START, wire::receive(&mut stream))
        .await??
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    Ok((stream, request))
}

struct Encoded {
    json: Vec<u8>,
    images: Vec<String>,
    check_cache: bool,
}

fn encode(reply: &Reply) -> Encoded {
    let mut images = Vec::new();
    match reply {
        Reply::Turn(_, turn) => {
            for data in turn.data() {
                crate::workspace::services::collect_graphics(data, &mut images);
            }
        }
        Reply::Agent(_, event) => {
            crate::workspace::services::collect_agent_event_graphics(event, &mut images)
        }
        _ => {}
    }
    Encoded {
        check_cache: matches!(reply, Reply::Agent(..)) && !images.is_empty(),
        json: serde_json::to_vec(reply).expect("replies only have string keys"),
        images,
    }
}

struct CacheChecks {
    answers: mpsc::Receiver<Vec<String>>,
    pending: bool,
}

impl CacheChecks {
    async fn check(
        &mut self,
        out: &mut OwnedWriteHalf,
        images: &mut Vec<String>,
    ) -> io::Result<()> {
        if self.pending && self.answers.try_recv().is_err() {
            return Ok(());
        }
        wire::send(out, &Reply::CheckImages(images.clone())).await?;
        self.pending = true;
        if let Ok(Some(keys)) = timeout(Duration::from_millis(250), self.answers.recv()).await {
            self.pending = false;
            images.retain(|key| !keys.contains(key));
        }
        Ok(())
    }
}

async fn send_reply(
    out: &mut OwnedWriteHalf,
    mut reply: Encoded,
    checks: &mut CacheChecks,
) -> io::Result<()> {
    if reply.check_cache {
        checks.check(out, &mut reply.images).await?;
    }
    for key in reply.images {
        if let Some(image) = naive_media::export_image(&key) {
            wire::send(out, &Reply::Image(Box::new(image.header))).await?;
            out.write_all(image.png.as_bytes()).await?;
            if let Some(source) = image.source {
                out.write_all(&source).await?;
            }
        }
    }
    wire::send_encoded(out, &reply.json).await
}

async fn write(
    mut out: OwnedWriteHalf,
    mut replies: mpsc::Receiver<Encoded>,
    answers: mpsc::Receiver<Vec<String>>,
) {
    let mut checks = CacheChecks {
        answers,
        pending: false,
    };
    while let Some(reply) = replies.recv().await {
        if send_reply(&mut out, reply, &mut checks).await.is_err() {
            return;
        }
    }
}

async fn read(
    mut input: OwnedReadHalf,
    requests: mpsc::Sender<Request>,
    answers: mpsc::Sender<Vec<String>>,
) {
    while let Ok(Some(request)) = wire::receive(&mut input).await {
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
        let reply = wire::receive(client);
        let reply = timeout(Duration::from_secs(5), reply).await.unwrap();
        reply.unwrap().expect("the host closed the connection")
    }

    async fn ask(client: &mut UnixStream, request: Request) {
        wire::send(client, &request).await.unwrap();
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
                let Reply::Image(header) = next(&mut client).await else {
                    panic!("missing image")
                };
                naive_media::receive_image(*header, &mut client)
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
        let mut checks = CacheChecks {
            answers,
            pending: false,
        };
        let mut keys = vec![String::from("a")];
        checks.check(&mut output, &mut keys).await.unwrap();
        assert!(matches!(next(&mut peer).await, Reply::CheckImages(_)));
        assert_eq!(keys, ["a"]);
        checks.check(&mut output, &mut keys).await.unwrap();
        tx.send(keys.clone()).await.unwrap();
        keys.push("b".into());
        let (result, ()) = tokio::join!(checks.check(&mut output, &mut keys), async {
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
    async fn a_long_unattended_turn_gets_the_full_recovery_window() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let (mcp, _calls) = naive_mcp::Server::start(dir.path()).unwrap();
        let (host, _events) = Host::new(Registry::from(Vec::new()));
        let mut agents = Agents::new(host, mcp, dir.path().into()).await;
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
    async fn a_reconnected_workspace_receives_the_time_that_the_host_measured() {
        let mut fixture = Fixture::new();
        let adapter = ADAPTER.replace("\"completed\", nil, 154000", "\"completed\"");
        assert_ne!(adapter, ADAPTER);
        std::fs::write(fixture.dir.path().join("sample.lua"), adapter).unwrap();
        let (client, _) = fixture.begin().await;
        drop(client);
        let mut client = fixture.connect().await;
        assert_eq!(fixture.turns(&mut client).await[0].outcome, None);
        ask(&mut client, fixture.answer()).await;
        let sent = loop {
            if let Reply::Agent(
                _,
                AgentEvent::Turn {
                    change: Change::Finished(_),
                    duration_ms,
                    ..
                },
            ) = next(&mut client).await
            {
                break duration_ms;
            }
        };
        assert!(sent.is_some());
        drop(client);
        let mut client = fixture.connect().await;
        assert_eq!(fixture.turns(&mut client).await[0].elapsed_ms(), sent);
        ask(
            &mut client,
            Request::Forget(fixture.session, fixture.run.index),
        )
        .await;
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
                    joined_uuid: None,
                    native_turn_id: None,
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
    async fn deleted_sessions_lose_mcp_grants_in_shared_host() {
        let mut fixture = Fixture::new();
        let (mut client, env) = fixture.begin().await;
        let socket = env["NAIVE_MCP_SOCKET"].as_str().unwrap();
        let token = env["NAIVE_MCP_TOKEN"].as_str().unwrap();

        ask(&mut client, Request::Retain(vec![fixture.session])).await;
        let agent = UnixStream::connect(socket).await.unwrap();
        let (input, mut output) = agent.into_split();
        output.write_all(token.as_bytes()).await.unwrap();
        let mut lines = BufReader::new(input).lines();
        let init = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
        });
        output
            .write_all(format!("{init}\n").as_bytes())
            .await
            .unwrap();
        let response = timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap();
        assert!(response.is_some());

        ask(&mut client, Request::Retain(Vec::new())).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let probe = UnixStream::connect(socket).await.unwrap();
            let (input2, mut output2) = probe.into_split();
            output2.write_all(token.as_bytes()).await.unwrap();
            let mut lines2 = BufReader::new(input2).lines();
            let closed = timeout(Duration::from_millis(50), lines2.next_line())
                .await
                .is_ok_and(|res| res.unwrap().is_none());
            if closed {
                break;
            }
            assert!(Instant::now() < deadline, "MCP grant was not revoked");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let call = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        output
            .write_all(format!("{call}\n").as_bytes())
            .await
            .unwrap();
        let revoked_call = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "links", "arguments": {} }
        });
        output
            .write_all(format!("{revoked_call}\n").as_bytes())
            .await
            .unwrap();
        let reply = timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let parsed: Value = serde_json::from_str(&reply).unwrap();
        assert!(parsed.get("error").is_some(), "{parsed}");

        ask(&mut client, Request::Stop).await;
        fixture.exits().await;
    }

    #[tokio::test]
    async fn a_process_without_turns_ends_with_its_workspace() {
        let fixture = Fixture::new();
        drop(fixture.connect().await);
        fixture.exits().await;
    }
}
