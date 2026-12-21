use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use naive_client::{
    App, Binding, Command, Direction, InputAction, Mode, PanelId, PendingKeys, ResourceId,
};

/// The renderer records clickable regions for the frame actually on screen.
#[derive(Default)]
pub struct Hits {
    pub overlay: Option<Rect>,
    pub dialog: Option<Rect>,
    pub panels: Vec<(PanelId, Rect)>,
    pub targets: Vec<(Rect, Command)>,
    pub scrolls: Vec<(PanelId, Scroll)>,
    pub enter: Vec<(PanelId, Command)>,
    pub tools: Vec<(PanelId, Binding, Command)>,
    pub controls: Vec<(PanelId, char)>,
    pub vim: Option<PanelId>,
    pub interrupt: Option<Command>,
}

impl Hits {
    pub fn over_overlay(&self, event: &Event) -> bool {
        matches!(event, Event::Mouse(mouse) if self.overlay.is_some_and(|area|
            area.contains(Position::new(mouse.column, mouse.row))))
    }

    pub fn visible(&self, id: PanelId) -> bool {
        self.panels.iter().any(|(panel, _)| *panel == id)
    }

    /// Mouse coordinates belong to the last displayed frame. Never send an
    /// event from an adjacent pane to the focused program.
    pub fn terminal_event(&self, app: &App, event: &mut Event) -> Option<PanelId> {
        if app.picker().is_some() {
            return None;
        }
        let capture = app.mode() == Mode::Terminal;
        let Event::Mouse(mouse) = event else {
            return capture.then(|| app.panel());
        };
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
        mouse.column -= area.x;
        mouse.row -= area.y;
        Some(id)
    }

    fn panel_at(&self, point: Position) -> Option<PanelId> {
        self.panels
            .iter()
            .find(|(_, area)| area.contains(point))
            .map(|(id, _)| *id)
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
            && app.picker().is_none()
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

    // Return to the last conversation window when several splits share an edge
    // with the composer or sidebar. Otherwise render order breaks ties.
    fn neighbor(&self, app: &App, direction: Direction) -> Option<PanelId> {
        let (_, from) = self.panels.iter().find(|(p, _)| *p == app.panel())?;
        self.panels
            .iter()
            .filter_map(|(panel, to)| {
                let overlap_x = from.left() < to.right() && from.right() > to.left();
                let overlap_y = from.top() < to.bottom() && from.bottom() > to.top();
                let adjacent = match direction {
                    Direction::Left => overlap_y && to.right() == from.left(),
                    Direction::Right => overlap_y && to.left() == from.right(),
                    Direction::Up => overlap_x && to.bottom() == from.top(),
                    Direction::Down => overlap_x && to.top() == from.bottom(),
                };
                adjacent.then_some(*panel)
            })
            .min_by_key(|id| *id != app.panels.transcript())
    }
}

#[derive(Clone)]
pub struct Scroll {
    pub area: Rect,
    pub up: Command,
    pub down: Command,
    pub wheel_up: Command,
    pub wheel_down: Command,
    pub end: Command,
}

pub fn command(
    app: &App,
    hits: &Hits,
    pending: &mut PendingKeys,
    event: &Event,
) -> Option<Command> {
    if app.mode() != Mode::Normal
        || app.picker().is_some()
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
            MouseEventKind::Down(MouseButton::Left)
                if hits
                    .dialog
                    .is_some_and(|area| !area.contains(Position::new(mouse.column, mouse.row))) =>
            {
                Some(Command::DismissPicker)
            }
            MouseEventKind::Down(MouseButton::Left) => hits
                .targets
                .iter()
                .find(|(rect, _)| rect.contains(Position::new(mouse.column, mouse.row)))
                .map(|(_, command)| command.clone())
                .or_else(|| {
                    let point = Position::new(mouse.column, mouse.row);
                    hits.panel_at(point).map(Command::FocusPanel)
                }),
            MouseEventKind::ScrollUp if app.picker().is_some() => Some(Command::Move(-1)),
            MouseEventKind::ScrollDown if app.picker().is_some() => Some(Command::Move(1)),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let point = Position::new(mouse.column, mouse.row);
                let scroll = hits.scroll(hits.panel_at(point)?)?;
                scroll.area.contains(point).then(|| {
                    if mouse.kind == MouseEventKind::ScrollUp {
                        scroll.wheel_up.clone()
                    } else {
                        scroll.wheel_down.clone()
                    }
                })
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
    if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        pending.clear();
        return Some(Command::Quit);
    }
    if let Char(ch) = key.code
        && key.modifiers == KeyModifiers::CONTROL
        && app.picker().is_none()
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
        if matches!(action, Binding::Panel(_))
            || (app.mode() == Mode::Normal && app.picker().is_none())
        {
            return binding_command(app, hits, action);
        }
    }
    if app.picker().is_some() {
        return match key.code {
            Esc => Some(Command::DismissPicker),
            Up => Some(Command::Move(-1)),
            Down => Some(Command::Move(1)),
            Enter => Some(Command::Confirm),
            _ => None,
        };
    }
    if app.mode() == Mode::Normal
        && let Char(ch) = key.code
        && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
    {
        return binding_command(app, hits, pending.push(&app.keymap, ch)?);
    }
    if key.code == Esc && !pending.prefix().is_empty() {
        pending.clear();
        return None;
    }
    pending.clear();
    if key.code == Esc {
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
            .map(|(_, cmd)| cmd.clone()),
        (Mode::Normal, Up) => binding_command(app, hits, Binding::Up),
        (Mode::Normal, Down) => binding_command(app, hits, Binding::Down),
        (Mode::Normal, End) => binding_command(app, hits, Binding::Follow),
        _ => None,
    }
}

fn binding_command(app: &App, hits: &Hits, action: Binding) -> Option<Command> {
    match action {
        Binding::Panel(Direction::Down) if app.picker().is_some() => Some(Command::Move(1)),
        Binding::Panel(Direction::Up) if app.picker().is_some() => Some(Command::Move(-1)),
        Binding::Panel(direction) => {
            // Consume the chord at an edge too. Ctrl-h and Ctrl-k would
            // otherwise reach the line editor and delete draft text.
            Some(
                hits.navigate(app, direction)
                    .unwrap_or(Command::FocusPanel(app.panel())),
            )
        }
        Binding::ToggleFold | Binding::PreviousTool | Binding::NextTool => hits
            .tools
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
        Binding::Up => Some(hits.scroll(app.panel())?.up.clone()),
        Binding::Down => Some(hits.scroll(app.panel())?.down.clone()),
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
            for mode in [Mode::Insert, Mode::Normal] {
                let mut app = App::default();
                app.keymap = naive_client::Keymap::new(leader);
                app.open("/app".into());
                if mode == Mode::Insert {
                    app.dispatch(Command::Insert);
                } else {
                    app.show_picker(naive_client::Picker::default(), false);
                }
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
                let field = match app.picker() {
                    Some(picker) => editors.query(picker),
                    None => editors.draft(&app).unwrap(),
                };
                assert_eq!(field.value(), text);
                assert_eq!(app.mode(), mode);
            }
        }
    }
}
