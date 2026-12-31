//! Bridge isolated Lua clients to the same TUI, event router and runtime as
//! an attached terminal. A client owns its UI state and its backend VM.
use super::output;
use crate::config::Source;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use mlua::{Error, Lua, LuaSerdeExt, Result, Table, UserData, UserDataMethods};
use naive_backend::InMemory;
use naive_client::{
    App, Command, Effect, Foreground, HttpResult, InputBuffer, Msg, NetEvent, NetRequest,
    ProcessEvent, ProcessRequest, ProcessResult, ResourceId,
};
use naive_runtime::Runtime;
use naive_tui::{Input, Painter, Picture, TerminalCommand, Tui, View};
use ratatui::layout::Size;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

pub(super) struct Preview {
    app: App,
    runtime: Runtime,
    tui: Tui,
    terminal_tx: mpsc::UnboundedSender<TerminalCommand>,
    terminal_rx: mpsc::UnboundedReceiver<TerminalCommand>,
    input: mpsc::Sender<Input>,
    projects: Vec<PathBuf>,
    backend: InMemory,
    clipboard: mpsc::Receiver<String>,
    copied: Option<String>,
    painter: Painter,
    started: std::time::Instant,
    cell: Option<(u16, u16)>,
    size: Size,
    scratch: Option<tempfile::TempDir>,
    backend_time: Duration,
}

fn size(width: u16, height: u16) -> Result<Size> {
    if !(1..=500).contains(&width) || !(1..=200).contains(&height) {
        return Err(Error::runtime(
            "Expected dimensions between 1x1 and 500x200",
        ));
    }
    Ok(Size::new(width, height))
}

impl Preview {
    pub async fn new(
        source: Source,
        opts: Table,
        worker: Lua,
        recording: Option<super::Recording>,
    ) -> Result<Self> {
        let size = size(opts.get("width")?, opts.get("height")?)?;
        let config = source.load()?;
        let (input, rx) = mpsc::channel(1);
        let (copy, clipboard) = mpsc::channel(8);
        let mut tui = Tui::new(rx);
        tui.appearance = config.appearance;
        let (mut app, first, backend) = if let Some(recording) = &recording {
            let mut sessions = naive_store::read_sessions(&recording.root)
                .await
                .map_err(Error::external)?;
            let index = sessions
                .iter()
                .position(|s| s.uuid == recording.uuid && !s.deleted)
                .ok_or_else(|| Error::runtime("Unknown local session UUID"))?;
            for session in &mut sessions {
                if session.uuid != recording.uuid {
                    session.draft.clear();
                }
            }
            let selected = &sessions[index];
            let current = selected
                .conversation
                .as_ref()
                .ok_or_else(|| Error::runtime("Session has no saved conversation"))?;
            let threads = selected
                .previous_conversations
                .iter()
                .map(|s| &s.conversation)
                .chain([current])
                .map(|c| (c.native_id.clone(), c.provider.clone()))
                .collect();
            let (app, first) = App::restore(naive_client::SavedState {
                sessions,
                active: Some(index),
                previous: None,
            });
            (app, Some(first), InMemory::offline(&threads)?)
        } else {
            let backend = InMemory::new(
                worker,
                config.backends.default.clone(),
                opts.get("backend")?,
            )?;
            (App::default(), None, backend)
        };
        app.keymap = config.keymap;
        app.panels = config.panels;
        app.default_backend = config.backends.default;
        app.option_defaults = config.backends.options;
        let cell = opts.get::<Option<[u16; 2]>>("cell")?.map(Into::into);
        let scratch = recording
            .as_ref()
            .map(|_| tempfile::tempdir_in(naive_store::data_dir()?))
            .transpose()?;
        let (terminal_tx, terminal_rx) = mpsc::unbounded_channel();
        let mut p = Self {
            terminal_tx,
            terminal_rx,
            app,
            runtime: config.runtime,
            tui,
            input,
            projects: opts.get("projects")?,
            backend,
            clipboard,
            copied: None,
            size,
            cell,
            scratch,
            backend_time: Duration::ZERO,
            painter: Painter::default(),
            started: std::time::Instant::now(),
        };
        p.input
            .try_send(Input::Attach(
                1,
                View {
                    size,
                    cell,
                    directory: opts.get("cwd")?,
                    notice: None,
                    clipboard: copy,
                    close: oneshot::channel().0,
                },
            ))
            .unwrap();
        p.tui.next_command(&mut p.app).await;
        p.update(Msg::BackendCapabilities(
            p.app.default_backend.clone(),
            p.backend.capabilities(),
        ))?;
        for options in p.backend.options()? {
            p.update(Msg::BackendOptions(p.app.default_backend.clone(), options))?;
        }
        if let (Some(first), Some(recording)) = (first, recording) {
            p.command(first)?;
            let scratch = p
                .scratch
                .as_ref()
                .expect("recording has a private directory");
            let paths = json!({"source": recording.root, "scratch": scratch.path()});
            let (update, _) = p.runtime.run_action(
                &mut p.app,
                "naive.preview.session",
                "restore",
                &paths.to_string(),
            )?;
            p.drive(update.effects)?;
            p.draw()?;
            p.drain_ready().await?;
        }
        p.draw()?;
        Ok(p)
    }

    fn command(&mut self, command: Command) -> Result<()> {
        self.update(Msg::Command(command))?;
        self.draw()
    }

    fn update(&mut self, msg: Msg) -> Result<()> {
        let effects = self.runtime.update(&mut self.app, msg).effects;
        self.drive(effects)
    }

    fn drive(&mut self, mut effects: Vec<Effect>) -> Result<()> {
        let mut queue = VecDeque::new();
        for _ in 0..256 {
            if let Some(text) = self.runtime.take_clipboard() {
                self.tui.copy(text).map_err(Error::runtime)?;
                self.copied = self.clipboard.try_recv().ok();
            }
            for (id, scroll) in self.runtime.take_terminal_scrolls() {
                self.tui.scroll_terminal(&self.app, id, scroll);
            }
            for request in self.runtime.process_requests() {
                if let ProcessRequest::Start(id, _) = request {
                    queue.push_back(Msg::Process(
                        id,
                        ProcessEvent::Exited(ProcessResult {
                            error: Some("Processes are disabled in previews".into()),
                            ..Default::default()
                        }),
                    ));
                }
            }
            for request in self.runtime.net_requests() {
                let reason = Some("The network is disabled in previews".to_owned());
                match request {
                    NetRequest::Connect(id, _)
                    | NetRequest::Listen(id, _)
                    | NetRequest::Bind(id, _) => {
                        queue.push_back(Msg::Net(id, NetEvent::Closed(reason)));
                    }
                    NetRequest::Http(id, _) => {
                        let result = HttpResult {
                            error: reason,
                            ..Default::default()
                        };
                        queue.push_back(Msg::Net(id, NetEvent::Done(result)));
                    }
                    _ => {}
                }
            }
            for effect in effects {
                match effect {
                    Effect::Search(token, _) => {
                        queue.push_back(Msg::Searched(token, Err("No local storage".into())))
                    }
                    Effect::Relations(token, _) => {
                        queue.push_back(Msg::Related(token, Err("No local storage".into())))
                    }
                    Effect::Backfill(_) => {
                        queue.push_back(Msg::Backfilled(Err("No local storage".into())))
                    }
                    Effect::Sync(id) => queue.push_back(Msg::HistorySynced(
                        id,
                        Err("History storage is unavailable in previews".into()),
                    )),
                    Effect::Discover(id) => {
                        queue.push_back(Msg::Discovered(id, self.projects.clone()))
                    }
                    Effect::Open(id, path) => queue.push_back(Msg::Resolved(
                        id,
                        Ok(self.tui.directory().unwrap().join(path)),
                    )),
                    Effect::CloseTerminal(id) => {
                        self.tui.feed_terminal(&mut self.app, id, Vec::new());
                        queue.push_back(Msg::Wake);
                    }
                    Effect::Terminal(spec, placement) => {
                        let program = spec.argv.first().map_or("sh", String::as_str);
                        let name = Path::new(program).file_name().unwrap_or_default();
                        let name = name.to_string_lossy().into_owned();
                        self.app
                            .show_terminal(spec, placement)
                            .map_err(Error::runtime)?;
                        let resource = self.app.terminals()[0].resource;
                        let foreground = Foreground::new(move || Some(name.clone()));
                        self.app.set_foreground(resource, foreground);
                    }
                    Effect::Agent(ref action)
                        if self.scratch.is_some()
                            && !matches!(
                                action,
                                naive_client::Action::LoadHistory { follow: false, .. }
                            ) =>
                    {
                        return Err(Error::runtime(
                            "Local session previews cannot contact agents",
                        ));
                    }
                    Effect::Agent(action) => {
                        let start = std::time::Instant::now();
                        let events = self
                            .backend
                            .command(self.app.backend(action.session()), action)?;
                        self.backend_time += start.elapsed();
                        queue.extend(events.into_iter().map(Msg::Agent));
                    }
                    Effect::Restart { .. } => {
                        return Err(Error::runtime("Cannot restart a preview"));
                    }
                    Effect::Quit => {
                        return Err(Error::runtime(
                            "Preview requested quit. Use dev start to reset",
                        ));
                    }
                    Effect::None | Effect::Connect(..) => (),
                    Effect::Ui(_) => unreachable!("handled by runtime"),
                }
            }
            let Some(msg) = queue.pop_front() else {
                return Ok(());
            };
            effects = self.runtime.update(&mut self.app, msg).effects;
        }
        Err(Error::runtime("Preview effect loop"))
    }

    fn draw(&mut self) -> Result<()> {
        self.tui.draw(&mut self.app, &mut self.runtime);
        let mut resized = false;
        while let Ok(command) = self.terminal_rx.try_recv() {
            if let TerminalCommand::Resize(id, size) = command {
                self.tui
                    .resize_terminal(id, size)
                    .map_err(Error::external)?;
                resized = true;
            }
        }
        if resized {
            self.tui.draw(&mut self.app, &mut self.runtime);
        }
        if let Some(err) = self.app.notice().filter(|s| s.starts_with("Lua · ")) {
            return Err(Error::runtime(err.to_owned()));
        }
        Ok(())
    }

    async fn wait(&mut self, ms: u64) -> Result<()> {
        if ms > 5000 {
            return Err(Error::runtime("Wait limit is 5000 ms"));
        }
        let end = tokio::time::Instant::now() + Duration::from_millis(ms);
        loop {
            let timer = self
                .runtime
                .next_timer()
                .map(tokio::time::Instant::from_std);
            tokio::select! {
                biased;
                message = self.runtime.worker_ready() => self.update(message)?,
                _ = tokio::time::sleep_until(timer.unwrap_or(end)), if timer.is_some_and(|t| t <= end) => self.update(Msg::Timer)?,
                _ = tokio::time::sleep_until(end) => break,
                cmd = self.tui.next_command(&mut self.app) => if let Some(cmd) = cmd {self.update(Msg::Command(cmd))?},
            }
            self.draw()?;
        }
        self.draw()
    }

    async fn pointer(&mut self, x: u16, y: u16, kind: MouseEventKind) -> Result<()> {
        if x >= self.size.width || y >= self.size.height {
            return Err(Error::runtime("Outside the preview"));
        }
        self.event(Event::Mouse(MouseEvent {
            column: x,
            row: y,
            kind,
            modifiers: KeyModifiers::NONE,
        }))
        .await
    }

    async fn event(&mut self, event: Event) -> Result<()> {
        if let Event::Resize(w, h) = event {
            self.size = size(w, h)?;
        }
        self.input
            .try_send(Input::Event(1, event))
            .map_err(Error::external)?;
        self.drain_ready().await
    }

    async fn drain_ready(&mut self) -> Result<()> {
        for _ in 0..64 {
            tokio::select! {
                biased;
                cmd = self.tui.next_command(&mut self.app) => {
                    if let Some(cmd) = cmd { self.update(Msg::Command(cmd))?; }
                    self.draw()?;
                }
                _ = std::future::ready(()) => {
                    if self.scratch.is_none() || self.runtime.next_timer().is_none_or(|t| t > std::time::Instant::now()) {
                        return Ok(());
                    }
                    self.update(Msg::Timer)?;
                    self.draw()?;
                },
            }
        }
        Err(Error::runtime("Preview input loop"))
    }

    pub fn picture(&self) -> Arc<Picture> {
        self.tui.pictures().borrow().clone()
    }

    pub fn inspect(&self) -> Value {
        let pic = self.picture();
        let app = &self.app;
        let windows: Vec<_> = self
            .tui
            .panels()
            .iter()
            .filter_map(|&(id, rect)| {
                let panel = app.panels.get(id)?;
                let resource = match &panel.input() {
                    Some(InputBuffer::Draft(session)) => Some(ResourceId::Draft(*session)),
                    _ => app.panels.window(app.panels.owner(id)).map(|v| v.resource),
                };
                let resource = resource.map(|r| match r {
                    ResourceId::Conversation(s) => {
                        json!({"kind":"conversation", "session":s.index()+1})
                    }
                    ResourceId::Draft(s) => json!({"kind":"draft", "session":s.index()+1}),
                    ResourceId::Plugin(id, _) => json!({"kind":"plugin", "id":id}),
                    ResourceId::Terminal(id) => json!({"kind":"terminal", "id":id}),
                });
                Some(json!({
                    "id":id.get(), "key":panel.key.as_ref().map(ToString::to_string), "title":panel.title,
                    "bounds":[rect.x,rect.y,rect.width,rect.height], "resource":resource
                }))
            })
            .collect();
        json!({"turns":app.current().map(|s|s.turns.len()),"older":app.current().is_some_and(|s|s.has_older()),
            "size":[self.size.width,self.size.height], "cursor":pic.cursor().map(|p|[p.x,p.y]),
            "session":app.current().map(|s|s.id.index()+1), "sessions":app.live_sessions().count(),
            "focused":app.panel().get(), "mode":format!("{:?}",app.float().map_or(app.mode(), |f|f.mode)),
            "clipboard":self.copied, "dialog":app.float().map(|f|&f.text), "windows":windows,"notice":app.notice()})
    }
}

impl UserData for Preview {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("lua", |_, p, code: String| {
            let (update, output) = p
                .runtime
                .run_action(&mut p.app, "naive.eval", "run", &code)?;
            p.drive(update.effects)?;
            p.draw()?;
            Ok(output)
        });
        m.add_method_mut("pack_restart", |_, p, ()| p.runtime.pack_resources(&p.app));
        m.add_method_mut("unpack_restart", |_, p, data: String| {
            p.runtime.unpack_resources(data)?;
            p.runtime.projection_changed();
            p.draw()
        });
        m.add_method_mut("terminal", |_, p, (id, bytes): (u64, mlua::LuaString)| {
            if bytes.as_bytes().is_empty()
                || !p
                    .app
                    .terminals()
                    .iter()
                    .any(|t| t.resource == ResourceId::Terminal(id))
            {
                return Err(Error::runtime("Expected output for a running terminal"));
            }
            if !p.tui.terminal_attached(id) {
                p.tui
                    .attach_terminal(
                        &mut p.app,
                        id,
                        p.tui.terminal_size(),
                        p.terminal_tx.clone(),
                        &[],
                    )
                    .map_err(Error::external)?;
                p.draw()?;
            }
            p.tui
                .feed_terminal(&mut p.app, id, bytes.as_bytes().to_vec());
            p.draw()
        });
        m.add_method_mut("open", |_, p, path: PathBuf| {
            let effect = p.app.resolve(path, naive_client::OpenIntent::Resume);
            p.drive(vec![effect])?;
            p.draw()
        });
        m.add_method_mut("picker", |_, p, ()| p.command(Command::NewSession));
        m.add_method_mut("submit", |_, p, text: String| {
            let session = p
                .app
                .current()
                .ok_or_else(|| Error::runtime("No active session"))?
                .id;
            p.update(Msg::Command(Command::SetDraft { session, text }))?;
            p.command(Command::SubmitDraft(session))
        });
        m.add_method_mut(
            "notify",
            |lua, p, (method, params): (String, mlua::Value)| {
                let params: Value = lua.from_value(params)?;
                for event in p
                    .backend
                    .receive(json!({"method":method,"params":params}))?
                {
                    p.update(Msg::Agent(event))?;
                }
                p.draw()
            },
        );
        m.add_async_method_mut("feed", |_, mut p, keys: String| async move {
            let keys = if keys.contains("<prefix>") {
                let chord = p
                    .app
                    .keymap
                    .prefix
                    .ok_or_else(|| Error::runtime("global prefix is disabled"))?;
                keys.replace("<prefix>", &format!("<C-{chord}>"))
            } else {
                keys
            };
            let keys = keys.replace("<leader>", &p.app.keymap.leader().to_string());
            for name in naive_client::parse_keys(&keys).map_err(Error::runtime)? {
                p.event(Event::Key(key(&name)?)).await?;
            }
            Ok(())
        });
        m.add_async_method_mut("type", |_, mut p, text: String| async move {
            for ch in text.chars() {
                p.event(Event::Key(KeyCode::Char(ch).into())).await?;
            }
            Ok(())
        });
        m.add_async_method_mut("input", |lua, mut p, value: mlua::Value| async move {
            p.event(lua.from_value(value)?).await
        });
        m.add_async_method_mut("resize", |_, mut p, (w, h): (u16, u16)| async move {
            p.event(Event::Resize(w, h)).await
        });
        m.add_async_method_mut("click", |_, mut p, (x, y): (u16, u16)| async move {
            for kind in [MouseEventKind::Down, MouseEventKind::Up] {
                p.pointer(x, y, kind(MouseButton::Left)).await?;
            }
            Ok(())
        });
        m.add_async_method_mut(
            "drag",
            |_, mut p, (x, y, to_x, to_y): (u16, u16, u16, u16)| async move {
                let left = MouseButton::Left;
                p.pointer(x, y, MouseEventKind::Down(left)).await?;
                p.pointer(to_x, to_y, MouseEventKind::Drag(left)).await?;
                p.pointer(to_x, to_y, MouseEventKind::Up(left)).await
            },
        );
        m.add_async_method_mut(
            "scroll",
            |_, mut p, (x, y, direction): (u16, u16, String)| async move {
                let kind = match direction.as_str() {
                    "up" => MouseEventKind::ScrollUp,
                    "down" => MouseEventKind::ScrollDown,
                    _ => return Err(Error::runtime("Expected up or down")),
                };
                p.pointer(x, y, kind).await
            },
        );
        m.add_async_method_mut("wait", |_, mut p, ms: u64| async move { p.wait(ms).await });
        m.add_method_mut("screen", |_, p, ()| {
            p.draw()?;
            Ok(output::text(&p.picture()))
        });
        m.add_method_mut("cells", |lua, p, ()| {
            p.draw()?;
            output::iter(lua, p.picture())
        });
        m.add_method_mut("native", |lua, p, ()| {
            p.draw()?;
            let (grid, layers) = p.picture().native(p.cell.unwrap_or((9, 18)));
            let images = lua.create_table()?;
            for layer in layers {
                let entry = lua.create_table()?;
                entry.set("png", lua.create_string(layer.png.as_bytes())?)?;
                entry.set("size", [layer.size.0, layer.size.1])?;
                entry.set("source", layer.source)?;
                entry.set("destination", layer.destination)?;
                images.push(entry)?;
            }
            Ok((output::iter(lua, Arc::new(grid))?, images))
        });
        m.add_method_mut("begin_frame", |_, p, reset: Option<bool>| {
            if let Some(native) = reset {
                p.painter = Painter::new(native.then_some(p.cell.unwrap_or((9, 18))));
            }
            p.backend_time = Duration::ZERO;
            p.started = std::time::Instant::now();
            Ok(())
        });
        m.add_method_mut("end_frame", |_, p, ()| {
            let picture = p.picture();
            let before = p.started.elapsed();
            let bytes = p.painter.paint(&picture, p.size)?;
            let elapsed = p.started.elapsed();
            Ok((
                elapsed.as_secs_f64() * 1000.,
                bytes.len(),
                before.as_secs_f64() * 1000.,
                p.backend_time.as_secs_f64() * 1000.,
                p.painter.visible_images(),
            ))
        });
        m.add_method_mut("inspect", |lua, p, ()| {
            p.draw()?;
            lua.to_value(&p.inspect())
        });
    }
}

fn key(name: &str) -> Result<KeyEvent> {
    let mut mods = KeyModifiers::NONE;
    let Some(mut token) = name.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
        return Ok(KeyCode::Char(
            name.chars()
                .next()
                .ok_or_else(|| Error::runtime("Empty key"))?,
        )
        .into());
    };
    for (prefix, flag) in [
        ("C-", KeyModifiers::CONTROL),
        ("A-", KeyModifiers::ALT),
        ("S-", KeyModifiers::SHIFT),
    ] {
        if let Some(rest) = token.strip_prefix(prefix) {
            mods |= flag;
            token = rest;
        }
    }
    let code = match token {
        "CR" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "BS" => KeyCode::Backspace,
        "Del" => KeyCode::Delete,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Tab" if mods.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
        "Tab" => KeyCode::Tab,
        s => {
            let mut chars = s.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return Err(Error::runtime(format!("Unknown key {name}")));
            };
            KeyCode::Char(ch)
        }
    };
    Ok(KeyEvent::new(code, mods))
}
