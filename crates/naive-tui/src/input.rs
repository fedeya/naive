use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use naive_client::{
    App, Binding, Command, Direction, InputAction, Mode, PanelId, PendingKeys, ResourceId,
    SessionId, TerminalScroll,
};

/// The renderer records clickable regions for the frame actually on screen.
#[derive(Default)]
pub struct Hits {
    pub(crate) graphics: Vec<crate::graphics::Strip>,
    /// The shape chosen by the program that placed the cursor.
    pub cursor_shape: Option<crossterm::cursor::SetCursorStyle>,
    pub(crate) decorations: Vec<crate::decoration::Decorated>,
    pub fill_history: Option<Command>,
    /// Windows with a reading position, and whether they show the newest row.
    pub(crate) settled: Vec<(PanelId, SessionId, bool)>,
    pub redraw_at: Option<tokio::time::Instant>,
    pub prefix_visible: bool,
    pub passive: Vec<Rect>,
    pub dialog: Option<crate::float::Dialog>,
    pub panels: Vec<(PanelId, Rect)>,
    pub targets: Vec<(Rect, Command)>,
    pub scrolls: Vec<(PanelId, Scroll)>,
    pub enter: Vec<(PanelId, Command)>,
    pub bindings: Vec<(PanelId, Binding, Command)>,
    pub controls: Vec<(PanelId, char)>,
    pub vim: Option<PanelId>,
    pub completion: Option<crate::completion::Menu>,
    pub interrupt: Option<Command>,
    pub lines: Vec<crate::selection::TextLine>,
    /// The program that covers the whole screen, without its bar.
    pub fullscreen: Option<Rect>,
}

impl Hits {
    pub fn redraw_after(&mut self, delay: std::time::Duration) {
        let next = tokio::time::Instant::now() + delay;
        self.redraw_at = Some(self.redraw_at.map_or(next, |old| old.min(next)));
    }

    pub(crate) fn absorb(&mut self, drawn: crate::terminal::Drawn) {
        self.cursor_shape = self.cursor_shape.or(drawn.cursor_shape);
        self.decorations.extend(drawn.decorations);
        self.lines.extend(drawn.lines);
        if let Some(delay) = drawn.redraw {
            self.redraw_after(delay);
        }
    }

    /// Read the history of a terminal with the keys that scroll a conversation.
    pub(crate) fn terminal_scroll(&mut self, id: PanelId, area: Rect) {
        use TerminalScroll::{Bottom, Rows, Top};
        let command = |scroll| Command::ScrollTerminal(id, scroll);
        let page = i32::from(area.height.saturating_sub(2).max(1));
        let half = i32::from((area.height / 2).max(1));
        self.bindings.extend(
            [
                (Binding::Up, Rows(-1)),
                (Binding::Down, Rows(1)),
                (Binding::ScrollUp, Rows(-half)),
                (Binding::ScrollDown, Rows(half)),
                (Binding::PageUp, Rows(-page)),
                (Binding::PageDown, Rows(page)),
                (Binding::FirstBlock, Top),
            ]
            .map(|(binding, scroll)| (id, binding, command(scroll))),
        );
        let wheel = WHEEL as i32;
        self.scrolls.push((
            id,
            Scroll {
                area,
                up: command(Rows(-1)),
                down: command(Rows(1)),
                wheel_up: vec![command(Rows(-wheel))],
                wheel_down: vec![command(Rows(wheel))],
                end: command(Bottom),
            },
        ));
    }

    pub fn visible(&self, id: PanelId) -> bool {
        self.panels.iter().any(|(panel, _)| *panel == id)
    }

    /// Mouse coordinates belong to the last displayed frame. Never send an
    /// event from an adjacent pane to the focused program. Only a drag that
    /// started in a pane stays with it, so its program sees the release.
    pub fn terminal_event(
        &self,
        app: &App,
        event: &mut Event,
        dragging: &mut Option<PanelId>,
    ) -> Option<PanelId> {
        let capture = app.mode() == Mode::Terminal;
        let Event::Mouse(mouse) = event else {
            return capture.then(|| app.panel());
        };
        if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            let origin = if matches!(mouse.kind, MouseEventKind::Up(_)) {
                dragging.take()
            } else {
                *dragging
            }?;
            app.window_terminal(origin)?;
            let &(id, area) = self.panels.iter().find(|(id, _)| *id == origin)?;
            let inside =
                |at: u16, start: u16, len: u16| at.saturating_sub(start).min(len.saturating_sub(1));
            mouse.column = inside(mouse.column, area.x, area.width);
            mouse.row = inside(mouse.row, area.y, area.height);
            return Some(id);
        }
        let point = Position::new(mouse.column, mouse.row);
        let &(id, area) = self.panels.iter().find(|(_, area)| area.contains(point))?;
        app.window_terminal(id)?;
        if !(capture && id == app.panel())
            && !matches!(
                mouse.kind,
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            )
        {
            return None;
        }
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            *dragging = Some(id);
        }
        mouse.column -= area.x;
        mouse.row -= area.y;
        Some(id)
    }

    /// Text that a selection starting here can cover. A dialog hides the rest.
    pub fn text_region(&self, point: Position) -> Option<Rect> {
        let contains = |area: &Rect| area.contains(point);
        if let Some(dialog) = &self.dialog {
            return dialog.texts.iter().copied().find(contains);
        }
        let panel = self.panels.iter().map(|(_, area)| *area).find(contains);
        panel.or(self.fullscreen.filter(contains))
    }

    pub fn panel_at(&self, point: Position) -> Option<PanelId> {
        self.panels
            .iter()
            .find(|(_, area)| area.contains(point))
            .map(|(id, _)| *id)
    }

    /// What each number of wheel steps does at the position of this event.
    pub fn wheel(&self, event: &Event) -> Option<&[Command]> {
        let Event::Mouse(mouse) = event else {
            return None;
        };
        let point = Position::new(mouse.column, mouse.row);
        let scroll = self.scroll(self.panel_at(point)?)?;
        let steps = match mouse.kind {
            MouseEventKind::ScrollUp => &scroll.wheel_up,
            MouseEventKind::ScrollDown => &scroll.wheel_down,
            _ => return None,
        };
        scroll.area.contains(point).then_some(steps)
    }

    fn scroll(&self, panel: PanelId) -> Option<&Scroll> {
        self.scrolls
            .iter()
            .find(|(id, _)| *id == panel)
            .map(|(_, scroll)| scroll)
    }

    /// Only a program currently receiving keys can navigate the last visible frame.
    pub fn controls_window(&self, app: &App, source: u64) -> bool {
        let id = app.panel();
        app.mode() == Mode::Terminal
            && app.float().is_none()
            && app.terminal().is_none()
            && self.visible(id)
            && app
                .panels
                .window(id)
                .is_some_and(|view| view.resource == ResourceId::Terminal(source))
    }

    pub fn navigate(&self, app: &App, direction: Direction) -> Option<Command> {
        let id = self.neighbor(app, direction)?;
        Some(if app.window_terminal(id).is_some() {
            Command::EnterTerminal(id)
        } else {
            Command::FocusPanel(id)
        })
    }

    // Skip passive rows such as window toolbars. Prefer the last conversation on ties.
    fn neighbor(&self, app: &App, direction: Direction) -> Option<PanelId> {
        let (_, from) = self.panels.iter().find(|(p, _)| *p == app.panel())?;
        self.panels
            .iter()
            .filter_map(|(panel, to)| {
                let overlap_x = from.left() < to.right() && from.right() > to.left();
                let overlap_y = from.top() < to.bottom() && from.bottom() > to.top();
                let gap = match direction {
                    Direction::Left if overlap_y => from.left().checked_sub(to.right()),
                    Direction::Right if overlap_y => to.left().checked_sub(from.right()),
                    Direction::Up if overlap_x => from.top().checked_sub(to.bottom()),
                    Direction::Down if overlap_x => to.top().checked_sub(from.bottom()),
                    _ => None,
                }?;
                Some((gap, *panel))
            })
            .min_by_key(|(gap, id)| (*gap, *id != app.panels.transcript()))
            .map(|(_, id)| id)
    }
}

#[derive(Clone)]
pub struct Scroll {
    pub area: Rect,
    pub up: Command,
    pub down: Command,
    /// Where one, two or more steps of the wheel lead, up to about a page. Steps
    /// that wait in line share a frame. There is always at least one.
    pub wheel_up: Vec<Command>,
    pub wheel_down: Vec<Command>,
    pub end: Command,
}

/// Rows per step of the mouse wheel.
pub const WHEEL: usize = 3;

/// How many steps of the wheel can share a frame in a view of this height.
pub fn wheel_steps(height: u16) -> std::ops::RangeInclusive<usize> {
    1..=(usize::from(height) / WHEEL).max(1)
}

pub fn command(
    app: &App,
    hits: &Hits,
    pending: &mut PendingKeys,
    event: &Event,
) -> Option<Command> {
    if app.mode() != Mode::Normal
        || matches!(event, Event::FocusLost | Event::Paste(_))
        || matches!(event, Event::Mouse(m) if !matches!(m.kind, MouseEventKind::Moved))
    {
        pending.clear();
    }
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            key_command(app, hits, pending, *key)
        }
        Event::Mouse(mouse) => match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => hits
                .targets
                .iter()
                .find(|(rect, _)| rect.contains(Position::new(mouse.column, mouse.row)))
                .map(|(_, command)| command.clone())
                .or_else(|| {
                    let point = Position::new(mouse.column, mouse.row);
                    hits.panel_at(point).map(Command::FocusPanel)
                }),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                hits.wheel(event)?.first().cloned()
            }
            _ => None,
        },
        _ => None,
    }
}

fn key_command(
    app: &App,
    hits: &Hits,
    pending: &mut PendingKeys,
    key: KeyEvent,
) -> Option<Command> {
    use KeyCode::*;
    let binding = |action| binding_command(app, hits, action);
    if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        pending.clear();
        return Some(Command::Quit);
    }
    if let Char(ch) = key.code
        && key.modifiers == KeyModifiers::CONTROL
        && app.mode() == Mode::Insert
        && hits.controls.contains(&(app.panel(), ch))
    {
        return Some(Command::Input(app.panel(), InputAction::Control(ch)));
    }
    if let Char(ch) = key.code
        && key.modifiers == KeyModifiers::CONTROL
        && let Some(action) = app.keymap.control(ch)
    {
        pending.clear();
        if matches!(action, Binding::Panel(_)) || app.mode() == Mode::Normal {
            return binding(action);
        }
    }
    if app.mode() == Mode::Normal
        && let Char(ch) = key.code
        && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
    {
        return pending.push_for(app, ch, binding);
    }
    if app.mode() == Mode::Normal && key.code == Tab && key.modifiers.is_empty() {
        pending.clear();
        return pending.push_for(app, '\t', binding);
    }
    if key.code == Esc && !pending.prefix().is_empty() {
        pending.clear();
        return None;
    }
    pending.clear();
    if key.code == Esc {
        if app.mode() == Mode::Normal && app.visual_selection() && app.keymap.modal.is_some() {
            return pending.push_for(app, '\x1b', binding);
        }
        return Some(Command::Normal);
    }
    match (app.mode(), key.code) {
        (Mode::Insert, Enter) if app.field_focused() => {
            Some(Command::Input(app.panel(), InputAction::Submit))
        }
        (Mode::Insert, Enter) => Some(Command::Submit),
        (Mode::Insert, _) => None,
        _ if !key.modifiers.is_empty() => None,
        (Mode::Normal, Enter) => hits
            .enter
            .iter()
            .find(|(panel, _)| *panel == app.panel())
            .map(|(_, cmd)| cmd.clone())
            .or_else(|| app.keymap.enter().and_then(binding)),
        (Mode::Normal, Up) => Some(hits.scroll(app.panel())?.up.clone()),
        (Mode::Normal, Down) => Some(hits.scroll(app.panel())?.down.clone()),
        (Mode::Normal, End) => binding(Binding::Follow),
        _ => None,
    }
}

pub fn binding_command(app: &App, hits: &Hits, action: Binding) -> Option<Command> {
    match action {
        // At an edge the program still owns the chord (e.g. Ctrl-L clears a shell).
        Binding::Panel(direction) if app.mode() == Mode::Terminal || app.terminal().is_some() => {
            hits.navigate(app, direction)
        }
        Binding::Panel(direction) => {
            // Consume the chord at an edge too. Ctrl-h and Ctrl-k would
            // otherwise reach the line editor and delete draft text.
            Some(
                hits.navigate(app, direction)
                    .unwrap_or(Command::FocusPanel(app.panel())),
            )
        }
        Binding::ToggleFold
        | Binding::FirstBlock
        | Binding::PreviousTool
        | Binding::NextTool
        | Binding::ScrollUp
        | Binding::ScrollDown
        | Binding::PageUp
        | Binding::PageDown
        | Binding::Up
        | Binding::Down => hits
            .bindings
            .iter()
            .find(|(id, b, _)| *id == app.panel() && *b == action)
            .map(|(_, _, cmd)| cmd.clone()),
        Binding::Callback(id) => Some(Command::Callback(id)),
        Binding::Pick => Some(Command::Pick),
        Binding::NewSession => Some(Command::NewSession),
        Binding::Previous => Some(Command::Focus(app.adjacent_session(-1)?)),
        Binding::Next => Some(Command::Focus(app.adjacent_session(1)?)),
        Binding::Alternate => Some(Command::Alternate),
        Binding::Insert if app.window_terminal(app.panel()).is_some() => {
            Some(Command::EnterTerminal(app.panel()))
        }
        Binding::Insert if app.field_focused() => Some(Command::EditField(app.panel())),
        Binding::Insert if app.current().is_none() || hits.visible(app.panels.prompt()) => {
            Some(Command::Insert)
        }
        Binding::Insert => None,
        Binding::Quit => Some(Command::Quit),
        Binding::Interrupt => hits.interrupt.clone(),
        Binding::Follow => Some(hits.scroll(app.panel())?.end.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Edit, Editors};

    fn press(app: &App, pending: &mut PendingKeys, key: KeyCode) -> Option<Command> {
        command(
            app,
            &Hits::default(),
            pending,
            &Event::Key(KeyEvent::new(key, KeyModifiers::NONE)),
        )
    }

    #[test]
    fn navigation_follows_rearranged_instances_and_ignores_closed_handles() {
        let mut app = App::default();
        app.open("/work".into());
        let left = app.panels.register("Same");
        let right = app.panels.register("Same");
        let mut hits = Hits::default();
        hits.panels.push((left, Rect::new(0, 0, 15, 10)));
        hits.panels.push((right, Rect::new(15, 0, 15, 10)));
        app.dispatch(Command::FocusPanel(left));
        assert_eq!(hits.neighbor(&app, Direction::Right), Some(right));
        hits.panels[0].1 = Rect::new(15, 10, 15, 10);
        assert_eq!(hits.neighbor(&app, Direction::Up), Some(right));
        // A passive status row between the two panes has no focus target.
        hits.panels[1].1.height -= 1;
        assert_eq!(hits.neighbor(&app, Direction::Up), Some(right));
        assert_eq!(hits.neighbor(&app, Direction::Right), None);
        assert!(app.panels.remove(left));
        assert_eq!(app.panel(), app.panels.transcript());
        let replacement = app.panels.register("Same");
        assert_ne!(left, replacement);
        let late = app.update(naive_client::Msg::Command(Command::FocusPanel(left)));
        assert!(!late.redraw && !late.persist);
        assert_eq!(app.panel(), app.panels.transcript());
    }

    #[test]
    fn prefix_alone_does_not_dispatch_or_change_mode() {
        let mut app = App::default();
        app.keymap.set("<leader>p", Some("projects.pick")).unwrap();
        app.keymap.set("<leader>n", Some("sessions.new")).unwrap();
        let mut pending = PendingKeys::default();
        for (next, expected) in [
            ('p', Some(Command::Pick)),
            ('n', Some(Command::NewSession)),
            (' ', Some(Command::Alternate)),
            ('q', None),
        ] {
            assert_eq!(press(&app, &mut pending, KeyCode::Char(' ')), None);
            assert_eq!(app.mode(), Mode::Normal);
            assert_eq!(press(&app, &mut pending, KeyCode::Char(next)), expected);
        }
        assert_eq!(
            press(&app, &mut pending, KeyCode::Char('i')),
            Some(Command::Insert)
        );
    }

    #[test]
    fn escape_and_click_clear_an_incomplete_mapping() {
        let mut app = App::default();
        app.keymap.set("<leader>p", Some("projects.pick")).unwrap();
        app.keymap.set("<leader>n", Some("sessions.new")).unwrap();
        let mut pending = PendingKeys::default();
        press(&app, &mut pending, KeyCode::Char(' '));
        assert_eq!(press(&app, &mut pending, KeyCode::Esc), None);
        assert_eq!(press(&app, &mut pending, KeyCode::Char('p')), None);
        press(&app, &mut pending, KeyCode::Char(' '));
        let click = Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        command(&app, &Hits::default(), &mut pending, &click);
        assert_eq!(press(&app, &mut pending, KeyCode::Char('p')), None);
    }

    #[test]
    fn leader_is_text_while_editing() {
        for leader in [' ', ','] {
            let mut app = App::default();
            app.keymap = naive_client::Keymap::new(leader);
            app.open("/app".into());
            app.dispatch(Command::Insert);
            let mut editors = Editors::default();
            let mut pending = PendingKeys::default();
            let text = "hello p ,p,, q";
            for ch in text.chars() {
                let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
                let event = Event::Key(key);
                assert_eq!(command(&app, &Hits::default(), &mut pending, &event), None);
                if let Some(Edit::Changed(cmd)) = editors.edit(&app, &event) {
                    app.dispatch(cmd);
                }
            }
            assert_eq!(editors.draft(&app).unwrap().value(), text);
            assert_eq!(app.mode(), Mode::Insert);
        }
    }
}
