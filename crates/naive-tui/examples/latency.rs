//! Time what the user waits for in a workspace with long conversations.
//!
//! cargo run -p naive-tui --example latency
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use futures_util::FutureExt;
use naive_client::{
    AgentEvent, App, Change, Command, ConversationRef, HistoricalTurn, ItemInfo, ItemSnapshot,
    ItemStatus, Msg, Outcome, RunId, SavedSession, SavedState, SessionId, TerminalSpec,
    TerminalSplit,
};
use naive_runtime::{Runtime, config::Source};
use naive_tui::{Input, Painter, Tui, View};
use ratatui::layout::Size;
use tokio::sync::{mpsc, oneshot};

const SIZE: Size = Size::new(200, 50);
const SESSIONS: usize = 20;

const PROSE: &str = "## Findings\n\nThe **renderer** shares finished rows between windows, so \
`Layout::refresh` only visits *new* turns. See [the notes](https://example.com/render).\n\n\
- Active items carry a revision, and a changed command only rebuilds its own rows.\n\
- Scrolling keeps the turn, item and byte at the top of the viewport.\n\n\
| Step | Cost |\n|---|---|\n| wrap | linear |\n| paint | constant |\n\n\
```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\n";

fn rich_history(session: usize) -> Vec<HistoricalTurn> {
    (0..100)
        .map(|n| HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: format!("Session {session}, question {n}"),
            items: vec![
                ItemSnapshot {
                    id: format!("shell-{n}"),
                    info: ItemInfo {
                        kind: "command".into(),
                        status: ItemStatus::Completed,
                        title: "Shell   cargo test".into(),
                        data: serde_json::json!({"command": "cargo test"}).into(),
                    },
                    text: Some("test passed\n".repeat(30)),
                },
                ItemSnapshot {
                    id: format!("reply-{n}"),
                    info: ItemInfo::message(ItemStatus::Completed),
                    text: Some(format!("{}End of {session}/{n}", PROSE.repeat(10 + n % 19))),
                },
            ],
            outcome: Outcome::Completed,
        })
        .collect()
}

fn history(session: usize) -> Vec<HistoricalTurn> {
    let tool = |id: String, kind: &str, text: String| ItemSnapshot {
        id,
        info: ItemInfo {
            kind: kind.into(),
            status: ItemStatus::Completed,
            title: "Shell   cargo test --workspace".into(),
            data: serde_json::json!({ "command": "cargo test\n".repeat(20) }).into(),
        },
        text: Some(text),
    };
    let turn = |n: usize| {
        let mut items = Vec::new();
        for i in 0..40 {
            let output = "test result: ok. 12 passed; 0 failed\n".repeat(100);
            items.push(tool(format!("{n}-command-{i}"), "command", output));
            let diff = format!(
                "/app/a.rs\n@@ -1,40 +1,40 @@\n{}",
                "-old\n+new\n".repeat(40)
            );
            items.push(tool(format!("{n}-edit-{i}"), "edit", diff));
            let mut plugin = tool(format!("{n}-tool-{i}"), "tool", "done".into());
            plugin.info.data = serde_json::json!({
                "tool": "mcp__docs__write",
                "input": { "blocks": vec![serde_json::json!({ "text": PROSE }); 40] },
            })
            .into();
            items.push(plugin);
            items.push(ItemSnapshot {
                id: format!("{n}-message-{i}"),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some(PROSE.repeat(if i % 10 == 9 { 6 } else { 1 })),
            });
        }
        HistoricalTurn {
            provider_change: None,
            native_turn_id: None,
            duration_ms: None,
            prompt: format!("Session {session}, question {n}"),
            items,
            outcome: Outcome::Completed,
        }
    };
    (0..12).map(turn).collect()
}

struct Bench {
    app: App,
    runtime: Runtime,
    tui: Tui,
    inputs: mpsc::Sender<Input>,
    painter: Painter,
    _closed: oneshot::Receiver<naive_tui::Farewell>,
}

impl Bench {
    fn new(count: usize) -> Self {
        let sessions = (0..count).map(|n| SavedSession {
            directory: format!("/work/project-{n}/app").into(),
            project: None,
            pending: false,
            title: Some(format!("Conversation number {n}")),
            draft: String::new(),
            previous_conversations: vec![],
            provider_options: Default::default(),
            conversation: Some(ConversationRef {
                provider: "claude".into(),
                native_id: n.to_string(),
            }),
            anchor: None,
            anchor_item_id: None,
            activity: 0,
            summary: Default::default(),
            anchor_window: None,
            updated_at: 0,
            options: Default::default(),
            backend: None,
            uuid: naive_client::Uuid::now_v7(),
            parent_uuid: None,
            stage: None,
            links: Default::default(),
            context: None,
            deleted: false,
        });
        let (mut app, first) = App::restore(SavedState {
            sessions: sessions.collect(),
            active: Some(0),
            previous: None,
        });
        let config = Source::Bundled.load().unwrap();
        let mut runtime = config.runtime;
        app.keymap = config.keymap;
        app.panels = config.panels;
        runtime.update(&mut app, Msg::Command(first));
        let (inputs, rx) = mpsc::channel(1024);
        let (close, _closed) = oneshot::channel();
        let view = View {
            size: SIZE,
            cell: None,
            directory: "/".into(),
            notice: None,
            clipboard: mpsc::channel(1).0,
            close,
        };
        inputs.try_send(Input::Attach(1, view)).ok().unwrap();
        Self {
            app,
            runtime,
            tui: Tui::new(rx),
            inputs,
            painter: Painter::default(),
            _closed,
        }
    }

    fn load(&mut self, n: usize) {
        self.install(n, history(n));
    }

    fn install(&mut self, n: usize, turns: Vec<HistoricalTurn>) {
        let session = self.app.sessions()[n].id;
        self.app.load_history(session);
        let event = AgentEvent::History {
            older: None,
            session,
            conversation: ConversationRef {
                provider: "claude".into(),
                native_id: n.to_string(),
            },
            result: Ok(turns),
        };
        self.runtime.update(&mut self.app, Msg::Agent(event));
    }

    fn frame(&mut self) {
        self.tui.draw(&mut self.app, &mut self.runtime);
        let picture = self.tui.pictures().borrow().clone();
        self.painter
            .paint(&picture, picture.buffer().area.as_size())
            .unwrap();
    }

    /// Handle everything already queued, like the host does.
    async fn settle(&mut self) {
        loop {
            let next = tokio::task::unconstrained(self.tui.next_command(&mut self.app));
            match next.now_or_never() {
                None => return,
                Some(Some(command)) => {
                    self.runtime.update(&mut self.app, Msg::Command(command));
                }
                Some(None) => {}
            }
            self.frame();
        }
    }

    async fn event(&mut self, event: Event) {
        self.inputs.try_send(Input::Event(1, event)).ok().unwrap();
        self.settle().await;
    }

    async fn key(&mut self, code: KeyCode) {
        self.event(Event::Key(KeyEvent::from(code))).await;
    }

    async fn wheel(&mut self, kind: MouseEventKind) {
        self.event(Event::Mouse(MouseEvent {
            kind,
            column: 100,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }))
        .await;
    }

    /// Open a split and wait until its program fills it.
    async fn terminal(&mut self) {
        let print = "i=0; while [ $i -lt 60 ]; do printf '\\033[3%dm%0150d\\n' $((i % 8)) $i; \
                     i=$((i + 1)); done; echo ready; sleep 60";
        let spec = TerminalSpec {
            host: None,
            cwd: "/".into(),
            argv: ["sh", "-c", print].map(Into::into).into(),
        };
        let split = TerminalSplit {
            target: self.app.panels.transcript(),
            side_by_side: true,
        };
        let (tx, mut output) = mpsc::channel(64);
        self.app.dispatch(Command::Normal);
        self.tui.open_terminal(
            &mut self.app,
            spec,
            naive_client::TerminalPlacement::Split(split),
            None,
            tx,
        );
        while let Ok(Some(chunk)) =
            tokio::time::timeout(Duration::from_millis(300), output.recv()).await
        {
            self.tui.terminal_output(&mut self.app, chunk);
        }
        assert_eq!(self.app.terminals().len(), 1, "{:?}", self.app.notice());
        self.app.dispatch(Command::Normal);
        self.frame();
    }

    fn turn(&mut self, run: RunId, change: Change) {
        let event = AgentEvent::turn(run, change);
        self.runtime.update(&mut self.app, Msg::Agent(event));
        self.frame();
    }

    fn submit(&mut self, session: SessionId) -> RunId {
        let text = "go".into();
        self.app.dispatch(Command::SetDraft { session, text });
        self.app.dispatch(Command::Submit);
        self.app.current().unwrap().active_turn().unwrap().id
    }
}

/// Report one line per step. `$run` is awaited `$count` times.
macro_rules! measure {
    ($name:literal, $count:expr, $run:expr) => {{
        let mut times = Vec::new();
        for _ in 0..$count {
            let start = Instant::now();
            $run;
            times.push(start.elapsed());
        }
        times.sort();
        let ms = |t: Duration| t.as_secs_f64() * 1000.0;
        println!(
            "{:<34} median {:>8.2} ms   worst {:>8.2} ms",
            $name,
            ms(times[times.len() / 2]),
            ms(times[times.len() - 1])
        );
    }};
}

async fn rich() {
    let mut samples = [vec![], vec![], vec![], vec![]];
    for _ in 0..7 {
        let mut b = Bench::new(2);
        b.settle().await;
        b.install(0, rich_history(0));
        let start = Instant::now();
        b.frame();
        samples[0].push(start.elapsed());
        let screen = |b: &Bench| {
            b.tui
                .pictures()
                .borrow()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let first = screen(&b);
        b.install(1, rich_history(1));
        let id = b.app.sessions()[1].id;
        let start = Instant::now();
        b.runtime
            .update(&mut b.app, Msg::Command(Command::Focus(id)));
        b.frame();
        samples[1].push(start.elapsed());
        let second = screen(&b);
        assert!(
            first.contains("End of 0/99") && second.contains("End of 1/99"),
            "{second}"
        );
        let start = Instant::now();
        b.wheel(MouseEventKind::ScrollUp).await;
        samples[2].push(start.elapsed());
        assert!(!screen(&b).contains("End of 1/99"));
        let start = Instant::now();
        b.event(Event::Resize(120, 40)).await;
        samples[3].push(start.elapsed());
        assert_eq!(b.tui.pictures().borrow().buffer().area.width, 120);
    }
    for (label, mut times) in ["open", "switch", "wheel", "resize"]
        .into_iter()
        .zip(samples)
    {
        times.sort();
        println!("{label} median {:?} samples {times:?}", times[3]);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Some(count) = std::env::args().nth(1) {
        if count == "rich" {
            return rich().await;
        }
        let mut b = Bench::new(count.parse().unwrap());
        b.settle().await;
        let choices = (0..24)
            .map(|i| naive_client::OptionChoice {
                id: i.to_string(),
                label: format!("Model {i}"),
                detail: String::new(),
                options: vec![],
            })
            .collect();
        let catalog = vec![naive_client::OptionSpec {
            id: "model".into(),
            name: "Model".into(),
            default: "0".into(),
            strict: false,
            choices,
        }];
        b.runtime
            .update(&mut b.app, Msg::BackendOptions("claude".into(), catalog));
        b.app.dispatch(Command::Insert);
        b.frame();
        measure!("type in the prompt", 40, b.key(KeyCode::Char('x')).await);
        assert!(b.app.current().unwrap().draft.ends_with(&"x".repeat(40)));
        return;
    }
    let mut b = Bench::new(SESSIONS);
    b.settle().await;
    b.load(0);
    measure!("open a long conversation", 1, b.frame());
    measure!("redraw it", 20, b.frame());
    measure!("scroll", 40, b.wheel(MouseEventKind::ScrollUp).await);
    measure!("40 queued scroll events", 3, {
        for _ in 0..40 {
            let wheel = Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 100,
                row: 10,
                modifiers: KeyModifiers::NONE,
            });
            b.inputs.try_send(Input::Event(1, wheel)).ok().unwrap();
        }
        b.settle().await
    });

    b.load(1);
    let mut target = 0;
    measure!("switch loaded conversations", 10, {
        target = 1 - target;
        let id = b.app.sessions()[target].id;
        b.runtime
            .update(&mut b.app, Msg::Command(Command::Focus(id)));
        b.frame();
        while b
            .runtime
            .next_timer()
            .is_some_and(|due| due <= Instant::now())
        {
            b.runtime.update(&mut b.app, Msg::Timer);
        }
    });

    for n in 2..SESSIONS {
        b.load(n);
    }
    b.key(KeyCode::Char(' ')).await;
    measure!(
        "open the session picker",
        1,
        b.key(KeyCode::Char('s')).await
    );
    measure!("move in it", 10, b.key(KeyCode::Down).await);
    for _ in 0..10 {
        b.key(KeyCode::Up).await;
    }
    measure!("redraw it", 10, b.frame());
    measure!("filter it", 6, b.key(KeyCode::Char('n')).await);
    b.key(KeyCode::Esc).await;
    b.key(KeyCode::Esc).await;
    assert!(b.app.float().is_none());

    b.terminal().await;
    measure!("redraw with a terminal split", 20, b.frame());
    measure!(
        "scroll next to it",
        40,
        b.wheel(MouseEventKind::ScrollUp).await
    );

    let session = b.app.current().unwrap().id;
    let run = b.submit(session);
    let delta = || Change::Delta {
        item: "reply".into(),
        text: PROSE.into(),
    };
    measure!("stream a long reply", 100, b.turn(run, delta()));
    b.app.dispatch(Command::Insert);
    b.frame();
    measure!("type in the prompt", 20, b.key(KeyCode::Char('x')).await);

    b.app.dispatch(Command::Normal);
    b.key(KeyCode::Char(' ')).await;
    b.key(KeyCode::Char('s')).await;
    assert!(b.app.float().is_some());
    measure!("stream behind its preview", 60, b.turn(run, delta()));
    std::process::exit(0);
}
