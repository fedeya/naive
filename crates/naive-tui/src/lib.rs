//! Ratatui frontend. Terminal events and cursor state stay inside this crate.
mod console;
mod decoration;
mod document;
mod editor;
mod float;
mod graphics;
mod input;
mod insert;
mod palette;
mod screen;
mod selection;
mod terminal;
pub use console::{Console, Events, copy};
pub use graphics::NativeImage;
#[cfg(test)]
use naive_vt::Responder;
pub use screen::{ClientId, Farewell, Input, Painter, Picture, View};
use terminal::SharedTitle;
pub use terminal::{TerminalCommand, TerminalOutput};
mod view;
mod widgets;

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

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use naive_client::{
    App, Binding, Command, Direction, Mode, PendingKeys, ResourceId, SessionId, TerminalEvent,
    TerminalPlacement, TerminalSpec, WindowId,
};
use ratatui::layout::Position;

use editor::{Edit, Editors};
use input::{Dispatch, Hits};

pub use naive_ui::Appearance;

enum PrefixInput {
    Forward,
    Consumed,
    Redraw,
    Run(Binding),
}

enum EventStep {
    Event(Event),
    Continue,
    Return(Option<Command>),
}

type Child = std::rc::Rc<std::cell::RefCell<terminal::Terminal>>;

#[derive(Default)]
struct Terminals {
    children: HashMap<ResourceId, Child>,
    attaching: HashMap<ResourceId, Vec<Event>>,
    scroll: HashMap<ResourceId, u64>,
    titles: HashMap<ResourceId, SharedTitle>,
    poll_at: Option<Instant>,
    polled: Vec<ResourceId>,
    polls: tokio::task::JoinSet<Vec<(ResourceId, Option<String>)>>,
}

impl Terminals {
    async fn title_changed(&mut self, visible: &[ResourceId]) {
        loop {
            if self.polls.is_empty() {
                if let Some(at) = self.poll_at
                    && self.polled == visible
                {
                    sleep_until(at).await;
                } else {
                    self.polled.clear();
                    self.polled.extend_from_slice(visible);
                }
                let hosts: Vec<_> = visible
                    .iter()
                    .filter_map(|id| Some((*id, self.children.get(id)?.borrow().local_host()?)))
                    .collect();
                self.poll_at = Some(Instant::now() + Duration::from_secs(1));
                self.polls.spawn_blocking(move || {
                    hosts
                        .into_iter()
                        .filter_map(|(id, host)| Some((id, host.upgrade()?.foreground_process())))
                        .collect()
                });
            }
            let Some(Ok(titles)) = self.polls.join_next().await else {
                continue;
            };
            let mut changed = false;
            for (id, process) in titles {
                let Some(child) = self.children.get(&id) else {
                    continue;
                };
                let child = child.borrow();
                let osc = child.osc_title();
                let title = self.titles.entry(id).or_default();
                changed |= visible.contains(&id)
                    && title.process.as_deref().unwrap_or(osc) != process.as_deref().unwrap_or(osc);
                title.process = process;
            }
            if changed {
                return;
            }
        }
    }
}

#[derive(Default)]
struct PointerState {
    dragging: Option<naive_client::PanelId>,
    divider: Option<naive_client::Divider>,
    press: Option<selection::Gesture>,
}

#[derive(Default)]
struct InputState {
    deferred: VecDeque<Event>,
    insert: Option<insert::Pending>,
    next_input: Option<Input>,
    pending: PendingKeys,
    terminal_keys: Vec<String>,
    terminal_events: Vec<Event>,
    terminal_owner: Option<ResourceId>,
    float_keys: float::Pending,
    preview_at: Option<Instant>,
    repeat_until: Option<Instant>,
}

pub struct Tui {
    pub appearance: Appearance,
    screen: screen::Screen,
    inputs: mpsc::Receiver<Input>,
    input: InputState,
    hits: Hits,
    terminals: Terminals,
    pointer: PointerState,
    focused: bool,
    last_fill: Option<(SessionId, u64)>,
    prefetch: Option<(SessionId, Instant)>,
    editors: Editors,
}

impl Tui {
    pub fn new(inputs: mpsc::Receiver<Input>) -> Self {
        Self {
            appearance: Appearance::default(),
            screen: screen::Screen::new(),
            inputs,
            input: InputState::default(),
            hits: Hits::default(),
            terminals: Terminals::default(),
            pointer: PointerState::default(),
            focused: true,
            last_fill: None,
            prefetch: None,
            editors: Editors::default(),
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

    /// Reach the terminal of whoever sent the latest input, also over SSH.
    pub fn copy(&self, text: String) -> Result<(), &'static str> {
        let view = self.screen.latest().ok_or("no terminal is attached")?;
        let sent = view.clipboard.try_send(text);
        sent.map_err(|_| "the terminal is busy")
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
        let bounds = match app.show_terminal(spec.clone(), placement) {
            Ok(bounds) => bounds,
            Err(message) => {
                app.notify(message.into());
                return;
            }
        };
        let resource = app.terminals()[0].resource;
        if let std::collections::hash_map::Entry::Vacant(entry) =
            self.terminals.children.entry(resource)
        {
            let ResourceId::Terminal(id) = resource else {
                unreachable!()
            };
            let size = bounds.map_or_else(
                || ratatui::layout::Size::new(size.width, size.height.saturating_sub(1)),
                |area| ratatui::layout::Size::new(area.width, area.height),
            );
            let cell = self.screen.cell();
            match terminal::Terminal::spawn(&spec, size, tx, id, socket, cell) {
                Ok(child) => {
                    app.set_foreground(resource, child.watch());
                    entry.insert(child.bind(app, resource));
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

    pub fn terminal_colors(workspace: &impl naive_ui::Workspace) -> [Option<[u8; 3]>; 2] {
        let theme = workspace.theme();
        [
            theme.styles.get("text").and_then(|p| p.fg),
            theme.styles.get("base").and_then(|p| p.bg),
        ]
    }

    pub fn terminal_process(&mut self, app: &mut App, id: u64, title: String) {
        let resource = ResourceId::Terminal(id);
        let name = (!title.is_empty()).then_some(title);
        self.terminals.titles.entry(resource).or_default().process = name.clone();
        app.set_foreground(
            resource,
            naive_client::Foreground::new(move || name.clone()),
        );
    }

    pub fn awaiting_terminal(&self, app: &App) -> bool {
        Self::captured(app).is_some_and(|id| {
            !self.terminals.children.contains_key(&id)
                && app
                    .window_terminal(app.panel())
                    .is_some_and(|t| t.spec.host.is_none())
        })
    }

    pub fn begin_terminal_attach(&mut self, id: u64) {
        self.terminals
            .attaching
            .insert(ResourceId::Terminal(id), Vec::new());
    }

    pub fn terminal_attached(&self, id: u64) -> bool {
        self.terminals
            .children
            .contains_key(&ResourceId::Terminal(id))
    }

    pub fn close_terminal(&self, id: u64) {
        if let Some(child) = self.terminals.children.get(&ResourceId::Terminal(id)) {
            child.borrow().close();
        }
    }

    pub fn detach_terminal(&mut self, id: u64) {
        let resource = ResourceId::Terminal(id);
        self.terminals.attaching.remove(&resource);
        if let Some(child) = self.terminals.children.remove(&resource) {
            let child = child.borrow();
            let title = self.terminals.titles.entry(resource).or_default();
            child.osc_title().clone_into(&mut title.detached_osc);
            if let Some(offset) = child.viewport_offset() {
                self.terminals.scroll.insert(resource, offset);
            } else {
                self.terminals.scroll.remove(&resource);
            }
        }
    }

    pub fn terminal_size(&self) -> naive_pty::PtySize {
        terminal::content_size(self.screen.size(), true, self.screen.cell())
    }

    pub fn attach_terminal(
        &mut self,
        app: &mut App,
        id: u64,
        size: naive_pty::PtySize,
        tx: mpsc::UnboundedSender<TerminalCommand>,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        let resource = ResourceId::Terminal(id);
        let input = self
            .terminals
            .attaching
            .remove(&resource)
            .unwrap_or_default();
        let mut child = terminal::Terminal::shared(id, size, tx, bytes)?;
        if let Some(title) = self.terminals.titles.get_mut(&resource) {
            title.detached_osc.clear();
        }
        let saved = self.terminals.scroll.remove(&resource);
        if let Some(old) = self.terminals.children.get(&resource) {
            child.resume_view(&old.borrow());
        } else if let Some(offset) = saved {
            child.restore_viewport(offset);
        }
        for event in input {
            child.input(&event);
        }
        self.terminals
            .children
            .insert(resource, child.bind(app, resource));
        Ok(())
    }

    pub fn resize_terminal(&mut self, id: u64, size: naive_pty::PtySize) -> std::io::Result<()> {
        if let Some(child) = self.terminals.children.get_mut(&ResourceId::Terminal(id)) {
            child.borrow_mut().resize_grid(size)?;
        }
        Ok(())
    }

    pub fn feed_terminal(&mut self, app: &mut App, id: u64, bytes: Vec<u8>) -> bool {
        self.terminal_output(app, TerminalOutput { id, bytes })
    }

    pub fn terminal_output(&mut self, app: &mut App, output: TerminalOutput) -> bool {
        let resource = ResourceId::Terminal(output.id);
        let active = app.terminal_visible(resource);
        if output.bytes.is_empty() {
            self.terminals.attaching.remove(&resource);
            self.terminals.children.remove(&resource);
            self.terminals.scroll.remove(&resource);
            self.terminals.titles.remove(&resource);
            app.terminal_exited(resource);
            if active {
                app.notify("Terminal closed".into());
            }
            return true;
        }
        if let Some(child) = self.terminals.children.get_mut(&resource) {
            let mut child = child.borrow_mut();
            child.process(&output.bytes, active);
            return active || child.screen_read;
        }
        active
    }

    /// Bells and notifications from programs since the last call.
    pub fn terminal_events(&mut self, app: &App) -> Vec<TerminalEvent> {
        let mut events = Vec::new();
        for (resource, child) in &mut self.terminals.children {
            let mut child = child.borrow_mut();
            events.extend(child.take_alerts().into_iter().map(|alert| TerminalEvent {
                terminal: *resource,
                visible: app.terminal_visible(*resource),
                focused: child.focused(),
                alert,
            }));
        }
        events
    }

    /// The program that receives the keyboard.
    fn captured(app: &App) -> Option<ResourceId> {
        if app.float().is_some() {
            None
        } else if app.mode() == Mode::Terminal {
            app.window_terminal(app.panel()).map(|t| t.resource)
        } else {
            None
        }
    }

    fn focus_terminals(&mut self, app: &App) {
        let captured = Self::captured(app).filter(|_| self.focused && self.is_attached());
        for (resource, child) in &mut self.terminals.children {
            child.borrow_mut().focus(captured == Some(*resource));
        }
    }

    fn reset_input(&mut self) {
        self.cancel_prefix();
        self.clear_terminal_keys();
        self.input.repeat_until = None;
        self.pointer.press = None;
        self.pointer.divider = None;
        self.pointer.dragging = None;
    }

    fn cancel_prefix(&mut self) {
        self.input.pending.clear();
        self.input.preview_at = None;
    }

    fn update_preview(&mut self, previous: usize) -> bool {
        let current = self.input.pending.prefix().len();
        if current == 0 {
            self.input.preview_at = None;
            return self.hits.prefix_visible;
        }
        if previous == 0 && !self.appearance.key_preview_delay.is_zero() {
            self.input.preview_at = Some(Instant::now() + self.appearance.key_preview_delay);
        }
        current != previous && self.input.preview_at.is_none()
    }

    fn repeat_input(&mut self, app: &App, event: &Event) -> Option<Binding> {
        match event {
            Event::Key(k) if k.kind == KeyEventKind::Release => return None,
            Event::Mouse(m) if m.kind == MouseEventKind::Moved => return None,
            _ => {}
        }
        let repeating = self
            .input
            .repeat_until
            .take()
            .is_some_and(|end| Instant::now() < end);
        let first =
            self.input.pending.is_global() && self.input.pending.prefix().chars().count() == 1;
        if !repeating && !first {
            return None;
        }
        let Event::Key(key) = event else { return None };
        let KeyCode::Char(ch) = key.code else {
            return None;
        };
        if !(key.modifiers - KeyModifiers::SHIFT).is_empty()
            && (!first || key.modifiers != KeyModifiers::CONTROL || Some(ch) == app.keymap.prefix)
        {
            return None;
        }
        let (binding, ms) = app.keymap.repeatable(ch)?;
        self.cancel_prefix();
        self.input.repeat_until = Some(Instant::now() + Duration::from_millis(ms.into()));
        Some(binding)
    }

    /// Resolve before dialogs, editors and terminals. The original recipient
    /// keeps focus until the action itself changes it.
    fn global_input(&mut self, app: &App, event: &Event) -> PrefixInput {
        use PrefixInput::*;
        let key = match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => return Consumed,
            Event::Key(key) => key,
            Event::Mouse(m)
                if self.input.pending.is_global() && m.kind == MouseEventKind::Moved =>
            {
                return Consumed;
            }
            _ => {
                if self.input.pending.is_global() {
                    self.cancel_prefix();
                }
                return Forward;
            }
        };
        let chord = key.modifiers == KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char(c) if Some(c) == app.keymap.prefix);
        let ch = if !self.input.pending.is_global() {
            if !chord {
                return Forward;
            }
            self.cancel_prefix();
            self.input.float_keys = float::Pending::default();
            self.clear_terminal_keys();
            self.input.pending.start_global(&app.keymap);
            return if self.update_preview(0) {
                Redraw
            } else {
                Consumed
            };
        } else if chord && self.input.pending.prefix().chars().count() == 1 {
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

        let previous = self.input.pending.prefix().len();
        let binding = self.input.pending.push(&app.keymap, ch);
        let redraw = self.update_preview(previous);
        match binding {
            Some(action) => Run(action),
            None if redraw => Redraw,
            None => Consumed,
        }
    }

    pub fn prune_terminals(&mut self, app: &App) {
        let live = |resource: &ResourceId| {
            self.terminals.children.contains_key(resource)
                || self.terminals.attaching.contains_key(resource)
                || app.terminals().iter().any(|t| t.resource == *resource)
        };
        self.terminals.titles.retain(|id, _| live(id));
        self.terminals.scroll.retain(|id, _| live(id));
    }

    pub fn draw(&mut self, app: &mut App, workspace: &mut impl naive_ui::Workspace) {
        self.prune_terminals(app);
        self.hits.redraw_at = None;
        workspace.set_focus(app, self.is_attached().then_some(self.focused));
        if self.screen.is_empty() {
            self.reset_input();
            self.hits.local_titles.clear();
            self.hits.prefix_visible = false;
            self.focus_terminals(app);
            return;
        }
        if !self.input.pending.is_global() && (app.mode() != Mode::Normal || app.float().is_some())
        {
            self.cancel_prefix();
            self.hits.prefix_visible = false;
        }
        let cell = self.screen.cell();
        workspace.set_cell(cell);
        let shared = self.screen.shares_cells();
        let has_graphics = self.screen.has_graphics();
        for child in self.terminals.children.values_mut() {
            let mut child = child.borrow_mut();
            child.screen_read = false;
            child.set_cell(cell, shared);
        }
        self.screen.draw(|frame| {
            self.hits = view::render(
                frame,
                app,
                &mut self.editors,
                view::Options {
                    appearance: self.appearance,
                    document_drag: self
                        .pointer
                        .press
                        .as_ref()
                        .and_then(selection::Gesture::active_document),
                },
                workspace,
                &mut self.terminals.children,
                &self.terminals.titles,
            );
            self.input.pending.cancel_unfocused(app.panel());
            self.editors.cancel_unfocused(app, &self.hits.vim);
            if self.pointer.press.is_some()
                && let Some(dialog) = &mut self.hits.dialog
                && let [strip] = dialog.graphics.as_mut_slice()
            {
                strip.flush_samples(frame.buffer_mut());
            }
            self.pointer.press.take_if(|press| !press.valid(&self.hits));
            if let Some(press) = &self.pointer.press {
                press.draw(
                    &self.hits,
                    frame.buffer_mut(),
                    &palette::Palette(workspace.theme()),
                );
            }
            let draft = self.hits.vim.contains(&app.panel());
            let text_hint = if draft {
                self.editors
                    .vim(app)
                    .and_then(|v| v.hint().map(|(p, o)| (p, o, v.visual())))
            } else {
                self.input
                    .pending
                    .hint()
                    .map(|(p, o)| (p, o, app.visual_selection()))
            };
            let prefix = if self.input.preview_at.is_some() {
                None
            } else if let Some((prefix, o, x)) = &text_hint {
                (!prefix.is_empty()).then_some(naive_ui::KeyPreview {
                    prefix,
                    global: false,
                    text_mode: Some(if *o {
                        "o"
                    } else if *x {
                        "x"
                    } else {
                        "n"
                    }),
                })
            } else if !self.input.pending.prefix().is_empty() {
                Some(naive_ui::KeyPreview {
                    prefix: self.input.pending.prefix(),
                    global: self.input.pending.is_global(),
                    text_mode: None,
                })
            } else {
                None
            };
            let mut graphics = std::mem::take(match &mut self.hits.dialog {
                Some(dialog) => &mut dialog.graphics,
                None => &mut self.hits.graphics,
            });
            let mut covered = Vec::new();
            let area = frame.area();
            let (views, delay) = workspace.passive_floats(app, area.width, area.height, prefix);
            if let Some(delay) = delay {
                self.hits.redraw_after(delay);
            }
            self.hits.prefix_visible = prefix.is_some() && !views.is_empty();
            let palette = palette::Palette(workspace.theme());
            if !views.is_empty()
                && let [strip] = graphics.as_mut_slice()
            {
                strip.flush_samples(frame.buffer_mut());
            }
            for view in views {
                let mut layer = float::draw(
                    frame,
                    float::Layer::Passive(&mut self.hits.passive),
                    &view,
                    &mut self.editors,
                    &palette,
                );
                covered.extend(graphics.extract_if(.., |strip| strip.area.intersects(layer.area)));
                graphics.append(&mut layer.graphics);
                self.hits.passive_views.push(layer);
            }
            let keys = app.mode() == Mode::Terminal && app.float().is_none();
            covered.retain(graphics::Strip::keep_when_covered);
            graphics::resolve(&mut graphics, has_graphics, |visible| {
                workspace.resolve_graphics(app, visible);
            });
            let shape = self.hits.cursor_shape.filter(|_| keys);
            screen::Extras {
                terminal_keys: keys,
                cursor_shape: shape,
                decorations: std::mem::take(&mut self.hits.decorations),
                graphics,
                covered,
            }
        });
        let captured = Self::captured(app);
        if captured != self.input.terminal_owner {
            self.clear_terminal_keys();
        }
        self.focus_terminals(app);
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
        while steps < commands.len() && self.input.next_input.is_none() {
            match self.inputs.try_recv() {
                Ok(Input::Event(id, next)) if next == *event && self.screen.is_latest(id) => {
                    steps += 1;
                }
                Ok(other) => self.input.next_input = Some(other),
                Err(_) => break,
            }
        }
        commands.get(steps - 1).cloned()
    }

    /// Start following the left button. Return whether the click has to wait.
    fn press(&mut self, app: &App, event: &Event) -> bool {
        let Event::Mouse(mouse) = event else {
            return false;
        };
        if mouse.kind != MouseEventKind::Down(MouseButton::Left)
            || self
                .hits
                .passive_click(Position::new(mouse.column, mouse.row))
                .is_some()
        {
            return false;
        }
        let point = Position::new(mouse.column, mouse.row);
        if app.float().is_none()
            && let Some(divider) = app.divider_at(point.x, point.y)
        {
            self.pointer.divider = Some(divider);
            return true;
        }
        let Some(region) = self.hits.text_region(point) else {
            return false;
        };
        let dialog = self.hits.dialog.is_some();
        let captured =
            Self::captured(app).filter(|_| self.hits.panel_at(point) == Some(app.panel()));
        if let Some(child) = captured.and_then(|resource| self.terminals.children.get(&resource))
            && child.borrow().tracks_mouse()
        {
            return false;
        }
        let mut click = if dialog || captured.is_some() {
            None
        } else {
            if self.hits.vim.contains(&app.panel())
                && let Some(editor) = self.editors.vim(app)
            {
                editor.cancel();
            }
            input::command(app, &self.hits, &mut self.input.pending, event)
        };
        if let Some(gesture) = selection::Gesture::document(&self.hits, point, region, &mut click) {
            self.pointer.press = Some(gesture);
            return true;
        }
        let pictures = self.screen.pictures();
        let picture = pictures.borrow();
        let lines = if dialog { &[][..] } else { &self.hits.lines };
        let mut press = selection::Press::new(point, region, click, picture.buffer(), lines);
        press.uncover(&self.hits.passive);
        self.pointer.press = Some(selection::Gesture::Screen(press));
        !dialog
    }

    pub fn scroll_terminal(
        &mut self,
        app: &App,
        id: naive_client::PanelId,
        scroll: naive_client::TerminalScroll,
    ) {
        if let Some(live) = app.window_terminal(id)
            && let Some(child) = self.terminals.children.get_mut(&live.resource)
        {
            child.borrow_mut().scroll(scroll);
        }
    }

    /// None requests a redraw for a local change (another size or cursor movement).
    pub async fn next_command(&mut self, app: &mut App) -> Option<Command> {
        match self.next_input_command(app).await {
            Some(Command::ScrollTerminal(id, scroll)) => {
                self.scroll_terminal(app, id, scroll);
                None
            }
            command => command,
        }
    }

    async fn next_input_command(&mut self, app: &mut App) -> Option<Command> {
        loop {
            if let Dispatch::Return(cmd) = self.take_pending_work(app) {
                return cmd;
            }
            let mut event = match self.next_event(app).await {
                EventStep::Event(event) => event,
                EventStep::Continue => continue,
                EventStep::Return(cmd) => return cmd,
            };
            match self.dispatch_pre_terminal(app, &mut event) {
                Dispatch::Forward => {}
                Dispatch::Continue => continue,
                Dispatch::Return(cmd) => return cmd,
            }
            let event = match self.handle_terminal(app, event) {
                EventStep::Event(event) => event,
                EventStep::Continue => continue,
                EventStep::Return(cmd) => return cmd,
            };
            if let Dispatch::Return(cmd) = self.handle_editor_or_keymap(app, event) {
                return cmd;
            }
        }
    }

    fn take_pending_work(&mut self, app: &mut App) -> Dispatch {
        if app.mode() == Mode::Normal && app.float().is_none() {
            if let Some(ch) = self.input.pending.queued() {
                return Dispatch::Return(
                    self.input
                        .pending
                        .push_for(app, ch, |b| input::binding_command(app, &self.hits, b)),
                );
            }
            if self.hits.vim.contains(&app.panel())
                && let Some(editor) = self.editors.vim(app)
                && let Some(ch) = editor.queued()
            {
                let event = Event::Key(crossterm::event::KeyEvent::from(KeyCode::Char(ch)));
                return Dispatch::Return(match editor.handle(app, &self.hits, &event) {
                    Some(Edit::Changed(cmd)) => Some(cmd),
                    _ => None,
                });
            }
        }
        if self.hits.prefix_visible
            && self.input.pending.prefix().is_empty()
            && !self.editors.vim(app).is_some_and(|v| v.hint().is_some())
        {
            return Dispatch::Return(None);
        }
        if self.is_attached()
            && let Some(
                command @ Command::FillHistory {
                    session, revision, ..
                },
            ) = self.hits.fill_history.take()
            && self.last_fill != Some((session, revision))
        {
            self.last_fill = Some((session, revision));
            return Dispatch::Return(Some(command));
        }
        let target = self.is_attached().then(|| app.prefetch_target()).flatten();
        if self.prefetch.map(|(id, _)| id) != target {
            self.prefetch = target.map(|id| (id, Instant::now() + Duration::from_millis(150)));
        }
        Dispatch::Forward
    }

    async fn next_event(&mut self, app: &mut App) -> EventStep {
        let deadline = self.insert_deadline(app);
        if deadline.is_some_and(|at| at <= Instant::now()) {
            return EventStep::Return(self.flush_insert(app));
        }
        if let Some(event) = self.input.deferred.pop_front() {
            return EventStep::Event(event);
        }
        let input = if let Some(input) = self.input.next_input.take() {
            input
        } else {
            tokio::select! {
                biased;
                input = self.inputs.recv() => match input {
                    Some(input) => input,
                    None => pending().await,
                },
                _ = self.terminals.title_changed(&self.hits.local_titles), if !self.hits.local_titles.is_empty() => return EventStep::Return(None),
                _ = sleep_until(deadline.unwrap_or_else(Instant::now)),
                    if deadline.is_some() => return EventStep::Return(self.flush_insert(app)),
                _ = sleep_until(self.prefetch.map_or_else(Instant::now, |(_, at)| at)),
                    if self.prefetch.is_some() =>
                {
                    return EventStep::Return(self.prefetch.take().map(|(id,_)| Command::Prefetch(id)));
                }
                _ = sleep_until(self.hits.redraw_at.unwrap_or_else(Instant::now)),
                    if self.hits.redraw_at.is_some() =>
                {
                    self.hits.redraw_at = None;
                    return EventStep::Return(None);
                }
                _ = sleep_until(self.input.preview_at.unwrap_or_else(Instant::now)),
                    if self.input.preview_at.is_some() =>
                {
                    self.input.preview_at = None;
                    return EventStep::Return(None);
                }
            }
        };
        if self.input.insert.is_some()
            && !matches!(&input, Input::Event(id, _) if self.screen.is_latest(*id))
        {
            self.input.next_input = Some(input);
            return EventStep::Return(self.flush_insert(app));
        }
        match input {
            Input::Attach(id, mut view) => {
                self.reset_input();
                if let Some(notice) = view.notice.take() {
                    app.notify(notice);
                }
                self.screen.attach(id, view);
                self.focused = true;
                EventStep::Return(None)
            }
            Input::Detach(id) => {
                if self.screen.is_latest(id) {
                    self.reset_input();
                }
                self.screen.detach(id);
                EventStep::Return(None)
            }
            Input::Cell(id, cell) => {
                if self.screen.set_cell(id, cell) {
                    EventStep::Return(None)
                } else {
                    EventStep::Continue
                }
            }
            Input::Event(id, event) => {
                let switched = !self.screen.is_latest(id);
                let cell = self.screen.cell();
                let (event, resized) = self.screen.accept(id, event);
                if switched && self.screen.is_latest(id) {
                    self.reset_input();
                }
                let remeasure = switched
                    && cell != self.screen.cell()
                    && self
                        .hits
                        .dialog
                        .as_ref()
                        .is_some_and(|dialog| dialog.has_image);
                match (event, resized || remeasure) {
                    (event, true) => {
                        self.input.deferred.extend(event);
                        EventStep::Return(None)
                    }
                    (Some(event), false) => EventStep::Event(event),
                    (None, false) => EventStep::Continue,
                }
            }
        }
    }

    fn dispatch_pre_terminal(&mut self, app: &App, event: &mut Event) -> Dispatch {
        let step = self.handle_drag_or_selection(app, event);
        if !matches!(step, Dispatch::Forward) {
            return step;
        }
        let step = self.handle_focus_and_shortcuts(app, event);
        if !matches!(step, Dispatch::Forward) {
            return step;
        }
        let step = self.handle_passive_float(app, event);
        if !matches!(step, Dispatch::Forward) {
            return step;
        }
        match self.global_input(app, event) {
            PrefixInput::Forward => {}
            PrefixInput::Consumed => return Dispatch::Continue,
            PrefixInput::Redraw => return Dispatch::Return(None),
            PrefixInput::Run(binding) => {
                return Dispatch::Return(input::binding_command(app, &self.hits, binding));
            }
        }
        if self.press(app, event) {
            return Dispatch::Continue;
        }
        self.handle_active_float(app, event)
    }

    fn handle_drag_or_selection(&mut self, app: &App, event: &Event) -> Dispatch {
        if let Some(divider) = self.pointer.divider.take()
            && app.float().is_none()
        {
            match event {
                Event::Mouse(m) if m.kind == MouseEventKind::Drag(MouseButton::Left) => {
                    self.pointer.divider = Some(divider);
                    return Dispatch::Return(Some(Command::Window(
                        naive_client::WindowAction::DragDivider(divider, m.column, m.row),
                    )));
                }
                Event::Mouse(m) if m.kind == MouseEventKind::Up(MouseButton::Left) => {
                    return Dispatch::Continue;
                }
                Event::Key(k) if k.kind == KeyEventKind::Release => {
                    self.pointer.divider = Some(divider);
                }
                _ => {}
            }
        }
        if let Some(mut press) = self.pointer.press.take() {
            use selection::Follow;
            match press.follow(event, &self.hits) {
                Follow::Dismiss => return Dispatch::Return(None),
                Follow::Forward => self.pointer.press = Some(press),
                Follow::Cancel => self.hits.redraw_after(Duration::ZERO),
                Follow::Consumed => {
                    self.pointer.press = Some(press);
                    return Dispatch::Continue;
                }
                Follow::Redraw => {
                    self.pointer.press = Some(press);
                    return Dispatch::Return(None);
                }
                Follow::Run(command) => return Dispatch::Return(Some(command)),
            }
        }
        Dispatch::Forward
    }

    fn handle_focus_and_shortcuts(&mut self, app: &App, event: &mut Event) -> Dispatch {
        match *event {
            Event::FocusGained | Event::FocusLost => {
                self.input.repeat_until = None;
                self.focused = *event == Event::FocusGained;
                self.focus_terminals(app);
                return Dispatch::Return(None);
            }
            Event::Key(_) | Event::Paste(_) if !self.focused => {
                self.focused = true;
                self.focus_terminals(app);
                self.hits.redraw_after(Duration::ZERO);
            }
            _ => {}
        }
        if let Some(binding) = self.repeat_input(app, event) {
            return Dispatch::Return(input::binding_command(app, &self.hits, binding));
        }
        match self.insert_input(app, event) {
            PrefixInput::Forward => {}
            PrefixInput::Consumed => return Dispatch::Continue,
            PrefixInput::Redraw => return Dispatch::Return(None),
            PrefixInput::Run(binding) => {
                return Dispatch::Return(input::binding_command(app, &self.hits, binding));
            }
        }
        if app.float().is_none()
            && app.mode() == Mode::Insert
            && let Event::Key(key) = event
            && key.kind != KeyEventKind::Release
            && matches!(key.code, KeyCode::F(_))
            && let Some(name) = float::canonical(key)
            && let Some(action) = app.keymap.insert_function(&name)
        {
            self.cancel_prefix();
            return Dispatch::Return(match action {
                naive_client::InsertAction::Escape => Some(Command::Normal),
                naive_client::InsertAction::Run(b) => input::binding_command(app, &self.hits, b),
            });
        }
        Dispatch::Forward
    }

    fn handle_passive_float(&mut self, app: &App, event: &Event) -> Dispatch {
        if let Event::Mouse(mouse) = event
            && self
                .hits
                .passive
                .iter()
                .any(|layer| layer.area.contains((mouse.column, mouse.row).into()))
        {
            if app.float().is_none()
                && let Some(command) = self.hits.passive_mouse(*mouse)
            {
                if self.input.pending.busy() {
                    self.cancel_prefix();
                }
                return Dispatch::Return(Some(command));
            }
            if self.input.pending.busy() && mouse.kind != MouseEventKind::Moved {
                self.cancel_prefix();
                return Dispatch::Return(None);
            }
            return Dispatch::Continue;
        }
        Dispatch::Forward
    }

    fn handle_active_float(&mut self, app: &App, event: &Event) -> Dispatch {
        let Some(float) = app.float() else {
            return Dispatch::Forward;
        };
        let dialog = self.hits.dialog.as_ref();
        match float::event(
            &app.keymap,
            float,
            dialog,
            &mut self.input.float_keys,
            &mut self.editors,
            event,
        ) {
            float::Reply::Command(command) => Dispatch::Return(Some(command)),
            float::Reply::Redraw => Dispatch::Return(None),
            float::Reply::Ignored => Dispatch::Continue,
        }
    }

    fn clear_terminal_keys(&mut self) {
        self.input.terminal_owner = None;
        self.input.terminal_keys.clear();
        self.input.terminal_events.clear();
    }

    fn replay_terminal_prefix(&mut self) {
        self.input.terminal_keys.clear();
        let Some(owner) = self.input.terminal_owner.take() else {
            return;
        };
        if let Some(child) = self.terminals.children.get(&owner) {
            let mut child = child.borrow_mut();
            for key in self.input.terminal_events.drain(..) {
                child.input(&key);
            }
        } else if let Some(input) = self.terminals.attaching.get_mut(&owner) {
            input.append(&mut self.input.terminal_events);
        } else {
            self.input.terminal_events.clear();
        }
    }

    fn handle_terminal(&mut self, app: &mut App, mut event: Event) -> EventStep {
        let owner = Self::captured(app);
        if self.input.terminal_owner != owner {
            self.clear_terminal_keys();
        }
        if owner.is_some()
            && let Event::Key(key) = &event
            && key.kind != KeyEventKind::Release
            && let Some(mut name) = input::mapping_name(key)
        {
            naive_client::Keymap::normalize_terminal_key(&mut name);
            self.input.terminal_keys.push(name);
            let mut matched = app.keymap.terminal_match(&self.input.terminal_keys);
            if matched == (false, None)
                && !self.input.terminal_events.is_empty()
                && let Some(last) = self.input.terminal_keys.pop()
            {
                self.replay_terminal_prefix();
                self.input.terminal_keys.push(last);
                matched = app.keymap.terminal_match(&self.input.terminal_keys);
            }
            let (partial, binding) = matched;
            if partial {
                self.input.terminal_owner = owner;
                self.input.terminal_events.push(event);
                return EventStep::Continue;
            }
            self.input.terminal_keys.clear();
            if let Some(binding) = binding {
                match naive_client::Keymap::resolve(app, binding) {
                    Ok(binding) => {
                        if let Some(command) =
                            binding.and_then(|b| input::binding_command(app, &self.hits, b))
                        {
                            self.clear_terminal_keys();
                            self.cancel_prefix();
                            return EventStep::Return(Some(command));
                        }
                    }
                    Err(error) => {
                        self.clear_terminal_keys();
                        app.notify(format!("Lua · {error}"));
                        return EventStep::Return(None);
                    }
                }
            }
        }
        if let Some(live) = self
            .hits
            .terminal_event(app, &mut event, &mut self.pointer.dragging)
            .and_then(|id| app.window_terminal(id))
        {
            self.cancel_prefix();
            if matches!(event, Event::Key(_) | Event::Paste(_)) {
                self.replay_terminal_prefix();
            }
            let Some(child) = self.terminals.children.get_mut(&live.resource) else {
                if live.spec.host.is_some() {
                    if let Some(input) = self.terminals.attaching.get_mut(&live.resource)
                        && matches!(event, Event::Key(_) | Event::Paste(_))
                    {
                        input.push(event);
                    }
                    return EventStep::Continue;
                }
                return EventStep::Return(Some(Command::Normal));
            };
            let mut child = child.borrow_mut();
            return match child.input(&event) {
                terminal::Action::Redraw => EventStep::Return(None),
                _ => EventStep::Continue,
            };
        }
        EventStep::Event(event)
    }

    fn handle_editor_or_keymap(&mut self, app: &mut App, mut event: Event) -> Dispatch {
        if let Event::Key(key) = &event
            && key.kind != KeyEventKind::Release
            && key.modifiers.is_empty()
            && app.mode() == Mode::Insert
            && let Some(action) = match key.code {
                KeyCode::Tab => Some(naive_client::InputAction::Control('\t')),
                KeyCode::Esc => Some(naive_client::InputAction::Control('\x1b')),
                KeyCode::Up => Some(naive_client::InputAction::Up),
                KeyCode::Down => Some(naive_client::InputAction::Down),
                _ => None,
            }
            && self.hits.controls.contains(&(app.panel(), action))
        {
            return Dispatch::Return(Some(Command::Input(app.panel(), action)));
        }
        if let Event::Key(key) = &mut event
            && key.code == KeyCode::Char('c')
            && key.modifiers == KeyModifiers::CONTROL
            && (app.mode() == Mode::Insert
                || app.visual_selection()
                || self.input.pending.busy()
                || (self.hits.vim.contains(&app.panel())
                    && self.editors.vim(app).is_some_and(|editor| editor.busy())))
        {
            key.code = KeyCode::Esc;
            key.modifiers = KeyModifiers::NONE;
        }
        if self.hits.vim.contains(&app.panel())
            && self.input.pending.prefix().is_empty()
            && let Some(editor) = self.editors.vim(app)
            && let Some(edit) = editor.handle(app, &self.hits, &event)
        {
            if editor.hint().is_some() && !self.appearance.key_preview_delay.is_zero() {
                self.input.preview_at = Some(Instant::now() + self.appearance.key_preview_delay);
            } else {
                self.input.preview_at = None;
            }
            return Dispatch::Return(match edit {
                Edit::Changed(cmd) => Some(cmd),
                Edit::Cursor => None,
            });
        }
        let previous = self.input.pending.prefix().len();
        let cmd = input::command(app, &self.hits, &mut self.input.pending, &event);
        let cmd = self.wheel(&event).or(cmd);
        if self.update_preview(previous) || cmd.is_some() {
            return Dispatch::Return(cmd);
        }
        match self.editors.edit(app, &event) {
            Some(Edit::Changed(cmd)) => Dispatch::Return(Some(cmd)),
            Some(Edit::Cursor) => Dispatch::Return(None),
            None => Dispatch::Continue,
        }
    }
}

#[cfg(feature = "test-support")]
pub mod test_support;

#[cfg(test)]
mod prefetch_tests {
    use super::*;
    use naive_client::{ConversationRef, SavedState};
    use std::time::Duration;

    #[tokio::test]
    async fn only_the_last_session_asked_for_is_requested() {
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
        let (tx, rx) = mpsc::channel(1);
        let mut tui = Tui::new(rx);
        let (close, _closed) = tokio::sync::oneshot::channel();
        tx.try_send(Input::Attach(
            1,
            View {
                size: ratatui::layout::Size::new(100, 30),
                cell: None,
                directory: "/".into(),
                notice: None,
                clipboard: mpsc::channel(1).0,
                close,
            },
        ))
        .ok()
        .unwrap();
        assert_eq!(tui.next_command(&mut app).await, None);
        for i in [0, 1] {
            let id = app.sessions()[i].id;
            app.set_prefetch(Some(id));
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

    struct TitleLayout {
        resource: ResourceId,
        panes: Vec<naive_ui::Pane>,
    }

    impl naive_ui::Workspace for TitleLayout {
        fn cover(&mut self, _app: &mut App) {}

        fn theme(&self) -> std::rc::Rc<naive_ui::Theme> {
            std::rc::Rc::new(naive_ui::Theme::default())
        }

        fn compose_with_titles(
            &mut self,
            _app: &mut App,
            width: u16,
            height: u16,
            _cursor: naive_ui::DraftCursor,
            _mode: naive_ui::EffectiveMode,
            title: &mut dyn FnMut(ResourceId) -> Option<String>,
        ) -> &[naive_ui::Pane] {
            let label = title(self.resource).unwrap_or_default();
            self.panes = vec![naive_ui::Pane {
                frame: None,
                id: _app.panels.prompt(),
                bounds: naive_ui::Bounds {
                    x: 0,
                    y: 0,
                    width,
                    height: 1.min(height),
                },
                content: naive_ui::PaneContent::Text(naive_ui::StyledText {
                    layout: Default::default(),
                    lines: vec![naive_ui::Line {
                        spans: vec![naive_ui::Span {
                            text: label,
                            style: String::new(),
                            background: None,
                            bold: false,
                            italic: false,
                        }],
                        background: None,
                        graphics: vec![],
                    }],
                    clickable: vec![false],
                    redraw_after: None,
                    dim_with: None,
                }),
            }];
            &self.panes
        }

        fn float(
            &mut self,
            _app: &mut App,
            _width: u16,
            _height: u16,
        ) -> Option<naive_ui::FloatView> {
            None
        }

        fn passive_floats(
            &mut self,
            _app: &mut App,
            _width: u16,
            _height: u16,
            _prefix: Option<naive_ui::KeyPreview>,
        ) -> (Vec<naive_ui::FloatView>, Option<Duration>) {
            (vec![], None)
        }
    }

    async fn shared_terminal() -> (App, Tui, TitleLayout) {
        let mut app = App::default();
        app.open("/work".into());
        let (tx, rx) = mpsc::channel(1);
        let mut tui = Tui::new(rx);
        let (close, _closed) = tokio::sync::oneshot::channel();
        tx.try_send(Input::Attach(
            1,
            View {
                size: ratatui::layout::Size::new(80, 24),
                cell: None,
                directory: "/".into(),
                notice: None,
                clipboard: mpsc::channel(1).0,
                close,
            },
        ))
        .ok()
        .unwrap();
        assert_eq!(tui.next_command(&mut app).await, None);

        app.register_terminal(
            7,
            TerminalSpec {
                host: None,
                cwd: "/work".into(),
                argv: vec!["sh".into()],
            },
        );
        let (cmd_tx, _cmd_rx) = mpsc::unbounded_channel();
        tui.attach_terminal(&mut app, 7, naive_pty::PtySize::default(), cmd_tx, &[])
            .unwrap();
        let layout = TitleLayout {
            resource: ResourceId::Terminal(7),
            panes: vec![],
        };
        (app, tui, layout)
    }

    impl TitleLayout {
        fn label(&mut self, app: &mut App, tui: &mut Tui) -> &str {
            tui.draw(app, self);
            assert!(tui.hits.redraw_at.is_none());
            &self.panes[0].text().unwrap().lines[0].spans[0].text
        }
    }

    #[tokio::test]
    async fn shared_terminal_title_tracks_process_across_detach_and_reattach() {
        let (mut app, mut tui, mut layout) = shared_terminal().await;
        tui.terminal_process(&mut app, 7, "vim".into());
        assert_eq!(layout.label(&mut app, &mut tui), "vim");
        tui.detach_terminal(7);
        assert_eq!(layout.label(&mut app, &mut tui), "vim");

        tui.terminal_process(&mut app, 7, "cargo".into());
        assert_eq!(app.terminals()[0].process().as_deref(), Some("cargo"));
        assert_eq!(layout.label(&mut app, &mut tui), "cargo");
        tui.attach_terminal(
            &mut app,
            7,
            tui.terminal_size(),
            mpsc::unbounded_channel().0,
            &[],
        )
        .unwrap();
        assert_eq!(layout.label(&mut app, &mut tui), "cargo");
        tui.feed_terminal(&mut app, 7, vec![]);
        assert!(app.terminals().is_empty());
        assert_eq!(layout.label(&mut app, &mut tui), "");
    }

    #[tokio::test]
    async fn shared_terminal_clears_osc_title_on_empty_snapshot() {
        let (mut app, mut tui, mut layout) = shared_terminal().await;
        let size = tui.terminal_size();
        let mut responder = Responder::new(size).unwrap();
        let title = b"\x1b]2;build\x07";
        responder.process(title);
        tui.feed_terminal(&mut app, 7, title.to_vec());
        assert_eq!(layout.label(&mut app, &mut tui), "build");
        tui.detach_terminal(7);
        responder.process(b"\x1b]2;\x07");
        assert_eq!(layout.label(&mut app, &mut tui), "build");

        let snapshot = responder.snapshot(64 << 20).unwrap();
        tui.attach_terminal(&mut app, 7, size, mpsc::unbounded_channel().0, &snapshot)
            .unwrap();
        assert_eq!(layout.label(&mut app, &mut tui), "");
        tui.detach_terminal(7);
        assert_eq!(layout.label(&mut app, &mut tui), "");
    }

    #[tokio::test]
    async fn shared_terminal_keeps_osc_title_under_process_until_exit() {
        let (mut app, mut tui, mut layout) = shared_terminal().await;
        tui.feed_terminal(&mut app, 7, b"\x1b]2;  build  \x07".to_vec());
        assert_eq!(layout.label(&mut app, &mut tui), "build");
        tui.terminal_process(&mut app, 7, "make".into());
        assert_eq!(layout.label(&mut app, &mut tui), "make");
        tui.detach_terminal(7);
        tui.terminal_process(&mut app, 7, String::new());
        assert_eq!(app.terminals()[0].process(), None);
        assert_eq!(layout.label(&mut app, &mut tui), "build");
        let size = tui.terminal_size();
        let mut responder = Responder::new(size).unwrap();
        responder.process(b"\x1b]2;build\x07");
        let snapshot = responder.snapshot(64 << 20).unwrap();
        tui.attach_terminal(&mut app, 7, size, mpsc::unbounded_channel().0, &snapshot)
            .unwrap();
        assert_eq!(layout.label(&mut app, &mut tui), "build");
        tui.feed_terminal(&mut app, 7, b"\x1b]2;test\x07".to_vec());
        assert_eq!(layout.label(&mut app, &mut tui), "test");
        tui.feed_terminal(&mut app, 7, b"\x1b]2;\x07".to_vec());
        assert_eq!(layout.label(&mut app, &mut tui), "");
        tui.feed_terminal(&mut app, 7, b"\x1b]2;done\x07".to_vec());
        tui.detach_terminal(7);
        assert_eq!(layout.label(&mut app, &mut tui), "done");
        tui.feed_terminal(&mut app, 7, vec![]);
        assert_eq!(layout.label(&mut app, &mut tui), "");
    }

    #[tokio::test]
    async fn local_title_queries_wake_only_when_the_displayed_title_changes() {
        let (mut app, mut tui, mut layout) = shared_terminal().await;
        layout.resource = ResourceId::Conversation(app.current().unwrap().id);
        tui.draw(&mut app, &mut layout);
        assert!(tui.hits.redraw_at.is_none());

        layout.resource = ResourceId::Terminal(7);
        tui.draw(&mut app, &mut layout);
        assert!(tui.hits.redraw_at.is_none());

        let (pty_tx, _pty_rx) = mpsc::channel(4);
        tui.open_terminal(
            &mut app,
            TerminalSpec {
                host: None,
                cwd: std::env::temp_dir(),
                argv: vec!["sleep".into(), "5".into()],
            },
            naive_client::TerminalPlacement::Reuse,
            None,
            pty_tx,
        );
        let local = app
            .terminals()
            .iter()
            .map(|t| t.resource)
            .find(|r| *r != ResourceId::Terminal(7))
            .unwrap();
        layout.resource = local;
        tui.draw(&mut app, &mut layout);
        assert!(tui.hits.redraw_at.is_none());
        assert_eq!(tui.hits.local_titles, [local]);
        tui.terminals.poll_at = Some(Instant::now() + Duration::from_secs(30));
        tui.terminals.titles.entry(local).or_default().process = Some("previous".into());
        tokio::time::timeout(
            Duration::from_secs(3),
            tui.terminals.title_changed(&[local]),
        )
        .await
        .unwrap();
        assert_ne!(
            tui.terminals.titles[&local].process.as_deref(),
            Some("previous")
        );
        assert!(
            tokio::time::timeout(
                Duration::from_millis(1100),
                tui.terminals.title_changed(&[local])
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn terminal_text_reads_only_the_active_grid_until_detach() {
        let (mut app, mut tui, _) = shared_terminal().await;
        let size = terminal::content_size(ratatui::layout::Size::new(24, 3), false, None);
        tui.resize_terminal(7, size).unwrap();
        assert!(!tui.feed_terminal(&mut app, 7, b"old\r\none   \r\ntwo\r\nthree".to_vec()));
        assert_eq!(
            app.terminals()[0].text().as_deref(),
            Some("one\ntwo\nthree")
        );
        assert!(tui.feed_terminal(&mut app, 7, b"\rupdated".to_vec()));
        assert_eq!(
            app.terminals()[0].text().as_deref(),
            Some("one\ntwo\nupdated")
        );
        tui.feed_terminal(
            &mut app,
            7,
            b"\x1b[2J\x1b[Hsoft wraps stay on one logical line".to_vec(),
        );
        assert_eq!(
            app.terminals()[0].text().unwrap().trim_end(),
            "soft wraps stay on one logical line"
        );
        tui.detach_terminal(7);
        assert_eq!(app.terminals()[0].text(), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_close_reaps_a_local_shell_and_retires_its_window() {
        let (mut app, mut tui, _) = shared_terminal().await;
        tui.feed_terminal(&mut app, 7, vec![]);
        let (tx, mut rx) = mpsc::channel(8);
        tui.open_terminal(
            &mut app,
            TerminalSpec {
                host: None,
                cwd: std::env::temp_dir(),
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "printf ready; read -r line".into(),
                ],
            },
            TerminalPlacement::Window,
            None,
            tx,
        );
        let ResourceId::Terminal(id) = app.terminals()[0].resource else {
            panic!()
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while !app.terminals()[0].text().unwrap().contains("ready") {
                tui.terminal_output(&mut app, rx.recv().await.unwrap());
            }
            assert_eq!(app.terminal_windows().count(), 1);
            tui.close_terminal(id);
            while !app.terminals().is_empty() {
                tui.terminal_output(&mut app, rx.recv().await.unwrap());
            }
        })
        .await
        .unwrap();
        assert_eq!(app.terminal_windows().count(), 0);
        assert!(tui.terminals.children.is_empty());
        tui.close_terminal(id);
    }

    #[tokio::test]
    async fn prune_terminals_drops_stale_titles_and_scroll_while_keeping_live_detached() {
        let (mut app, mut tui, _) = shared_terminal().await;
        let live = ResourceId::Terminal(7);
        let stale = ResourceId::Terminal(999);
        tui.terminal_process(&mut app, 7, "vim".into());
        tui.terminals.scroll.insert(live, 12);
        tui.detach_terminal(7);
        tui.terminals.titles.insert(
            stale,
            SharedTitle {
                process: Some("gone".into()),
                detached_osc: "old".into(),
            },
        );
        tui.terminals.scroll.insert(stale, 5);
        tui.prune_terminals(&app);
        assert!(tui.terminals.titles.contains_key(&live));
        assert!(!tui.terminals.titles.contains_key(&stale));
        assert!(!tui.terminals.scroll.contains_key(&stale));
        app.terminal_exited(live);
        tui.prune_terminals(&app);
        assert!(!tui.terminals.titles.contains_key(&live));
        assert!(!tui.terminals.scroll.contains_key(&live));
    }
}
