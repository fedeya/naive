//! Convert scoped Lua callbacks to typed events. Adapters never construct a
//! local session ID or select a destination for another run's messages.
use std::collections::{BTreeMap, HashMap};

use mlua::{
    AnyUserData, Function, Lua, LuaSerdeExt, Result, Table, UserData, UserDataFields,
    UserDataMethods,
};
use naive_core::{
    Action, AgentEvent, Capabilities, Change, ContextWindow, ConversationRef, HistoricalTurn,
    ItemInfo, ItemSnapshot, ItemStatus, OptionChoice, OptionSpec, Outcome, Request, RequestAction,
    RunId, Settings,
};
use serde_json::Value;

use crate::{Provider, process};

#[derive(Debug, PartialEq, Eq)]
pub enum TimerRequest {
    Schedule(u64, std::time::Duration),
    Cancel(u64),
}

#[derive(Debug)]
pub enum Output {
    Send(Value),
    Process(process::Request),
    Timer(TimerRequest),
    Event(AgentEvent),
    Options(Vec<OptionSpec>),
    Signal(Value),
}

#[derive(Default)]
struct Queue {
    ready: bool,
    output: Vec<Output>,
    joined: Vec<(RunId, AnyUserData)>,
}

/// Lua callbacks of each running process.
#[derive(Default)]
struct Callbacks {
    serial: u64,
    live: HashMap<u64, (Function, Function)>,
}

/// Lua callbacks of each pending timer.
#[derive(Default)]
struct Timers {
    serial: u64,
    live: HashMap<u64, Function>,
}

struct Process(u64);

impl UserData for Process {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("send", |lua, process, message: Table| {
            let message = lua.from_value(mlua::Value::Table(message))?;
            push(
                lua,
                Output::Process(process::Request::Send(process.0, message)),
            );
            Ok(())
        });
        methods.add_method("close", |lua, process, ()| {
            push(lua, Output::Process(process::Request::Close(process.0)));
            Ok(())
        });
        methods.add_method("close_after", |lua, process, ms: u64| {
            push(
                lua,
                Output::Process(process::Request::CloseAfter(
                    process.0,
                    std::time::Duration::from_millis(ms),
                )),
            );
            Ok(())
        });
        methods.add_method("kill", |lua, process, ()| {
            push(lua, Output::Process(process::Request::Kill(process.0)));
            Ok(())
        });
    }
}

fn system(lua: &Lua, (argv, opts): (Vec<String>, Option<Table>)) -> Result<Table> {
    let opts = match opts {
        Some(opts) => opts,
        None => lua.create_table()?,
    };
    let timeout = opts.get::<Option<u64>>("timeout")?.unwrap_or(1000);
    let result = lua.create_table()?;
    match naive_process::capture(
        argv,
        opts.get("stdin_path")?,
        std::time::Duration::from_millis(timeout),
    ) {
        Ok(output) => {
            result.set("code", output.status.code())?;
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                result.set("signal", output.status.signal())?;
            }
            result.set("stdout", lua.create_string(output.stdout)?)?;
            result.set("stderr", lua.create_string(output.stderr)?)?;
        }
        Err(error) => {
            result.set("error", error.to_string())?;
            result.set("stdout", "")?;
            result.set("stderr", "")?;
        }
    }
    Ok(result)
}

fn spawn(lua: &Lua, (argv, options): (Vec<String>, Table)) -> Result<Process> {
    if argv.first().is_none_or(|program| program.is_empty()) {
        return Err(mlua::Error::runtime("Expected a program and its arguments"));
    }
    let (callback, plain_text) = match (options.get("on_message")?, options.get("on_line")?) {
        (Some(message), None) => (message, false),
        (None, Some(line)) => (line, true),
        _ => return Err(mlua::Error::runtime("Provide either on_message or on_line")),
    };
    let callbacks = (callback, options.get("on_exit")?);
    let spec = process::Spec {
        argv,
        plain_text,
        cwd: options.get("cwd")?,
        env: options.get::<Option<_>>("env")?.unwrap_or_default(),
    };
    let id = {
        let mut processes = lua.app_data_mut::<Callbacks>().unwrap();
        processes.serial += 1;
        let id = processes.serial;
        processes.live.insert(id, callbacks);
        id
    };
    push(lua, Output::Process(process::Request::Start(id, spec)));
    Ok(Process(id))
}

fn after(lua: &Lua, (ms, callback): (u64, Function)) -> Result<Function> {
    let delay = std::time::Duration::from_millis(ms);
    if std::time::Instant::now().checked_add(delay).is_none() {
        return Err(mlua::Error::runtime("Timer delay out of range"));
    }
    let id = {
        let mut timers = lua.app_data_mut::<Timers>().unwrap();
        timers.serial += 1;
        let id = timers.serial;
        timers.live.insert(id, callback);
        id
    };
    push(lua, Output::Timer(TimerRequest::Schedule(id, delay)));
    lua.create_function(move |lua, ()| {
        let removed = lua
            .app_data_mut::<Timers>()
            .and_then(|mut timers| timers.live.remove(&id))
            .is_some();
        if removed {
            push(lua, Output::Timer(TimerRequest::Cancel(id)));
        }
        Ok(())
    })
}

fn push(lua: &Lua, output: Output) {
    lua.app_data_mut::<Queue>().unwrap().output.push(output);
}

fn outcome(status: String, error: Option<String>) -> Result<Outcome> {
    match status.as_str() {
        "completed" => Ok(Outcome::Completed),
        "interrupted" => Ok(Outcome::Interrupted),
        "failed" => Ok(Outcome::Failed(
            error.unwrap_or_else(|| "Turn failed".into()),
        )),
        _ => Err(mlua::Error::runtime("Invalid turn status")),
    }
}

struct Run {
    directory: std::path::PathBuf,
    id: RunId,
    provider: String,
    expected: Option<String>,
    title_seed: Option<String>,
    from_draft: bool,
    respond: bool,
    requests: HashMap<String, Vec<String>>,
}

fn required(table: &Table, field: &str) -> Result<String> {
    let mlua::Value::String(value) = table.get(field)? else {
        return Err(mlua::Error::runtime(format!(
            "Expected a string field · {field}"
        )));
    };
    let value = value.to_str()?.to_owned();
    if value.trim().is_empty() {
        return Err(mlua::Error::runtime(format!("Empty field · {field}")));
    }
    Ok(value)
}

fn snapshot(lua: &Lua, spec: Table) -> Result<ItemSnapshot> {
    let status = match required(&spec, "status")?.as_str() {
        "running" => ItemStatus::Running,
        "completed" => ItemStatus::Completed,
        "failed" => ItemStatus::Failed,
        "declined" => ItemStatus::Declined,
        "interrupted" => ItemStatus::Interrupted,
        _ => return Err(mlua::Error::runtime("Invalid item status")),
    };
    let kind = required(&spec, "kind")?;
    let title = if matches!(kind.as_str(), "message" | "prompt") {
        String::new()
    } else {
        required(&spec, "title")?
    };
    Ok(ItemSnapshot {
        id: required(&spec, "id")?,
        info: ItemInfo {
            kind,
            status,
            title,
            data: lua.from_value(spec.get("data")?)?,
        },
        text: spec.get("text")?,
    })
}

fn options(specs: Table) -> Result<Vec<OptionSpec>> {
    let mut ids = Vec::new();
    specs
        .sequence_values::<Table>()
        .map(|spec| {
            let spec = spec?;
            let id = required(&spec, "id")?;
            if ids.contains(&id) {
                return Err(mlua::Error::runtime(format!("Duplicate option · {id}")));
            }
            ids.push(id.clone());
            let choices = spec
                .get::<Table>("choices")?
                .sequence_values::<Table>()
                .map(|choice| {
                    let choice = choice?;
                    let id = required(&choice, "id")?;
                    let nested = choice.get::<Option<Table>>("options")?;
                    Ok(OptionChoice {
                        label: choice.get::<Option<_>>("label")?.unwrap_or(id.clone()),
                        detail: choice.get::<Option<_>>("detail")?.unwrap_or_default(),
                        options: nested.map(options).transpose()?.unwrap_or_default(),
                        id,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            if choices.is_empty() {
                return Err(mlua::Error::runtime(format!(
                    "Option has no choices · {id}"
                )));
            }
            Ok(OptionSpec {
                strict: spec.get("strict")?,
                name: required(&spec, "name")?,
                default: spec
                    .get::<Option<_>>("default")?
                    .unwrap_or_else(|| choices[0].id.clone()),
                choices,
                id,
            })
        })
        .collect()
}

impl Run {
    fn request(&mut self, lua: &Lua, request: Request) -> Result<()> {
        if !self.respond {
            return Err(mlua::Error::runtime("Requests need a response handler"));
        }
        if self.requests.contains_key(&request.id) {
            return Ok(());
        }
        self.requests.insert(
            request.id.clone(),
            request.actions.iter().map(|a| a.id.clone()).collect(),
        );
        self.emit(lua, Change::Requested(request))
    }

    fn emit(&self, lua: &Lua, change: Change) -> Result<()> {
        push(lua, Output::Event(AgentEvent::turn(self.id, change)));
        Ok(())
    }
}

impl UserData for Run {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("session", |_, run| Ok(run.id.session.index()));
        fields.add_field_method_get("from_draft", |_, run| Ok(run.from_draft));
        fields.add_field_method_get("wants_title", |_, run| Ok(run.title_seed.is_some()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("progress", |lua, run, key: String| {
            if key.trim().is_empty() {
                return Err(mlua::Error::runtime("Expected a progress key"));
            }
            run.emit(lua, Change::Progress(key))
        });
        methods.add_method("activity", |lua, run, key: Option<String>| {
            if key.as_ref().is_some_and(|key| key.trim().is_empty()) {
                return Err(mlua::Error::runtime("Expected an activity key"));
            }
            run.emit(lua, Change::Activity(key))
        });
        methods.add_method_mut(
            "started",
            |lua, run, (native_id, native_turn_id): (String, Option<String>)| {
                if native_id.is_empty() || run.expected.as_ref().is_some_and(|id| id != &native_id)
                {
                    return Err(mlua::Error::runtime(
                        "Backend returned a different conversation",
                    ));
                }
                run.expected = Some(native_id.clone());
                push(
                    lua,
                    Output::Event(AgentEvent::Turn {
                        run: run.id,
                        native_turn_id,
                        joined_uuid: None,
                        duration_ms: None,
                        change: Change::Started(ConversationRef {
                            provider: run.provider.clone(),
                            native_id,
                        }),
                    }),
                );
                Ok(())
            },
        );
        methods.add_method_mut("title", |lua, run, text: String| {
            if let Some(native_id) = &run.expected
                && let Some(title) = naive_core::valid_title(&text)
                && let Some(seed) = run.title_seed.take()
            {
                push(
                    lua,
                    Output::Event(AgentEvent::Title {
                        session: run.id.session,
                        conversation: ConversationRef {
                            provider: run.provider.clone(),
                            native_id: native_id.clone(),
                        },
                        seed,
                        title,
                    }),
                );
            }
            Ok(())
        });
        methods.add_method("item", |lua, run, spec: Table| {
            run.emit(lua, Change::Item(snapshot(lua, spec)?))
        });
        methods.add_method("delta", |lua, run, (item, text)| {
            run.emit(lua, Change::Delta { item, text })
        });
        methods.add_method("final", |lua, run, (item, text): (String, String)| {
            if let Some(data) = message_data(lua, &text, run.directory.to_str(), false) {
                let mut info = ItemInfo::message(ItemStatus::Completed);
                info.data = data.into();
                return run.emit(
                    lua,
                    Change::Item(ItemSnapshot {
                        id: item,
                        info,
                        text: Some(text),
                    }),
                );
            }
            run.emit(lua, Change::Final { item, text })
        });
        methods.add_method("notice", |lua, run, message| {
            run.emit(lua, Change::Notice(message))
        });
        methods.add_method_mut("request", |lua, run, spec: Table| {
            let mut actions = Vec::<RequestAction>::new();
            let offered = spec.get::<Table>("actions")?;
            for entry in offered.sequence_values::<Table>() {
                let entry = entry?;
                let id = required(&entry, "id")?;
                if actions.iter().any(|a| a.id == id) {
                    return Err(mlua::Error::runtime("Duplicate request action"));
                }
                actions.push(RequestAction {
                    id,
                    detail: entry.get("detail")?,
                    label: required(&entry, "label")?,
                });
            }
            if offered.pairs::<mlua::Value, mlua::Value>().count() != actions.len() {
                return Err(mlua::Error::runtime("Expected an array of request actions"));
            }
            if actions.is_empty() {
                return Err(mlua::Error::runtime("A request needs at least one action"));
            }
            run.request(
                lua,
                Request {
                    data: lua.from_value(spec.get("data")?)?,
                    id: required(&spec, "id")?,
                    kind: required(&spec, "kind")?,
                    title: required(&spec, "title")?,
                    description: spec
                        .get::<Option<String>>("description")?
                        .unwrap_or_default(),
                    actions,
                    responding: false,
                },
            )
        });
        methods.add_method_mut("resolved", |lua, run, id: String| {
            if let Some(actions) = run.requests.get_mut(&id) {
                actions.clear();
                run.emit(lua, Change::Resolved(id))?;
            }
            Ok(())
        });
        methods.add_method("background", |lua, run, count: usize| {
            let run = run.id;
            push(lua, Output::Event(AgentEvent::Background { run, count }));
            Ok(())
        });
        methods.add_method("signal", |lua, run, data: Table| {
            let data = lua.from_value(mlua::Value::Table(data))?;
            push(lua, Output::Event(AgentEvent::Signal { run: run.id, data }));
            Ok(())
        });
        methods.add_method("directory", |lua, run, path: String| {
            if !std::path::Path::new(&path).is_absolute() {
                return Err(mlua::Error::runtime("Expected an absolute directory"));
            }
            let run = run.id;
            push(lua, Output::Event(AgentEvent::Directory { run, path }));
            Ok(())
        });
        methods.add_method("context", |lua, run, (used, limit): (u64, u64)| {
            if limit == 0 {
                return Err(mlua::Error::runtime("Expected a context limit above zero"));
            }
            let (run, context) = (run.id, ContextWindow { used, limit });
            push(lua, Output::Event(AgentEvent::Context { run, context }));
            Ok(())
        });
        methods.add_method("options", |lua, run, values: Table| {
            let mut options = Settings::new();
            for pair in values.pairs::<String, String>() {
                let (key, value) = pair?;
                if key.trim().is_empty() || value.trim().is_empty() {
                    return Err(mlua::Error::runtime(
                        "Expected nonempty option keys and values",
                    ));
                }
                options.insert(key, value);
            }
            if !options.is_empty() {
                push(
                    lua,
                    Output::Event(AgentEvent::Options {
                        run: run.id,
                        options,
                    }),
                );
            }
            Ok(())
        });
        methods.add_method("finish", |lua, run, (status, error, duration)| {
            let duration_ms = match duration {
                mlua::Value::Integer(ms) => u64::try_from(ms).ok(),
                _ => None,
            };
            push(
                lua,
                Output::Event(AgentEvent::Turn {
                    run: run.id,
                    change: Change::Finished(outcome(status, error)?),
                    joined_uuid: None,
                    native_turn_id: None,
                    duration_ms,
                }),
            );
            Ok(())
        });
    }
}

pub fn message_data(lua: &Lua, text: &str, cwd: Option<&str>, restored: bool) -> Option<Value> {
    let api = lua.globals().get::<Table>("naive").ok()?;
    let render = api.get::<Function>("message_data").ok()?;
    let data = render.call::<Option<Table>>((text, cwd, restored)).ok()??;
    lua.from_value(mlua::Value::Table(data)).ok()
}

type HistoryReply = (
    Option<Table>,
    Option<String>,
    Option<String>,
    Option<Function>,
    Option<String>,
    Option<String>,
);

fn history(lua: &Lua, turns: Table, cwd: Option<&str>) -> Result<Vec<HistoricalTurn>> {
    turns
        .sequence_values::<Table>()
        .map(|turn| {
            let turn = turn?;
            let mut items: Vec<ItemSnapshot> = turn
                .get::<Table>("items")?
                .sequence_values::<Table>()
                .map(|item| snapshot(lua, item?))
                .collect::<Result<_>>()?;
            for item in &mut items {
                if item.info.kind == "message"
                    && item.info.data.is_null()
                    && let Some(text) = &item.text
                    && let Some(data) = message_data(lua, text, cwd, true)
                {
                    item.info.data = data.into();
                }
            }
            Ok(HistoricalTurn {
                provider_change: None,
                native_turn_id: turn.get("native_turn_id")?,
                duration_ms: turn.get("duration_ms")?,
                prompt: turn.get("prompt")?,
                items,
                outcome: outcome(turn.get("status")?, turn.get("error")?)?,
            })
        })
        .collect()
}

/// Drive a Lua backend synchronously for headless clients or adapter tests.
/// No transport is attached, so process requests and outgoing RPCs are errors.
/// Timers scheduled with `naive.after` advance with [`Self::advance`].
pub struct InMemory {
    protocol: Protocol,
    clock_ms: u64,
    timers: BTreeMap<(u64, u64), ()>,
    timer_deadlines: HashMap<u64, u64>,
}

impl InMemory {
    fn from_protocol(protocol: Protocol) -> Self {
        Self {
            protocol,
            clock_ms: 0,
            timers: BTreeMap::new(),
            timer_deadlines: HashMap::new(),
        }
    }

    pub fn new(lua: Lua, name: String, module: String) -> Result<Self> {
        let path = lua.globals().get::<Table>("package")?.get("path")?;
        let provider = Provider {
            name,
            module,
            path,
            dirs: naive_lua::runtimepath::dirs(&lua),
            flags: Default::default(),
        };
        let mut backend = Protocol::connect(&provider, provider.load_in(lua)?)?;
        if backend.command.is_some() || !backend.ready() {
            return Err(mlua::Error::runtime(
                "Expected a synchronous Lua backend without I/O",
            ));
        }
        let initial = backend.drain();
        let mut memory = Self::from_protocol(backend);
        for item in initial {
            match item {
                Output::Timer(request) => memory.apply_timer(request),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Expected a synchronous Lua backend without I/O",
                    ));
                }
            }
        }
        Ok(memory)
    }

    /// A separate, bundled reader for explicitly selected local records. Never
    /// use the preview plugin search path or start a provider for this import.
    pub fn offline(threads: &std::collections::BTreeMap<String, String>) -> Result<Self> {
        let provider = Provider {
            name: "offline".into(),
            module: "naive.backends.offline".into(),
            path: String::new(),
            dirs: vec![],
            flags: Default::default(),
        };
        let (lua, module) = provider.load()?;
        let api = lua.globals().get::<Table>("naive")?;
        api.set("system", lua.create_function(system)?)?;
        api.set("threads", lua.to_value(threads)?)?;
        Ok(Self::from_protocol(Protocol::connect(
            &provider,
            (lua, module),
        )?))
    }

    pub fn capabilities(&self) -> Capabilities {
        self.protocol.capabilities
    }

    pub fn options(&mut self) -> Result<Vec<Vec<OptionSpec>>> {
        let mut published = Vec::new();
        for item in self.protocol.describe()? {
            match item {
                Output::Options(specs) => published.push(specs),
                Output::Signal(_) => {}
                Output::Timer(request) => self.apply_timer(request),
                _ => {
                    return Err(mlua::Error::runtime(
                        "In-memory options may only publish option specs",
                    ));
                }
            }
        }
        Ok(published)
    }

    pub fn command(&mut self, provider: &str, action: Action) -> Result<Vec<AgentEvent>> {
        self.protocol.provider = provider.to_owned();
        let output = self.protocol.command(action)?;
        self.collect(output)
    }

    pub fn receive(&mut self, message: Value) -> Result<Vec<AgentEvent>> {
        let output = self.protocol.receive(message)?;
        self.collect(output)
    }

    pub fn pending_timers(&self) -> usize {
        self.timers.len()
    }

    pub fn advance(&mut self, duration: std::time::Duration) -> Result<Vec<AgentEvent>> {
        let delta = duration.as_millis().min(u64::MAX as u128) as u64;
        let target = self.clock_ms.saturating_add(delta);
        let mut events = Vec::new();
        while self
            .timers
            .first_key_value()
            .is_some_and(|(&(when, _), _)| when <= target)
        {
            let ((when, id), _) = self.timers.pop_first().unwrap();
            self.timer_deadlines.remove(&id);
            self.clock_ms = when;
            let output = self.protocol.fire_timer(id)?;
            events.extend(self.collect(output)?);
        }
        self.clock_ms = target;
        Ok(events)
    }

    fn apply_timer(&mut self, request: TimerRequest) {
        match request {
            TimerRequest::Schedule(id, delay) => {
                let delta = delay.as_millis().min(u64::MAX as u128) as u64;
                let when = self.clock_ms.saturating_add(delta);
                self.timers.insert((when, id), ());
                self.timer_deadlines.insert(id, when);
            }
            TimerRequest::Cancel(id) => {
                if let Some(when) = self.timer_deadlines.remove(&id) {
                    self.timers.remove(&(when, id));
                }
            }
        }
    }

    fn collect(&mut self, output: Vec<Output>) -> Result<Vec<AgentEvent>> {
        let mut events = Vec::new();
        for item in output {
            match item {
                Output::Event(event) => events.push(event),
                Output::Timer(request) => self.apply_timer(request),
                _ => {
                    return Err(mlua::Error::runtime(
                        "In-memory backends may only emit agent events",
                    ));
                }
            }
        }
        Ok(events)
    }
}

pub struct Protocol {
    lua: Lua,
    provider: String,
    api: Table,
    receive: Function,
    runs: HashMap<RunId, AnyUserData>,
    pub command: Option<Vec<String>>,
    pub capabilities: Capabilities,
}

impl Protocol {
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    pub fn has_runs(&self) -> bool {
        !self.runs.is_empty()
    }

    pub fn tracked(provider: &Provider, sources: naive_lua::runtimepath::Sources) -> Result<Self> {
        let lua = Lua::new();
        lua.set_app_data(sources);
        let (lua, module) = provider.load_in(lua)?;
        let api = lua.globals().get::<Table>("naive")?;
        api.set("system", lua.create_function(system)?)?;
        Self::connect(provider, (lua, module))
    }

    fn connect(provider: &Provider, (lua, module): (Lua, Table)) -> Result<Self> {
        lua.set_app_data(Queue::default());
        lua.set_app_data(Callbacks::default());
        lua.set_app_data(Timers::default());
        let naive = lua.globals().get::<Table>("naive")?;
        naive.set("spawn", lua.create_function(spawn)?)?;
        naive.set("after", lua.create_function(after)?)?;
        naive.set(
            "signal",
            lua.create_function(|lua, data: Table| {
                let data = lua.from_value(mlua::Value::Table(data))?;
                push(lua, Output::Signal(data));
                Ok(())
            })?,
        )?;
        let send = lua.create_function(|lua, message: Table| {
            push(
                lua,
                Output::Send(lua.from_value(mlua::Value::Table(message))?),
            );
            Ok(())
        })?;
        let (rpc, receive): (Table, Function) = lua
            .globals()
            .get::<Function>("require")?
            .call::<Function>("naive.rpc")?
            .call(send)?;
        let command = module.get("command")?;
        let api = module
            .get::<Function>("connect")?
            .call::<Table>((rpc, provider.flags.clone()))?;
        api.get::<Function>("submit")?;
        let declared = module.get::<Option<Table>>("capabilities")?;
        let check = |name: &str| {
            let enabled = match &declared {
                Some(c) => c.get::<bool>(name)?,
                None => false,
            };
            if enabled != api.get::<Option<Function>>(name)?.is_some() {
                return Err(mlua::Error::runtime(format!(
                    "Capability and handler disagree · {name}"
                )));
            }
            Ok(enabled)
        };
        let capabilities = Capabilities {
            history: check("history")?,
            interrupt: check("interrupt")?,
            steer: check("steer")?,
            respond: check("respond")?,
        };
        if let Some(initialize) = api.get::<Option<Function>>("initialize")? {
            let ready = lua.create_function(|lua, ()| {
                lua.app_data_mut::<Queue>().unwrap().ready = true;
                Ok(())
            })?;
            initialize.call::<()>(ready)?;
        } else {
            lua.app_data_mut::<Queue>().unwrap().ready = true;
        }
        Ok(Self {
            lua,
            provider: provider.name.clone(),
            api,
            receive,
            runs: HashMap::new(),
            command,
            capabilities,
        })
    }

    pub fn ready(&self) -> bool {
        self.lua.app_data_ref::<Queue>().unwrap().ready
    }

    /// Whether a process or timer of this backend can still make progress on its own.
    pub fn waiting(&self) -> bool {
        !self
            .lua
            .app_data_ref::<Callbacks>()
            .unwrap()
            .live
            .is_empty()
            || !self.lua.app_data_ref::<Timers>().unwrap().live.is_empty()
    }

    pub fn fire_timer(&mut self, id: u64) -> Result<Vec<Output>> {
        let callback = self
            .lua
            .app_data_mut::<Timers>()
            .and_then(|mut timers| timers.live.remove(&id));
        let Some(callback) = callback else {
            return Ok(vec![]);
        };
        callback.call::<()>(())?;
        Ok(self.drain())
    }

    pub fn process(&mut self, id: u64, event: process::Event) -> Result<Vec<Output>> {
        let callbacks = |lua: &Lua| lua.app_data_ref::<Callbacks>()?.live.get(&id).cloned();
        let Some((on_message, on_exit)) = callbacks(&self.lua) else {
            return Ok(vec![]);
        };
        match event {
            process::Event::Message(message) => {
                on_message.call::<()>(self.lua.to_value(&message)?)?;
            }
            process::Event::Exited(exit) => {
                self.lua
                    .app_data_mut::<Callbacks>()
                    .unwrap()
                    .live
                    .remove(&id);
                let result = self.lua.create_table()?;
                result.set("code", exit.code)?;
                result.set("stderr", exit.stderr)?;
                result.set("error", exit.error)?;
                on_exit.call::<()>(result)?;
            }
        }
        Ok(self.drain())
    }

    pub fn drain(&mut self) -> Vec<Output> {
        let mut queue = self.lua.app_data_mut::<Queue>().unwrap();
        self.runs.extend(queue.joined.drain(..));
        let output = std::mem::take(&mut queue.output);
        drop(queue);
        for item in &output {
            if let Output::Event(AgentEvent::Turn {
                run,
                change: Change::Finished(_),
                ..
            }) = item
            {
                self.runs.remove(run);
            }
        }
        output
    }

    pub fn receive(&mut self, message: Value) -> Result<Vec<Output>> {
        self.receive.call::<()>(self.lua.to_value(&message)?)?;
        Ok(self.drain())
    }

    /// Ask for the session options once the connection is ready. The backend can
    /// publish them later, and again whenever they change.
    pub fn describe(&mut self) -> Result<Vec<Output>> {
        if let Some(describe) = self.api.get::<Option<Function>>("options")? {
            let publish = self.lua.create_function(|lua, specs: Table| {
                push(lua, Output::Options(options(specs)?));
                Ok(())
            })?;
            describe.call::<()>(publish)?;
        }
        Ok(self.drain())
    }

    pub fn retire(&mut self) -> Result<Vec<Output>> {
        if let Some(retire) = self.api.get::<Option<Function>>("retire")? {
            retire.call::<()>(())?;
        }
        Ok(self.drain())
    }

    pub fn command(&mut self, action: Action) -> Result<Vec<Output>> {
        match action {
            Action::Submit(s) => {
                let native_id = s.conversation.map(|r| r.native_id);
                let handle = self.lua.create_userdata(Run {
                    directory: s.directory.clone(),
                    id: s.run,
                    provider: self.provider.clone(),
                    expected: native_id.clone(),
                    title_seed: s.title_seed,
                    from_draft: s.from_draft,
                    requests: HashMap::new(),
                    respond: self.capabilities.respond,
                })?;
                let Some(cwd) = s.directory.to_str() else {
                    return Ok(vec![Output::Event(AgentEvent::turn(
                        s.run,
                        Change::Finished(Outcome::Failed("Backend requires a UTF-8 path".into())),
                    ))]);
                };
                self.runs.insert(s.run, handle.clone());
                let integration = s
                    .integration
                    .map(|data| self.lua.to_value(&data))
                    .transpose()?;
                self.api.get::<Function>("submit")?.call::<()>((
                    handle,
                    s.text,
                    cwd,
                    native_id,
                    s.options,
                    integration,
                ))?;
            }
            Action::LoadHistory {
                follow,
                session,
                directory,
                conversation,
                cursor,
                limit,
            } => {
                let native_id = conversation.native_id.clone();
                let root = directory.clone();
                let respond = self.capabilities.respond;
                let done = self.lua.create_function(
                    move |lua, (turns, error, older, live, prompt, native_turn_id): HistoryReply| {
                        let result = match turns {
                            Some(turns) => Ok(history(lua, turns, root.to_str())?),
                            None => Err(error.unwrap_or_else(|| "History unavailable".into())),
                        };
                        let join = if let Some(live) = live {
                            if !follow {
                                return Err(mlua::Error::runtime("Unexpected live history"));
                            }
                            let index = result.as_ref().map_err(mlua::Error::runtime)?.len();
                            let id = RunId { session, index };
                            let handle = lua.create_userdata(Run {
                                id,
                                directory: root.clone(),
                                provider: conversation.provider.clone(),
                                expected: Some(conversation.native_id.clone()),
                                title_seed: None,
                                from_draft: false,
                                respond,
                                requests: HashMap::new(),
                            })?;
                            Some((id, handle, live))
                        } else {
                            None
                        };
                        push(
                            lua,
                            Output::Event(AgentEvent::History {
                                older,
                                session,
                                conversation: conversation.clone(),
                                result,
                            }),
                        );
                        if let Some((id, handle, live)) = join {
                            lua.app_data_mut::<Queue>()
                                .unwrap()
                                .joined
                                .push((id, handle.clone()));
                            push(
                                lua,
                                Output::Event(AgentEvent::Turn {
                                    run: id,
                                    native_turn_id,
                                    duration_ms: None,
                                    joined_uuid: Some(naive_core::Uuid::now_v7()),
                                    change: Change::Joined(conversation.clone(), prompt.unwrap_or_default()),
                                }),
                            );
                            live.call::<()>(handle)?;
                        }
                        Ok(())
                    },
                )?;
                if let Some(load) = self.api.get::<Option<Function>>("history")? {
                    load.call::<()>((native_id, done, cursor, limit, directory.to_str(), follow))?;
                } else {
                    done.call::<()>((mlua::Value::Nil, "Backend does not support history"))?;
                }
            }
            Action::Respond(response) => {
                let Some(handle) = self.runs.get(&response.run) else {
                    return Ok(vec![]);
                };
                {
                    let mut run = handle.borrow_mut::<Run>()?;
                    let Some(actions) = run.requests.get_mut(&response.request) else {
                        return Ok(vec![]);
                    };
                    if !actions.contains(&response.action) {
                        return Ok(vec![]);
                    }
                    actions.clear();
                }
                self.api.get::<Function>("respond")?.call::<()>((
                    handle.clone(),
                    response.request,
                    response.action,
                    response.text,
                ))?;
            }
            Action::Steer { run, text, .. } => {
                let Some(handle) = self.runs.get(&run) else {
                    return Ok(vec![]);
                };
                let mut pending = Some(run);
                let done = self
                    .lua
                    .create_function_mut(move |lua, error: Option<String>| {
                        let Some(run) = pending.take() else {
                            return Ok(());
                        };
                        let change = Change::Steered(error.map_or(Ok(()), Err));
                        push(lua, Output::Event(AgentEvent::turn(run, change)));
                        Ok(())
                    })?;
                if let Some(f) = self.api.get::<Option<Function>>("steer")? {
                    f.call::<()>((handle.clone(), text, done))?;
                } else {
                    done.call::<()>("Unsupported operation · steer")?;
                }
            }
            Action::Interrupt(run) => {
                let Some(handle) = self.runs.get(&run) else {
                    return Ok(vec![]);
                };
                if let Some(f) = self.api.get::<Option<Function>>("interrupt")? {
                    f.call::<()>(handle.clone())?;
                } else {
                    handle.borrow::<Run>()?.emit(
                        &self.lua,
                        Change::Notice("Unsupported operation · interrupt".into()),
                    )?;
                }
            }
        }
        Ok(self.drain())
    }
}
