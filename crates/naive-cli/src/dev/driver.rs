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
use naive_tui::{Input, Picture, Tui, View};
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
    input: mpsc::Sender<Input>,
    projects: Vec<PathBuf>,
    backend: InMemory,
    clipboard: mpsc::Receiver<String>,
    copied: Option<String>,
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
    pub async fn new(source: Source, opts: Table, worker: Lua) -> Result<Self> {
        let size = size(opts.get("width")?, opts.get("height")?)?;
        let config = source.load()?;
        let (input, rx) = mpsc::channel(1);
        let (copy, clipboard) = mpsc::channel(8);
        let mut tui = Tui::new(rx);
        tui.appearance = config.appearance;
        let mut app = App::default();
        app.keymap = config.keymap;
        app.panels = config.panels;
        app.default_backend = config.backends.default;
        app.option_defaults = config.backends.options;
        let backend = InMemory::new(worker, app.default_backend.clone(), opts.get("backend")?)?;
        let mut p = Self {
            app,
            runtime: config.runtime,
            tui,
            input,
            projects: opts.get("projects")?,
            backend,
            clipboard,
            copied: None,
        };
        p.input
            .try_send(Input::Attach(
                1,
                View {
                    size,
                    cell: opts.get::<Option<[u16; 2]>>("cell")?.map(Into::into),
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
        p.draw()?;
        Ok(p)
    }

    fn command(&mut self, command: Command) -> Result<()> {
        self.update(Msg::Command(command))?;
        self.draw()
    }

    // Only state transitions run here. Never forward a simulated prompt, path
    // or process to the host's workers, storage, shell or terminal manager.
    fn update(&mut self, msg: Msg) -> Result<()> {
        let effect = self.runtime.update(&mut self.app, msg).effect;
        self.drive(effect)
    }

    fn drive(&mut self, mut effect: Effect) -> Result<()> {
        let mut queue = VecDeque::new();
        for _ in 0..256 {
            // Report the text instead of touching the clipboard of the host.
            if let Some(text) = self.runtime.take_clipboard() {
                self.tui.copy(text).map_err(Error::runtime)?;
                self.copied = self.clipboard.try_recv().ok();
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
            match effect {
                Effect::Discover(id) => queue.push_back(Msg::Discovered(id, self.projects.clone())),
                Effect::Open(id, path) => queue.push_back(Msg::Resolved(
                    id,
                    Ok(self.tui.directory().unwrap().join(path)),
                )),
                Effect::Terminal(spec, placement) => {
                    // Nothing runs, so report the program that would have.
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
                Effect::Agent(action) => queue.extend(
                    self.backend
                        .command(self.app.backend(action.session()), action)?
                        .into_iter()
                        .map(Msg::Agent),
                ),
                Effect::Restart { .. } => return Err(Error::runtime("Cannot restart a preview")),
                Effect::Quit => {
                    return Err(Error::runtime(
                        "Preview requested quit. Use dev start to reset",
                    ));
                }
                Effect::None | Effect::Connect(_) | Effect::GenerateTitle { .. } => (),
                Effect::Ui(_) => unreachable!("handled by runtime"),
            }
            let Some(msg) = queue.pop_front() else {
                return Ok(());
            };
            effect = self.runtime.update(&mut self.app, msg).effect;
        }
        Err(Error::runtime("Preview effect loop"))
    }

    fn draw(&mut self) -> Result<()> {
        self.tui.draw(&mut self.app, &mut self.runtime);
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
                _ = tokio::time::sleep_until(end) => break,
                _ = tokio::time::sleep_until(timer.unwrap_or(end)), if timer.is_some() => self.update(Msg::Timer)?,
                cmd = self.tui.next_command(&mut self.app) => if let Some(cmd) = cmd {self.update(Msg::Command(cmd))?},
            }
            self.draw()?;
        }
        self.draw()
    }

    async fn pointer(&mut self, x: u16, y: u16, kind: MouseEventKind) -> Result<()> {
        if !self.picture().buffer().area.contains((x, y).into()) {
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
            size(w, h)?;
        }
        self.input
            .try_send(Input::Event(1, event))
            .map_err(Error::external)?;
        // Unbound keys are consumed without yielding a command. Stop exactly
        // when the TUI would wait for more input, without a sleep per key.
        for _ in 0..64 {
            tokio::select! {
                biased;
                cmd = self.tui.next_command(&mut self.app) => {
                    if let Some(cmd) = cmd { self.update(Msg::Command(cmd))?; }
                    self.draw()?;
                }
                _ = std::future::ready(()) => return Ok(()),
            }
        }
        Err(Error::runtime("Preview input loop"))
    }

    pub fn picture(&self) -> Arc<Picture> {
        self.tui.pictures().borrow().clone()
    }

    pub fn inspect(&self) -> Value {
        let pic = self.picture();
        let area = pic.buffer().area;
        let app = &self.app;
        let windows: Vec<_> = self
            .tui
            .panels()
            .iter()
            .filter_map(|&(id, rect)| {
                let panel = app.panels.get(id)?;
                let resource = match &panel.input {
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
                    "id":id.get(), "key":panel.key, "title":panel.title,
                    "bounds":[rect.x,rect.y,rect.width,rect.height], "resource":resource
                }))
            })
            .collect();
        json!({"size":[area.width,area.height], "cursor":pic.cursor().map(|p|[p.x,p.y]),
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
            p.drive(update.effect)?;
            p.draw()?;
            Ok(output)
        });
        m.add_method_mut("open", |_, p, path: PathBuf| {
            let effect = p.app.resolve(path, naive_client::OpenIntent::Resume);
            p.drive(effect)?;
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
        m.add_method_mut("inspect", |lua, p, ()| {
            p.draw()?;
            lua.to_value(&p.inspect())
        });
    }
}

fn key(name: &str) -> Result<KeyEvent> {
    let mut mods = KeyModifiers::NONE;
    let Some(mut token) = name.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
        return Ok(KeyCode::Char(name.chars().next().unwrap()).into());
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
        s if s.chars().count() == 1 => KeyCode::Char(s.chars().next().unwrap()),
        _ => return Err(Error::runtime(format!("Unknown key {name}"))),
    };
    Ok(KeyEvent::new(code, mods))
}
