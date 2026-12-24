use super::{Scenario, Session, Source, Step};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use naive_client::{
    Action, AgentEvent, App, Capabilities, Change, Command, ConversationRef, Effect, InputBuffer,
    Msg, Outcome, ProcessEvent, ProcessRequest, ProcessResult, Request, RequestAction, ResourceId,
    RunId,
};
use naive_runtime::Runtime;
use naive_tui::{Input, Picture, Tui, View};
use ratatui::layout::Size;
use serde_json::{Value, json};
use std::{collections::VecDeque, io, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub(super) struct Preview {
    app: App,
    runtime: Runtime,
    tui: Tui,
    input: mpsc::Sender<Input>,
    projects: Vec<PathBuf>,
}

fn size(value: &str) -> io::Result<Size> {
    let parsed = value
        .split_once('x')
        .and_then(|(w, h)| Some(Size::new(w.parse().ok()?, h.parse().ok()?)));
    parsed
        .filter(|s| (1..=500).contains(&s.width) && (1..=200).contains(&s.height))
        .ok_or_else(|| io::Error::other("Expected WIDTHxHEIGHT between 1x1 and 500x200"))
}

impl Preview {
    pub async fn replay(source: &Source, scenario: &Scenario) -> io::Result<Self> {
        let size = size(&scenario.size)?;
        let config = source.load()?;
        let (input, rx) = mpsc::channel(1);
        let mut tui = Tui::new(rx);
        tui.appearance = config.appearance;
        let mut app = App::default();
        app.keymap = config.keymap;
        app.panels = config.panels;
        app.default_backend = config.backends.default;
        app.option_defaults = config.backends.options;
        let mut p = Self {
            app,
            runtime: config.runtime,
            tui,
            input,
            projects: scenario.projects.clone(),
        };
        p.input
            .try_send(Input::Attach(
                1,
                View {
                    size,
                    directory: "/work".into(),
                    notice: None,
                    close: oneshot::channel().0,
                },
            ))
            .unwrap();
        p.tui.next_command(&mut p.app).await;
        p.update(Msg::BackendCapabilities(
            p.app.default_backend.clone(),
            Capabilities {
                title_job: false,
                history: false,
                interrupt: true,
                steer: false,
                respond: true,
            },
        ))?;
        if scenario.sessions.is_empty() {
            p.update(Msg::Command(Command::NewSession))?;
        }
        for session in &scenario.sessions {
            p.seed(session)?;
        }
        p.draw()?;
        for step in &scenario.steps {
            p.step(step).await?;
        }
        Ok(p)
    }

    fn seed(&mut self, s: &Session) -> io::Result<()> {
        let results = [s.reply.is_some(), s.error.is_some(), s.approval.is_some()]
            .into_iter()
            .filter(|v| *v)
            .count();
        if results > 1 || (results > 0 && s.prompt.is_none()) {
            return Err(io::Error::other("Use one result per prompt"));
        }
        self.app.open(s.path.clone());
        let session = self.app.current().unwrap().id;
        self.update(Msg::Command(Command::Focus(session)))?;
        if let Some(text) = &s.prompt {
            self.update(Msg::Command(Command::SetDraft {
                session,
                text: text.clone(),
            }))?;
            self.update(Msg::Command(Command::SubmitDraft(session)))?;
            if let Some(text) = &s.reply {
                self.reply(text)?;
            }
            if let Some(text) = &s.error {
                self.change(Change::Finished(Outcome::Failed(text.clone())))?;
            }
            if let Some(text) = &s.approval {
                self.approval(text)?;
            }
        }
        Ok(())
    }

    // Only state transitions run here. Never forward a simulated prompt, path
    // or process to the host's workers, storage, shell or terminal manager.
    fn update(&mut self, msg: Msg) -> io::Result<()> {
        let mut queue = VecDeque::from([msg]);
        for _ in 0..256 {
            let Some(msg) = queue.pop_front() else {
                return Ok(());
            };
            let effect = self.runtime.update(&mut self.app, msg).effect;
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
            match effect {
                Effect::Discover(id) => queue.push_back(Msg::Discovered(id, self.projects.clone())),
                Effect::Open(id, path) => {
                    queue.push_back(Msg::Resolved(id, Ok(PathBuf::from("/work").join(path))))
                }
                Effect::Terminal(spec, placement) => {
                    self.app
                        .show_terminal(spec, placement)
                        .map_err(io::Error::other)?;
                }
                Effect::Agent(action) => match action {
                    Action::Submit(submit) => {
                        let provider = self.app.backend(submit.run.session).to_owned();
                        queue.push_back(turn(
                            submit.run,
                            Change::Started(ConversationRef {
                                provider,
                                native_id: format!("preview-{}", submit.run.session.index()),
                            }),
                        ));
                    }
                    Action::Interrupt(run) => {
                        queue.push_back(turn(run, Change::Finished(Outcome::Interrupted)))
                    }
                    Action::Respond(r) => queue.push_back(turn(r.run, Change::Resolved(r.request))),
                    Action::Steer { run, .. } => {
                        queue.push_back(turn(run, Change::Steered(Ok(()))))
                    }
                    Action::LoadHistory { .. } => {
                        return Err(io::Error::other("No provider history in previews"));
                    }
                },
                Effect::Quit => {
                    return Err(io::Error::other(
                        "Preview requested quit. Use dev start to reset",
                    ));
                }
                Effect::None | Effect::Connect(_) | Effect::GenerateTitle { .. } => (),
                Effect::Ui(_) => unreachable!("handled by runtime"),
            }
        }
        Err(io::Error::other("Preview effect loop"))
    }

    fn change(&mut self, change: Change) -> io::Result<()> {
        let run = self
            .app
            .current()
            .and_then(|s| s.active_turn())
            .ok_or_else(|| io::Error::other("No active simulated turn"))?
            .id;
        self.update(turn(run, change))
    }

    fn reply(&mut self, text: &str) -> io::Result<()> {
        self.change(Change::Final {
            item: "answer".into(),
            text: text.into(),
        })?;
        self.change(Change::Finished(Outcome::Completed))
    }

    fn approval(&mut self, text: &str) -> io::Result<()> {
        self.change(Change::Requested(Request {
            id: "approval".into(),
            kind: "approval".into(),
            title: text.into(),
            description: String::new(),
            actions: ["Approve", "Decline"]
                .into_iter()
                .map(|label| RequestAction {
                    id: label.to_lowercase(),
                    label: label.into(),
                })
                .collect(),
            responding: false,
        }))
    }

    fn draw(&mut self) -> io::Result<()> {
        self.tui.draw(&mut self.app, &mut self.runtime);
        if let Some(err) = self.app.notice().filter(|s| s.starts_with("Lua · ")) {
            return Err(io::Error::other(err.to_owned()));
        }
        Ok(())
    }

    async fn step(&mut self, step: &Step) -> io::Result<()> {
        match step {
            Step::Keys { keys } => {
                let keys = keys.replace("<leader>", &self.app.keymap.leader().to_string());
                for name in naive_client::parse_keys(&keys).map_err(io::Error::other)? {
                    self.event(Event::Key(key(&name)?)).await?;
                }
            }
            Step::Type { text } => {
                for ch in text.chars() {
                    self.event(Event::Key(KeyCode::Char(ch).into())).await?;
                }
            }
            Step::Resize { size: value } => {
                let size = size(value)?;
                self.event(Event::Resize(size.width, size.height)).await?;
            }
            Step::Scroll { x, y, .. } | Step::Click { x, y } => {
                let kind = match step {
                    Step::Scroll { direction, .. } => match direction.as_str() {
                        "up" => MouseEventKind::ScrollUp,
                        "down" => MouseEventKind::ScrollDown,
                        _ => return Err(io::Error::other("Expected up or down")),
                    },
                    _ => MouseEventKind::Down(MouseButton::Left),
                };
                if !self.picture().buffer().area.contains((*x, *y).into()) {
                    return Err(io::Error::other("Outside the preview"));
                }
                self.event(Event::Mouse(MouseEvent {
                    column: *x,
                    row: *y,
                    kind,
                    modifiers: KeyModifiers::NONE,
                }))
                .await?;
            }
            Step::Input(Event::Resize(..)) => {
                return Err(io::Error::other("Use resize to change dimensions"));
            }
            Step::Input(event) => self.event(event.clone()).await?,
            Step::Reply { text } => self.reply(text)?,
            Step::Error { text } => self.change(Change::Finished(Outcome::Failed(text.clone())))?,
            Step::Approval { text } => self.approval(text)?,
            Step::Wait { ms } => {
                if *ms > 5000 {
                    return Err(io::Error::other("Wait limit is 5000 ms"));
                }
                let end = tokio::time::Instant::now() + Duration::from_millis(*ms);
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
            }
        }
        self.draw()
    }

    async fn event(&mut self, event: Event) -> io::Result<()> {
        self.input
            .try_send(Input::Event(1, event))
            .map_err(io::Error::other)?;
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
        Err(io::Error::other("Preview input loop"))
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
                let resource = panel
                    .view
                    .as_ref()
                    .map(|v| v.resource)
                    .or(match &panel.input {
                        Some(InputBuffer::Draft(session)) => Some(ResourceId::Draft(*session)),
                        _ => None,
                    });
                let resource = resource.map(|r| match r {
                    ResourceId::Conversation(s) => {
                        json!({"kind":"conversation", "session":s.index()+1})
                    }
                    ResourceId::Draft(s) => json!({"kind":"draft", "session":s.index()+1}),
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
            "dialog":app.float().map(|f|&f.text), "windows":windows,"notice":app.notice()})
    }
}

fn turn(run: RunId, change: Change) -> Msg {
    Msg::Agent(AgentEvent::Turn { run, change })
}

fn key(name: &str) -> io::Result<KeyEvent> {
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
        _ => return Err(io::Error::other(format!("Unknown key {name}"))),
    };
    Ok(KeyEvent::new(code, mods))
}
