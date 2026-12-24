//! Ratatui frontend. Terminal events and cursor state stay inside this crate.
mod completion;
mod console;
mod editor;
mod float;
mod graphics;
mod input;
mod insert;
mod list;
mod palette;
mod screen;
mod terminal;
mod transcript;
pub use console::{Console, Events};
pub use screen::{ClientId, Farewell, Input, Painter, Picture, View};
pub use terminal::TerminalOutput;
mod view;

use std::{
    collections::{HashMap, VecDeque},
    future::pending,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep_until},
};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use naive_client::{
    App, Binding, Command, Direction, Mode, PendingKeys, ResourceId, SessionId, TerminalPlacement,
    TerminalSpec, WindowId,
};

use editor::{Edit, Editors};
use input::Hits;

pub use naive_ui::Appearance;

// A fresh keypress replaces the remaining steps so key repeat never builds a backlog.
struct ScrollMotion {
    window: WindowId,
    session: SessionId,
    binding: Binding,
    remaining: u8,
    due: Instant,
}

const SCROLL_FRAME: Duration = Duration::from_millis(16);

enum PrefixInput {
    Forward,
    Consumed,
    Redraw,
    Run(Binding),
}

pub struct Tui {
    pub appearance: Appearance,
    screen: screen::Screen,
    inputs: mpsc::Receiver<Input>,
    // Input that arrived with a new layout waits until that layout is drawn.
    deferred: VecDeque<Event>,
    insert: Option<insert::Pending>,
    /// Read while looking for more steps of the wheel.
    next_input: Option<Input>,
    hits: Hits,
    children: HashMap<ResourceId, terminal::Terminal>,
    pending: PendingKeys,
    float_keys: float::Pending,
    preview_at: Option<Instant>,
    motion: Option<ScrollMotion>,
    last_fill: Option<(SessionId, u64)>,
    prefetch: Option<(naive_client::SessionId, Instant)>,
    editors: Editors,
    transcripts: transcript::Transcripts,
}

impl Tui {
    pub fn new(inputs: mpsc::Receiver<Input>) -> Self {
        Self {
            appearance: Appearance::default(),
            screen: screen::Screen::new(),
            inputs,
            deferred: VecDeque::new(),
            insert: None,
            next_input: None,
            hits: Hits::default(),
            children: HashMap::new(),
            pending: PendingKeys::default(),
            float_keys: float::Pending::default(),
            preview_at: None,
            motion: None,
            last_fill: None,
            prefetch: None,
            editors: Editors::default(),
            transcripts: transcript::Transcripts::default(),
        }
    }

    /// Every attached terminal follows the latest frame. A slow one skips some.
    pub fn pictures(&self) -> watch::Receiver<Arc<Picture>> {
        self.screen.pictures()
    }

    /// Input geometry of the last paint. A modal dialog hides underlying targets.
    pub fn panels(&self) -> &[(naive_client::PanelId, ratatui::layout::Rect)] {
        &self.hits.panels
    }

    pub fn is_attached(&self) -> bool {
        !self.screen.is_empty()
    }

    /// Where the user who sent the latest input ran `naive`.
    pub fn directory(&self) -> Option<&Path> {
        self.screen.latest().map(|view| view.directory.as_path())
    }

    /// Disconnect the terminal that sent the latest input. The others stay.
    pub fn detach(&mut self, farewell: String) {
        if let Some(view) = self.screen.detach_latest() {
            let _ = view.close.send(Farewell::Bye(farewell));
        }
    }

    pub fn restart(&mut self, executable: &Path, data: Option<String>) {
        while let Some(view) = self.screen.detach_latest() {
            let _ = view
                .close
                .send(Farewell::Restart(executable.to_owned(), data.clone()));
        }
    }

    pub fn open_terminal(
        &mut self,
        app: &mut App,
        spec: TerminalSpec,
        placement: TerminalPlacement,
        socket: Option<&Path>,
        tx: mpsc::Sender<TerminalOutput>,
    ) {
        let size = self.screen.size();
        let placement = app.promote_fullscreen(
            placement,
            naive_client::Bounds {
                width: size.width,
                height: size.height.saturating_sub(2),
                ..Default::default()
            },
        );
        let bounds = match app.show_terminal(spec.clone(), placement) {
            Ok(bounds) => bounds,
            Err(message) => {
                app.notify(message.into());
                return;
            }
        };
        let resource = app.terminals()[0].resource;
        if let std::collections::hash_map::Entry::Vacant(entry) = self.children.entry(resource) {
            let ResourceId::Terminal(id) = resource else {
                unreachable!()
            };
            let size = bounds.map_or_else(
                || self.screen.size(),
                |area| ratatui::layout::Size::new(area.width, area.height),
            );
            match terminal::Terminal::spawn(&spec, size, tx, id, socket) {
                Ok(child) => {
                    entry.insert(child);
                }
                Err(e) => {
                    app.terminal_exited(resource);
                    app.notify(format!("Could not open terminal · {e}"));
                    return;
                }
            }
        }
        self.cancel_prefix();
    }

    pub fn terminal_output(&mut self, app: &mut App, output: TerminalOutput) -> bool {
        let resource = ResourceId::Terminal(output.id);
        let active = app.terminal_visible(resource);
        if output.bytes.is_empty() {
            self.children.remove(&resource);
            app.terminal_exited(resource);
            if active {
                app.notify("Terminal closed".into());
            }
            return true;
        }
        if let Some(child) = self.children.get_mut(&resource) {
            child.process(&output.bytes);
        }
        active
    }

    fn cancel_prefix(&mut self) {
        self.pending.clear();
        self.preview_at = None;
    }

    fn update_preview(&mut self, previous: usize) -> bool {
        let current = self.pending.prefix().len();
        if current == 0 {
            self.cancel_prefix();
            return self.hits.overlay.is_some();
        }
        if previous == 0 && !self.appearance.key_preview_delay.is_zero() {
            self.preview_at = Some(Instant::now() + self.appearance.key_preview_delay);
        }
        current != previous && self.preview_at.is_none()
    }

    /// Resolve before dialogs, editors and terminals. The original recipient
    /// keeps focus until the action itself changes it.
    fn global_input(&mut self, app: &App, event: &Event) -> PrefixInput {
        use PrefixInput::*;
        let key = match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => return Consumed,
            Event::Key(key) => key,
            Event::Mouse(m) if self.pending.is_global() && m.kind == MouseEventKind::Moved => {
                return Consumed;
            }
            _ => {
                if self.pending.is_global() {
                    self.cancel_prefix();
                }
                return Forward;
            }
        };
        let chord = key.modifiers == KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char(c) if Some(c) == app.keymap.prefix);
        let ch = if !self.pending.is_global() {
            if !chord {
                return Forward;
            }
            self.cancel_prefix();
            self.float_keys = float::Pending::default();
            for child in self.children.values_mut() {
                child.reset_prefix();
            }
            self.pending.start_global(&app.keymap);
            return if self.update_preview(0) {
                Redraw
            } else {
                Consumed
            };
        } else if chord && self.pending.prefix().chars().count() == 1 {
            // A doubled chord passes through exactly once.
            self.cancel_prefix();
            return Forward;
        } else if let KeyCode::Char(ch) = key.code
            && (key.modifiers - KeyModifiers::SHIFT).is_empty()
        {
            ch
        } else {
            self.cancel_prefix();
            return Consumed;
        };

        let previous = self.pending.prefix().len();
        let binding = self.pending.push(&app.keymap, ch);
        let redraw = self.update_preview(previous);
        match binding {
            Some(action) => Run(action),
            None if redraw => Redraw,
            None => Consumed,
        }
    }

    pub fn draw(&mut self, app: &mut App, workspace: &mut impl naive_ui::Workspace) {
        self.hits.redraw_at = None;
        if self.screen.is_empty() {
            // A half-typed sequence belongs to whoever left.
            self.cancel_prefix();
            self.hits.overlay = None;
            return;
        }
        if !self.pending.is_global()
            && (app.mode() != Mode::Normal || app.float().is_some() || app.terminal().is_some())
        {
            self.cancel_prefix();
            self.hits.overlay = None;
        }
        self.screen.draw(|frame| {
            self.hits = view::render(
                frame,
                app,
                &mut self.editors,
                &mut self.transcripts,
                self.appearance,
                workspace,
                &mut self.children,
            );
            if self.preview_at.is_none() && !self.pending.prefix().is_empty() {
                self.hits.overlay = view::key_preview(
                    frame,
                    app,
                    workspace,
                    self.pending.prefix(),
                    self.pending.is_global(),
                );
            }
            // Rendering can move the focus away from a panel that disappeared.
            let keys =
                (app.terminal().is_some() || app.mode() == Mode::Terminal) && app.float().is_none();
            let graphics = if self.hits.overlay.is_none() && self.hits.completion.is_none() {
                if let Some(dialog) = &mut self.hits.dialog {
                    std::mem::take(&mut dialog.graphics)
                } else {
                    std::mem::take(&mut self.hits.graphics)
                }
            } else {
                Vec::new()
            };
            (keys, graphics)
        });
        let captured = if app.float().is_some() {
            None
        } else if let Some(live) = app.terminal() {
            Some(live)
        } else if app.mode() == Mode::Terminal {
            app.window_terminal(app.panel())
        } else {
            None
        };
        for (resource, child) in &mut self.children {
            if captured.map(|t| t.resource) != Some(*resource) {
                child.reset_prefix();
            }
        }
    }

    pub fn controls_window(&self, app: &App, source: u64) -> bool {
        self.hits.controls_window(app, source)
    }

    pub fn navigate(&self, app: &App, direction: Direction) -> Option<Command> {
        self.hits.navigate(app, direction)
    }

    /// Take the wheel events that wait behind this one, so that a slow frame
    /// never leaves a line of them scrolling after the hand has stopped.
    fn wheel(&mut self, event: &Event) -> Option<Command> {
        let commands = self.hits.wheel(event)?;
        let mut steps = 1;
        while steps < commands.len() && self.next_input.is_none() {
            match self.inputs.try_recv() {
                // The same position also means the same view.
                Ok(Input::Event(id, next)) if next == *event && self.screen.is_latest(id) => {
                    steps += 1;
                }
                Ok(other) => self.next_input = Some(other),
                Err(_) => break,
            }
        }
        commands.get(steps - 1).cloned()
    }

    fn scroll_step(&mut self, app: &App) -> Option<Command> {
        let mut motion = self.motion.take()?;
        if app.mode() != Mode::Normal
            || app.float().is_some()
            || app.terminal().is_some()
            || app.panel() != motion.window
            || app.current()?.id != motion.session
        {
            return None;
        }
        let cmd = input::binding_command(app, &self.hits, motion.binding)?;
        if motion.remaining > 1 {
            motion.remaining -= 1;
            motion.due = Instant::now() + SCROLL_FRAME;
            self.motion = Some(motion);
        }
        Some(cmd)
    }

    /// None requests a redraw for a local change (another size or cursor movement).
    pub async fn next_command(&mut self, app: &mut App) -> Option<Command> {
        loop {
            // Keep the deadline across iterations of the host's select loop.
            // Streaming messages must neither postpone nor reveal a preview.
            if self.hits.overlay.is_some() && self.pending.prefix().is_empty() {
                return None;
            }
            // A failed page leaves the revision unchanged. Wait for an explicit
            // scroll to retry instead of issuing another request every frame.
            if self.is_attached()
                && let Some(
                    command @ Command::FillHistory {
                        session, revision, ..
                    },
                ) = self.hits.fill_history.take()
                && self.last_fill != Some((session, revision))
            {
                self.last_fill = Some((session, revision));
                return Some(command);
            }
            let target = self.is_attached().then(|| app.prefetch_target()).flatten();
            if self.prefetch.map(|(id, _)| id) != target {
                self.prefetch =
                    target.map(|id| (id, Instant::now() + std::time::Duration::from_millis(150)));
            }
            let deadline = self.insert_deadline(app);
            if deadline.is_some_and(|at| at <= Instant::now()) {
                return self.flush_insert(app);
            }
            let mut event = if let Some(event) = self.deferred.pop_front() {
                event
            } else {
                let input = if let Some(input) = self.next_input.take() {
                    input
                } else {
                    tokio::select! {
                        biased;
                        input = self.inputs.recv() => match input {
                            Some(input) => input,
                            None => pending().await, // Nobody else can attach.
                        },
                        _ = sleep_until(deadline.unwrap_or_else(Instant::now)),
                            if deadline.is_some() => return self.flush_insert(app),
                        _ = sleep_until(self.motion.as_ref().map_or_else(Instant::now, |m| m.due)),
                            if self.motion.is_some() => return self.scroll_step(app),
                        _ = sleep_until(self.prefetch.map_or_else(Instant::now, |(_, at)| at)),
                            if self.prefetch.is_some() =>
                        {
                            return Some(Command::Prefetch(self.prefetch.take().unwrap().0));
                        }
                        _ = sleep_until(self.hits.redraw_at.unwrap_or_else(Instant::now)),
                            if self.hits.redraw_at.is_some() => {
                                self.hits.redraw_at = None;
                                return None;
                            }
                        _ = sleep_until(self.preview_at.unwrap_or_else(Instant::now)),
                            if self.preview_at.is_some() =>
                        {
                            self.preview_at = None;
                            return None;
                        }
                    }
                };
                if self.insert.is_some()
                    && !matches!(&input, Input::Event(id, _) if self.screen.is_latest(*id))
                {
                    self.next_input = Some(input);
                    return self.flush_insert(app);
                }
                if !matches!(&input, Input::Event(_, Event::Key(k)) if k.kind == KeyEventKind::Release)
                    && !matches!(&input, Input::Event(_, Event::Mouse(m)) if m.kind == MouseEventKind::Moved)
                {
                    self.motion = None;
                }
                match input {
                    Input::Attach(id, mut view) => {
                        self.cancel_prefix();
                        if let Some(notice) = view.notice.take() {
                            app.notify(notice);
                        }
                        self.screen.attach(id, view);
                        return None;
                    }
                    Input::Detach(id) => {
                        if self.screen.is_latest(id) {
                            self.cancel_prefix();
                        }
                        self.screen.detach(id);
                        return None;
                    }
                    Input::Event(id, event) => {
                        let switched = !self.screen.is_latest(id);
                        let accepted = self.screen.accept(id, event);
                        if switched && self.screen.is_latest(id) {
                            self.cancel_prefix();
                        }
                        match accepted {
                            (event, true) => {
                                self.deferred.extend(event);
                                return None;
                            }
                            (Some(event), false) => event,
                            (None, false) => continue,
                        }
                    }
                }
            };
            match self.insert_input(app, &mut event) {
                PrefixInput::Forward => {}
                PrefixInput::Consumed => continue,
                PrefixInput::Redraw => return None,
                PrefixInput::Run(binding) => {
                    return input::binding_command(app, &self.hits, binding);
                }
            }
            if app.float().is_none()
                && matches!(&event, Event::Key(key) if key.code == KeyCode::F(12)
                && key.modifiers.is_empty() && key.kind != KeyEventKind::Release)
            {
                self.cancel_prefix();
                for child in self.children.values_mut() {
                    child.reset_prefix();
                }
                return Some(Command::ToggleTerminal);
            }
            // Dismiss a preview without activating a hidden control or PTY.
            if self.hits.over_overlay(&event) {
                if !matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Moved) {
                    self.cancel_prefix();
                    return None;
                }
                continue;
            }
            match self.global_input(app, &event) {
                PrefixInput::Forward => {}
                PrefixInput::Consumed => continue,
                PrefixInput::Redraw => return None,
                PrefixInput::Run(binding) => {
                    return input::binding_command(app, &self.hits, binding);
                }
            }
            if let Some(float) = app.float() {
                let dialog = self.hits.dialog.as_ref();
                match float::event(
                    float,
                    dialog,
                    &mut self.float_keys,
                    &mut self.editors,
                    &event,
                ) {
                    float::Reply::Command(command) => return Some(command),
                    float::Reply::Redraw => return None,
                    float::Reply::Ignored => continue,
                }
            }
            if let Some(menu) = &self.hits.completion
                && self.hits.vim == Some(app.panel())
                && app.mode() == Mode::Insert
                && let Some(draft) = app.current()
            {
                if let Some(action) = menu.action(&event, &draft.draft) {
                    let text = self.editors.vim(app)?.complete(action)?;
                    return Some(Command::SetDraft {
                        session: draft.id,
                        text,
                    });
                }
                // Do not pass mouse events through to the covered pane.
                if menu.contains(&event) {
                    continue;
                }
            }
            let target = if let Some(live) = app.terminal() {
                Some((live, Command::ToggleTerminal))
            } else {
                self.hits
                    .terminal_event(app, &mut event)
                    .and_then(|id| app.window_terminal(id))
                    .map(|live| (live, Command::Normal))
            };
            if let Some((live, leave)) = target {
                self.cancel_prefix();
                let Some(child) = self.children.get_mut(&live.resource) else {
                    return Some(leave);
                };
                match child.input(&event) {
                    terminal::Action::Hide => return Some(leave),
                    terminal::Action::Redraw => return None,
                    _ => continue,
                }
            }
            if self.hits.vim == Some(app.panel())
                && self.pending.prefix().is_empty()
                && let Some(editor) = self.editors.vim(app)
                && let Some(edit) = editor.handle(app, &self.hits, &event)
            {
                return match edit {
                    Edit::Changed(cmd) => Some(cmd),
                    Edit::Cursor => None,
                };
            }
            let previous = self.pending.prefix().len();
            let cmd = input::resolve(app, &self.hits, &mut self.pending, &event, |binding| {
                let cmd = input::binding_command(app, &self.hits, binding)?;
                if matches!(binding, Binding::ScrollUp | Binding::ScrollDown)
                    && let Command::Read {
                        window, session, ..
                    } = &cmd
                {
                    self.motion = Some(ScrollMotion {
                        window: *window,
                        session: *session,
                        binding,
                        remaining: 2,
                        due: Instant::now() + SCROLL_FRAME,
                    });
                }
                Some(cmd)
            });
            let cmd = self.wheel(&event).or(cmd);
            if self.update_preview(previous) || cmd.is_some() {
                return cmd;
            }
            match self.editors.edit(app, &event) {
                Some(Edit::Changed(cmd)) => return Some(cmd),
                Some(Edit::Cursor) => return None,
                None => continue,
            }
        }
    }
}

#[cfg(test)]
mod prefix_tests;

#[cfg(test)]
mod prefetch_tests {
    use super::*;
    use naive_client::{ConversationRef, ItemId, SavedState};
    use std::time::Duration;

    #[tokio::test]
    async fn only_the_session_under_a_resting_cursor_is_requested() {
        let mut app = App::default();
        for path in ["/one", "/two", "/three"] {
            app.open(path.into());
        }
        let mut state: SavedState = app.saved_state();
        for (i, session) in state.sessions.iter_mut().enumerate() {
            session.conversation = Some(ConversationRef {
                provider: "test".into(),
                native_id: i.to_string(),
            });
        }
        let (mut app, _) = App::restore(state);
        let panel = app.panels.list("sessions", "Sessions".into(), None, false);
        app.dispatch(Command::FocusPanel(panel));
        let (tx, rx) = mpsc::channel(1);
        let mut tui = Tui::new(rx);
        let (close, _closed) = tokio::sync::oneshot::channel();
        tx.try_send(Input::Attach(
            1,
            View {
                size: ratatui::layout::Size::new(100, 30),
                directory: "/".into(),
                notice: None,
                close,
            },
        ))
        .ok()
        .unwrap();
        assert_eq!(tui.next_command(&mut app).await, None);
        for i in [1, 2] {
            app.dispatch(Command::SelectItem(panel, ItemId::Integer(i)));
            assert!(
                tokio::time::timeout(Duration::from_millis(15), tui.next_command(&mut app))
                    .await
                    .is_err()
            );
        }
        let command = tokio::time::timeout(Duration::from_secs(2), tui.next_command(&mut app))
            .await
            .unwrap();
        assert_eq!(command, Some(Command::Prefetch(app.sessions()[1].id)));
    }
}
