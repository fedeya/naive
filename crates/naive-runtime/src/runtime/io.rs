use super::{Runtime, Timer, submission};
use mlua::IntoLua;
use mlua::{Function, Table, Value};
use naive_client::{
    App, HttpHead, HttpSpec, NetAddress, NetEvent, NetRequest, NetSpec, ProcessEvent, ProcessInput,
    ProcessRequest, ProcessSpec, Stream, UdpSpec,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct ProcessCallbacks {
    binary: bool,
    stdout: Option<Function>,
    stderr: Option<Function>,
    exit: Option<Function>,
}

struct WorkerWake {
    id: u64,
    send: tokio::sync::mpsc::UnboundedSender<u64>,
}

impl std::task::Wake for WorkerWake {
    fn wake(self: std::sync::Arc<Self>) {
        let _ = self.send.send(self.id);
    }
}

#[derive(Default)]
struct Workers {
    next: u64,
    callbacks: BTreeMap<u64, Function>,
}

pub(super) fn workers(
    lua: &mlua::Lua,
    lent: &Table,
) -> mlua::Result<tokio::sync::mpsc::UnboundedReceiver<u64>> {
    let (send, receive) = tokio::sync::mpsc::unbounded_channel();
    lua.set_app_data(Workers::default());
    lent.set(
        "worker",
        lua.create_function(move |lua, done: Function| {
            let mut workers = lua.app_data_mut::<Workers>().unwrap();
            workers.next += 1;
            let id = workers.next;
            workers.callbacks.insert(id, done);
            drop(workers);
            let wake = std::task::Waker::from(std::sync::Arc::new(WorkerWake {
                id,
                send: send.clone(),
            }));
            Ok((
                lua.create_any_userdata(wake)?,
                lua.create_function(move |lua, ()| {
                    lua.app_data_mut::<Workers>().unwrap().callbacks.remove(&id);
                    Ok(())
                })?,
            ))
        })?,
    )?;
    Ok(receive)
}

impl Runtime {
    #[cfg(test)]
    pub(crate) fn wait_worker(&mut self) -> naive_client::Msg {
        naive_client::Msg::Worker(self.workers.blocking_recv().unwrap())
    }

    pub async fn worker_ready(&mut self) -> naive_client::Msg {
        loop {
            let id = self
                .workers
                .recv()
                .await
                .expect("Lua owns the worker sender");
            if self
                .lua
                .app_data_ref::<Workers>()
                .unwrap()
                .callbacks
                .contains_key(&id)
            {
                return naive_client::Msg::Worker(id);
            }
        }
    }

    pub(super) fn take_worker(&self, id: u64) -> Option<Function> {
        self.lua
            .app_data_mut::<Workers>()
            .unwrap()
            .callbacks
            .remove(&id)
    }

    #[cfg(test)]
    pub(crate) fn expire_next_timer(&self) {
        if let Some(timer) = self.lua.app_data_mut::<Vec<Timer>>().unwrap().last_mut() {
            timer.due = timer.due.min(Instant::now());
        }
    }

    pub fn next_timer(&self) -> Option<Instant> {
        if !self.effects.is_empty() || self.submissions.iter().any(submission::Pending::ready) {
            return Some(Instant::now());
        }
        let timers = self.lua.app_data_ref::<Vec<Timer>>().unwrap();
        let waits = self.waits.iter().map(|wait| wait.due);
        timers.last().map(|t| t.due).into_iter().chain(waits).min()
    }

    pub(crate) fn workers_pending(&self) -> bool {
        !self
            .lua
            .app_data_ref::<Workers>()
            .unwrap()
            .callbacks
            .is_empty()
    }

    pub fn keep_alive(&self) -> bool {
        if self.workers_pending() {
            return true;
        }
        self.lua
            .app_data_ref::<Vec<Timer>>()
            .unwrap()
            .iter()
            .any(|t| t.keep_alive)
    }

    /// Processes to start or stop after an update.
    pub fn process_requests(&mut self) -> Vec<ProcessRequest> {
        std::mem::take(&mut self.requested)
    }

    /// Sockets to open, use or close after an update.
    pub fn net_requests(&mut self) -> Vec<NetRequest> {
        std::mem::take(&mut self.sockets)
    }

    /// Text that an action wants in the user's clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    /// Terminal scrollbacks requested by Lua actions for the frontend to apply.
    pub fn take_terminal_scrolls(
        &mut self,
    ) -> Vec<(naive_client::PanelId, naive_client::TerminalScroll)> {
        std::mem::take(&mut self.terminal_scrolls)
    }
    /// Lua keeps the handlers of each socket and decides which one runs.
    pub(super) fn net(&mut self, app: &mut App, id: u64, event: NetEvent) -> mlua::Result<()> {
        let mut peer = None;
        let (kind, value) = match event {
            NetEvent::Opened(address) => {
                let table = self.lua.create_table()?;
                match address {
                    NetAddress::Inet(host, port) => {
                        table.set("host", host)?;
                        table.set("port", port)?;
                    }
                    NetAddress::Unix(path) => table.set("path", path)?,
                }
                ("open", Value::Table(table))
            }
            NetEvent::Accepted(child) => ("accept", child.into_lua(&self.lua)?),
            NetEvent::Data(data) => ("data", Value::String(self.lua.create_string(data)?)),
            NetEvent::Datagram(data, host, port) => {
                let from = self.lua.create_table()?;
                from.set("host", host)?;
                from.set("port", port)?;
                peer = Some(from);
                ("message", Value::String(self.lua.create_string(data)?))
            }
            NetEvent::Failed(reason) => ("error", reason.into_lua(&self.lua)?),
            NetEvent::Ended => ("end", Value::Nil),
            NetEvent::Head(head) => ("head", Value::Table(self.response(Some(head))?)),
            NetEvent::Done(result) => {
                let table = self.response(result.head)?;
                table.set("body", self.lua.create_string(result.body)?)?;
                table.set("error", result.error)?;
                ("done", Value::Table(table))
            }
            NetEvent::Closed(reason) => ("close", reason.into_lua(&self.lua)?),
        };
        let hook = self.hooks.get::<Function>("net")?;
        self.call(app, hook, (id, kind, value, peer))
    }

    fn response(&self, head: Option<HttpHead>) -> mlua::Result<Table> {
        let table = self.lua.create_table()?;
        let headers = self.lua.create_table()?;
        if let Some(head) = head {
            table.set("status", head.status)?;
            table.set("url", head.url)?;
            for (name, value) in head.headers {
                headers.set(name, self.lua.create_string(value)?)?;
            }
        }
        table.set("headers", headers)?;
        Ok(table)
    }

    pub(super) fn process(
        &mut self,
        app: &mut App,
        id: u64,
        event: ProcessEvent,
    ) -> mlua::Result<()> {
        match event {
            ProcessEvent::Output(stream, lines) => {
                let callback = self.processes.get(&id).and_then(|c| match stream {
                    Stream::Stdout => c.stdout.clone(),
                    Stream::Stderr => c.stderr.clone(),
                });
                match callback {
                    Some(callback) => self.call(app, callback, lines),
                    None => Ok(()),
                }
            }
            ProcessEvent::Data(data) => {
                match self.processes.get(&id).and_then(|c| c.stdout.clone()) {
                    Some(callback) => {
                        let data = self.lua.create_string(data)?;
                        self.call(app, callback, data)
                    }
                    None => Ok(()),
                }
            }
            ProcessEvent::Exited(result) => {
                let Some(ProcessCallbacks {
                    exit: Some(callback),
                    binary,
                    ..
                }) = self.processes.remove(&id)
                else {
                    return Ok(());
                };
                let exit = self.lua.create_table()?;
                exit.set("code", result.code)?;
                exit.set("signal", result.signal)?;
                if binary {
                    exit.set("stdout", self.lua.create_string(&result.stdout)?)?;
                } else {
                    exit.set("stdout", String::from_utf8_lossy(&result.stdout).as_ref())?;
                }
                exit.set("stderr", result.stderr)?;
                exit.set("error", result.error)?;
                self.call(app, callback, exit)
            }
        }
    }
}

pub(super) fn parse_process(spec: &Table) -> mlua::Result<(ProcessRequest, ProcessCallbacks)> {
    let id = spec.get("id")?;
    if spec.contains_key("kill")? {
        return Ok((ProcessRequest::Kill(id), ProcessCallbacks::default()));
    }
    if let Some(text) = spec.get::<Option<mlua::LuaString>>("write")? {
        let data = text.as_bytes().to_vec();
        return Ok((ProcessRequest::Write(id, data), ProcessCallbacks::default()));
    }
    if spec.contains_key("close_stdin")? {
        return Ok((ProcessRequest::CloseStdin(id), ProcessCallbacks::default()));
    }
    let callbacks = ProcessCallbacks {
        binary: spec.get("binary")?,
        stdout: spec.get("on_stdout")?,
        stderr: spec.get("on_stderr")?,
        exit: spec.get("on_exit")?,
    };
    let env = spec.get::<Option<BTreeMap<String, String>>>("env")?;
    let process = ProcessSpec {
        argv: spec.get("command")?,
        cwd: spec.get("cwd")?,
        env: env.unwrap_or_default().into_iter().collect(),
        stdin: match spec.get::<Value>("stdin")? {
            Value::Nil => spec
                .get::<Option<PathBuf>>("stdin_path")?
                .map(ProcessInput::File),
            Value::Boolean(true) => Some(ProcessInput::Pipe),
            Value::String(text) => Some(ProcessInput::Text(text.to_str()?.to_owned())),
            _ => return Err(mlua::Error::runtime("expected stdin to be text or true")),
        },
        timeout: spec
            .get::<Option<u64>>("timeout")?
            .map(Duration::from_millis),
        stream_stdout: callbacks.stdout.is_some(),
        stream_stderr: callbacks.stderr.is_some(),
        binary: callbacks.binary,
        foreground: spec.get("foreground")?,
        service: spec.get("service")?,
    };
    Ok((ProcessRequest::Start(id, process), callbacks))
}

pub(super) fn parse_net(spec: &Table) -> mlua::Result<NetRequest> {
    let id = spec.get("id")?;
    let action = spec.get::<String>("action")?;
    Ok(match action.as_str() {
        "read" => NetRequest::Read(id),
        "close" => NetRequest::Close(id),
        "http" => {
            let bytes = |text: mlua::LuaString| text.as_bytes().to_vec();
            let headers = spec.get::<BTreeMap<String, mlua::LuaString>>("headers")?;
            NetRequest::Http(
                id,
                HttpSpec {
                    method: spec.get("method")?,
                    url: spec.get("url")?,
                    headers: headers.into_iter().map(|(k, v)| (k, bytes(v))).collect(),
                    body: spec.get::<Option<mlua::LuaString>>("body")?.map(bytes),
                    timeout: Duration::from_millis(spec.get("timeout")?),
                    redirect: spec.get("redirect")?,
                    stream: spec.get("stream")?,
                    max_bytes: spec.get("max_bytes")?,
                    keep_alive: spec.get("keep_alive")?,
                },
            )
        }
        "write" => {
            let data = spec.get::<mlua::LuaString>("data")?;
            NetRequest::Write(id, data.as_bytes().to_vec())
        }
        "send" => {
            let data = spec.get::<mlua::LuaString>("data")?;
            let peer = (spec.get("host")?, spec.get("port")?);
            NetRequest::Send(id, peer, data.as_bytes().to_vec())
        }
        "udp" => NetRequest::Bind(
            id,
            UdpSpec {
                host: spec.get("host")?,
                port: spec.get("port")?,
                broadcast: spec.get("broadcast")?,
                keep_alive: spec.get("keep_alive")?,
            },
        ),
        _ => {
            let address = match spec.get::<Option<PathBuf>>("path")? {
                Some(path) => NetAddress::Unix(path),
                None => NetAddress::Inet(spec.get("host")?, spec.get("port")?),
            };
            let spec = NetSpec {
                address,
                timeout: Duration::from_millis(spec.get("timeout")?),
                tls: spec.get("tls")?,
                keep_alive: spec.get("keep_alive")?,
            };
            if action == "listen" {
                NetRequest::Listen(id, spec)
            } else {
                NetRequest::Connect(id, spec)
            }
        }
    })
}
