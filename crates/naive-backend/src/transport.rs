//! Each active provider has one worker and, optionally, a JSON-RPC process. A
//! backend can also start other processes by itself.
//! The UI never shares its Lua state or waits for a write to a child.
use std::{
    collections::{BTreeMap, HashMap},
    io,
    process::Stdio,
    thread,
    time::Duration,
};

use naive_core::{Action, AgentEvent, Capabilities, Change, OptionSpec, Outcome};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};

use crate::{
    Provider, Registry,
    process::Processes,
    protocol::{Output, Protocol, TimerRequest},
};
use naive_lua::runtimepath::Sources;
use naive_process::Group;

const RPC_TIMEOUT: Duration = Duration::from_secs(60);

pub enum Event {
    Capabilities(String, Capabilities),
    Options(String, Vec<OptionSpec>),
    Signal(String, Value),
    Agent(AgentEvent),
    Disconnected(String, String),
}

pub struct Host {
    pub registry: Registry,
    sources: Sources,
    workers: HashMap<String, mpsc::Sender<Action>>,
    retiring: watch::Sender<bool>,
    shutdown: Vec<oneshot::Receiver<()>>,
    events: mpsc::Sender<Event>,
}

/// Report an action that could not reach its agent.
pub fn failure(action: Action, reason: String) -> Box<AgentEvent> {
    Box::new(match action {
        Action::LoadHistory {
            session,
            conversation,
            ..
        } => AgentEvent::History {
            older: None,
            session,
            conversation,
            result: Err(reason),
        },
        Action::Submit(s) => AgentEvent::turn(s.run, Change::Finished(Outcome::Failed(reason))),
        Action::Respond(response) => AgentEvent::turn(
            response.run,
            Change::ResponseFailed {
                request: response.request,
                reason,
            },
        ),
        Action::Steer { run, .. } => AgentEvent::turn(run, Change::Steered(Err(reason))),
        Action::Interrupt(run) => AgentEvent::turn(run, Change::Notice(reason)),
    })
}

impl Host {
    pub fn new(registry: Registry) -> (Self, mpsc::Receiver<Event>) {
        let (events, rx) = mpsc::channel(256);
        (
            Self {
                registry,
                sources: Sources::default(),
                workers: HashMap::new(),
                retiring: watch::Sender::new(false),
                shutdown: vec![],
                events,
            },
            rx,
        )
    }

    pub fn send(&mut self, name: &str, action: Action) -> Result<(), Box<AgentEvent>> {
        let reference = match &action {
            Action::LoadHistory { conversation, .. } => Some(conversation),
            Action::Submit(submission) => submission.conversation.as_ref(),
            _ => None,
        };
        if reference.is_some_and(|r| r.provider != name) {
            return Err(failure(
                action,
                "Conversation belongs to another backend".into(),
            ));
        }
        if let Err(reason) = self.connect(name) {
            return Err(failure(action, reason));
        }
        self.workers[name]
            .try_send(action)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(a) => {
                    failure(a, format!("Backend queue full · {name}"))
                }
                mpsc::error::TrySendError::Closed(a) => {
                    failure(a, format!("Backend disconnected · {name}"))
                }
            })
    }

    /// A workspace restart must pick up edited modules and replace failed workers.
    pub fn reusable(&self) -> bool {
        self.workers.values().all(|worker| !worker.is_closed()) && self.sources.unchanged()
    }

    /// New submissions go elsewhere. Workers can release idle conversations
    /// even if a different turn keeps this host alive.
    pub fn retire(&self) {
        self.retiring.send_replace(true);
    }

    /// Start the worker unless it already exists.
    pub fn connect(&mut self, name: &str) -> Result<(), String> {
        if !self.workers.contains_key(name) {
            let Some(provider) = self.registry.get(name).cloned() else {
                return Err(format!("Backend unavailable · {name}"));
            };
            let (tx, actions) = mpsc::channel(32);
            let inbox = Inbox {
                actions,
                retiring: self.retiring.subscribe(),
            };
            let (done, wait) = oneshot::channel();
            let events = self.events.clone();
            let sources = self.sources.clone();
            let worker = thread::Builder::new()
                .name(format!("naive-{name}"))
                .spawn(move || {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .and_then(|rt| rt.block_on(run(&provider, inbox, &events, sources)));
                    if let Err(error) = result {
                        let reason = format!("{} · {error} · Restart Naive", provider.name);
                        let _ = events.blocking_send(Event::Disconnected(provider.name, reason));
                    }
                    let _ = done.send(());
                });
            worker.map_err(|e| e.to_string())?;
            self.workers.insert(name.to_owned(), tx);
            self.shutdown.push(wait);
        }
        Ok(())
    }

    pub async fn shutdown(self) {
        drop(self.workers);
        for wait in self.shutdown {
            let _ = wait.await;
        }
    }
}

fn lua_error(e: mlua::Error) -> io::Error {
    io::Error::other(e.to_string())
}

struct Pipes {
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
}

struct Inbox {
    actions: mpsc::Receiver<Action>,
    retiring: watch::Receiver<bool>,
}

async fn run(
    provider: &Provider,
    inbox: Inbox,
    events: &mpsc::Sender<Event>,
    sources: Sources,
) -> io::Result<()> {
    let mut protocol = Protocol::tracked(provider, sources).map_err(lua_error)?;
    if events
        .send(Event::Capabilities(
            provider.name.clone(),
            protocol.capabilities,
        ))
        .await
        .is_err()
    {
        return Ok(());
    }
    let mut processes = Processes::new();
    let Some(command) = protocol.command.take() else {
        let result = communicate(
            &provider.name,
            protocol,
            None,
            &mut processes,
            inbox,
            events,
        )
        .await;
        processes.shutdown().await;
        return result;
    };
    let (program, args) = command
        .split_first()
        .ok_or_else(|| io::Error::other("Empty backend command"))?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("{program} · {e}")))?;
    let mut group = Group::new(child.id());
    let pipes = Pipes {
        stdin: child.stdin.take().expect("piped stdin"),
        lines: BufReader::new(child.stdout.take().expect("piped stdout")).lines(),
    };
    let result = tokio::select! {
        _ = events.closed() => Ok(()),
        result = communicate(&provider.name, protocol, Some(pipes), &mut processes, inbox, events) => result,
    };
    processes.shutdown().await;
    if timeout(Duration::from_secs(1), child.wait()).await.is_ok() {
        group.disarm();
    } else {
        group.kill();
        group.disarm();
        let _ = child.start_kill();
        let _ = timeout(Duration::from_secs(1), child.wait()).await;
    }
    result
}

async fn communicate(
    name: &str,
    mut protocol: Protocol,
    mut pipes: Option<Pipes>,
    processes: &mut Processes,
    mut inbox: Inbox,
    events: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let mut pending = BTreeMap::new();
    let mut timers: BTreeMap<(Instant, u64), ()> = BTreeMap::new();
    let mut timer_deadlines: HashMap<u64, Instant> = HashMap::new();
    let mut output = protocol.drain();
    let mut described = false;
    let mut retired = false;
    loop {
        if protocol.ready() && !described {
            described = true;
            output.extend(protocol.describe().map_err(lua_error)?);
        }
        for item in output {
            match item {
                Output::Event(event) => {
                    if events.send(Event::Agent(event)).await.is_err() {
                        return Ok(());
                    }
                }
                Output::Options(options) => {
                    let event = Event::Options(name.to_owned(), options);
                    if events.send(event).await.is_err() {
                        return Ok(());
                    }
                }
                Output::Signal(data) => {
                    let event = Event::Signal(name.to_owned(), data);
                    if events.send(event).await.is_err() {
                        return Ok(());
                    }
                }
                Output::Process(request) => processes.apply(request)?,
                Output::Timer(TimerRequest::Schedule(id, delay)) => {
                    let when = Instant::now()
                        .checked_add(delay)
                        .ok_or_else(|| io::Error::other("Timer delay out of range"))?;
                    timers.insert((when, id), ());
                    timer_deadlines.insert(id, when);
                }
                Output::Timer(TimerRequest::Cancel(id)) => {
                    if let Some(when) = timer_deadlines.remove(&id) {
                        timers.remove(&(when, id));
                    }
                }
                Output::Send(message) => {
                    let Some(pipes) = &mut pipes else {
                        return Err(io::Error::other("RPC requires a backend command"));
                    };
                    if let (Some(id), Some(method)) =
                        (message["id"].as_u64(), message["method"].as_str())
                    {
                        pending.insert(id, (Instant::now() + RPC_TIMEOUT, method.to_owned()));
                    }
                    let mut bytes = serde_json::to_vec(&message)?;
                    bytes.push(b'\n');
                    timeout(RPC_TIMEOUT, pipes.stdin.write_all(&bytes)).await??;
                }
            }
        }
        if !protocol.ready() && pending.is_empty() && !protocol.waiting() {
            return Err(io::Error::other(
                "Backend initialization did not signal ready",
            ));
        }
        let deadline = pending.first_key_value().map(|(_, (when, _))| *when);
        let next_timer = timers.first_key_value().map(|(&(when, _), _)| when);
        output = tokio::select! {
            _ = events.closed() => return Ok(()),
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                let (_, (_,method)) = pending.pop_first().unwrap();
                return Err(io::Error::new(io::ErrorKind::TimedOut,format!("Request timed out · {method}")));
            }
            _ = sleep_until(next_timer.unwrap_or_else(Instant::now)), if next_timer.is_some() => {
                let ((_, id), _) = timers.pop_first().unwrap();
                timer_deadlines.remove(&id);
                protocol.fire_timer(id).map_err(lua_error)?
            }
            Ok(_) = inbox.retiring.wait_for(|retiring| *retiring), if protocol.ready() && !retired => {
                if let Ok(action) = inbox.actions.try_recv() {
                    protocol.command(action).map_err(lua_error)?
                } else {
                    retired = true;
                    protocol.retire().map_err(lua_error)?
                }
            }
            action = inbox.actions.recv(), if protocol.ready() => match action {
                Some(action) => protocol.command(action).map_err(lua_error)?,
                None => return Ok(()),
            },
            (id, event) = processes.next() => protocol.process(id, event).map_err(lua_error)?,
            line = async { pipes.as_mut().unwrap().lines.next_line().await }, if pipes.is_some() => {
                let line = line?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof,"Backend closed the connection"))?;
                let msg: Value = serde_json::from_str(&line)?;
                if msg.get("method").is_none() && let Some(id) = msg["id"].as_u64() {
                    pending.remove(&id);
                }
                protocol.receive(msg).map_err(lua_error)?
            }
        };
    }
}
