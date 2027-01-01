use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use naive_client::{
    App, Binding, Command, Direction, InputAction, Mode, PanelId, PendingKeys, ResourceId,
    TerminalScroll,
};

pub enum Dispatch {
    Forward,
    Continue,
    Return(Option<Command>),
}

pub struct OverlayHits {
    pub area: Rect,
    pub panels: std::ops::Range<usize>,
    pub targets: std::ops::Range<usize>,
}

/// The renderer records clickable regions for the frame actually on screen.
#[derive(Default)]
pub struct Hits {
    pub(crate) document_drag: Option<(PanelId, i64)>,
    pub documents: Vec<(PanelId, Rect, naive_ui::SourceRow)>,
    pub(crate) graphics: Vec<crate::graphics::Strip>,
    /// The shape chosen by the program that placed the cursor.
    pub cursor_shape: Option<crossterm::cursor::SetCursorStyle>,
    pub(crate) decorations: Vec<crate::decoration::Decorated>,
    pub local_titles: Vec<ResourceId>,
    pub fill_history: Option<Command>,
    pub redraw_at: Option<tokio::time::Instant>,
    pub prefix_visible: bool,
    /// Cells beneath passive floats, in paint order. Their bounds block clicks.
    pub passive: Vec<ratatui::buffer::Buffer>,
    pub passive_views: Vec<crate::float::Dialog>,
    pub dialog: Option<crate::float::Dialog>,
    pub overlays: Vec<OverlayHits>,
    pub panels: Vec<(PanelId, Rect)>,
    /// Text that dims with the view of a key.
    pub(crate) captions: Vec<(naive_client::PanelKey, Rect)>,
    pub targets: Vec<(Rect, Command)>,
    pub scrolls: Vec<(PanelId, Scroll)>,
    pub enter: Vec<(PanelId, Command)>,
    /// What Esc dismisses in a panel before it can leave it.
    pub(crate) escape: Vec<(PanelId, Command)>,
    pub controls: Vec<(PanelId, InputAction)>,
    pub vim: Vec<PanelId>,
    pub interrupt: Option<Command>,
    pub lines: Vec<crate::selection::TextLine>,
}

impl Hits {
    pub(crate) fn passive_click(&self, point: Position) -> Option<Command> {
        for (index, view) in self.passive_views.iter().enumerate().rev() {
            if view.area.contains(point) {
                return view
                    .click_at(point)
                    .map(|action| Command::PassiveFloat(index, action));
            }
        }
        None
    }

    pub fn passive_mouse(&self, mouse: MouseEvent) -> Option<Command> {
        let point = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.passive_click(point),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let step = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                for (index, view) in self.passive_views.iter().enumerate().rev() {
                    if view.area.contains(point) {
                        return view
                            .scroll_at(point, step)
                            .map(|action| Command::PassiveFloat(index, action));
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// The areas that dim with a panel, including the headings of its view.
    pub(crate) fn dimming(&self, panels: &naive_client::Panels) -> Vec<(PanelId, Rect)> {
        let headings = self.captions.iter().filter_map(|(key, area)| {
            let shows = |id| panels.get(id).and_then(|p| p.key.as_ref()) == Some(key);
            let view = self.panels.iter().map(|(id, _)| *id).find(|id| shows(*id));
            Some((view.or_else(|| panels.window_for_key(key))?, *area))
        });
        self.panels.iter().copied().chain(headings).collect()
    }

    fn overlay_at(&self, point: Position) -> Option<&OverlayHits> {
        self.overlays
            .iter()
            .rev()
            .find(|layer| layer.area.contains(point))
    }

    fn panels_at(&self, point: Position) -> &[(PanelId, Rect)] {
        self.overlay_at(point)
            .map_or(&self.panels, |layer| &self.panels[layer.panels.clone()])
    }

    fn targets_at(&self, point: Position) -> &[(Rect, Command)] {
        self.overlay_at(point)
            .map_or(&self.targets, |layer| &self.targets[layer.targets.clone()])
    }

    pub(crate) fn target_at(&self, point: Position) -> Option<&(Rect, Command)> {
        self.targets_at(point)
            .iter()
            .find(|(rect, _)| rect.contains(point))
    }

    pub fn redraw_after(&mut self, delay: std::time::Duration) {
        let next = tokio::time::Instant::now() + delay;
        self.redraw_at = Some(self.redraw_at.map_or(next, |old| old.min(next)));
    }

    pub(crate) fn absorb(&mut self, drawn: crate::terminal::Drawn) {
        self.cursor_shape = self.cursor_shape.or(drawn.cursor_shape);
        self.decorations.extend(drawn.decorations);
        self.graphics.extend(drawn.graphics);
        self.lines.extend(drawn.lines);
        if let Some(delay) = drawn.redraw {
            self.redraw_after(delay);
        }
    }

    /// Read the history of a terminal with the keys that scroll a conversation.
    pub(crate) fn terminal_scroll(&mut self, id: PanelId, area: Rect) {
        use TerminalScroll::{Bottom, Rows, Top};
        let command = |scroll| Command::ScrollTerminal(id, scroll);
        let wheel = WHEEL as i32;
        self.scrolls.push((
            id,
            Scroll {
                area,
                up: command(Rows(-1)),
                down: command(Rows(1)),
                wheel_up: vec![command(Rows(-wheel))],
                wheel_down: vec![command(Rows(wheel))],
                top: command(Top),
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
        let &(id, area) = self
            .panels_at(point)
            .iter()
            .find(|(_, area)| area.contains(point))?;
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
        self.panels_at(point)
            .iter()
            .map(|(_, area)| *area)
            .find(contains)
    }

    pub fn panel_at(&self, point: Position) -> Option<PanelId> {
        self.panels_at(point)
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
            && self.visible(id)
            && app
                .panels
                .window(id)
                .is_some_and(|view| view.resource == ResourceId::Terminal(source))
    }

    /// Tell the client where the panels are, so it can move between them.
    pub fn report(&self, app: &mut App) {
        let bounds = |area: Rect| naive_client::Bounds {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        };
        let panels = self.panels.iter().map(|&(id, area)| (id, bounds(area)));
        app.set_displayed(panels.collect());
    }

    /// A dialog keeps the focus until it closes.
    pub fn navigate(&self, app: &App, direction: Direction) -> Option<Command> {
        app.navigate(direction).filter(|_| self.dialog.is_none())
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
    pub top: Command,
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
                .target_at(Position::new(mouse.column, mouse.row))
                .map(|(rect, command)| match command {
                    Command::Activate(panel, Some(key))
                        if app.panels.get(*panel).is_some_and(|p| p.list().is_some()) =>
                    {
                        Command::ClickItem(*panel, key.clone(), mouse.column - rect.x)
                    }
                    _ => command.clone(),
                })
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

pub(crate) fn control_char(key: KeyEvent) -> Option<char> {
    let KeyCode::Char(ch) = key.code else {
        return None;
    };
    if !key.modifiers.contains(KeyModifiers::CONTROL)
        || key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return None;
    }
    naive_client::Keymap::control_char(ch, key.modifiers.contains(KeyModifiers::SHIFT))
}

pub(crate) fn mapping_name(key: &KeyEvent) -> Option<String> {
    if key.modifiers.contains(KeyModifiers::SUPER)
        || (key
            .modifiers
            .contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Char(_))
            && control_char(*key) != Some('^'))
    {
        return None;
    }
    crate::float::canonical(key)
}

pub(crate) fn named_key(key: &KeyEvent) -> Option<naive_client::Key> {
    if matches!(key.code, KeyCode::Esc | KeyCode::Enter)
        || (matches!(key.code, KeyCode::Char(_))
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT))
    {
        return None;
    }
    let key = naive_client::Key::canonical(mapping_name(key)?);
    matches!(key, naive_client::Key::Named(_)).then_some(key)
}

fn key_command(
    app: &App,
    hits: &Hits,
    pending: &mut PendingKeys,
    key: KeyEvent,
) -> Option<Command> {
    use KeyCode::*;
    let binding = |action| binding_command(app, hits, action);
    if let Some(ch) = control_char(key) {
        if app.mode() == Mode::Insert {
            if hits
                .controls
                .contains(&(app.panel(), InputAction::Control(ch)))
            {
                return Some(Command::Input(app.panel(), InputAction::Control(ch)));
            }
            if let Some(action) = app.keymap.insert_control(ch) {
                pending.clear();
                return match action {
                    naive_client::InsertAction::Escape => Some(Command::Normal),
                    naive_client::InsertAction::Run(b) => binding(b),
                };
            }
        } else if app.mode() == Mode::Normal {
            if ch == 'v'
                && !pending.keymap_prefix()
                && app.focused_list().is_some_and(|l| l.document.is_some())
            {
                return pending.push_for(app, '\x16', binding);
            }
            if pending.keymap_prefix() || app.keymap.has_control(ch) {
                return pending.push_control(&app.keymap, ch).and_then(binding);
            }
        }
    }
    if app.mode() == Mode::Insert && key.code == Tab && key.modifiers.is_empty() {
        if hits
            .controls
            .contains(&(app.panel(), InputAction::Control('\t')))
        {
            return Some(Command::Input(app.panel(), InputAction::Control('\t')));
        }
        if let Some(action) = app.keymap.insert_control('i') {
            pending.clear();
            return match action {
                naive_client::InsertAction::Escape => Some(Command::Normal),
                naive_client::InsertAction::Run(b) => binding(b),
            };
        }
    }
    if app.mode() == Mode::Normal
        && let Char(ch) = key.code
        && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
    {
        return pending.push_for(app, ch, binding);
    }
    if app.mode() == Mode::Normal && key.code == Tab && key.modifiers.is_empty() {
        if pending.busy() {
            return pending.push_for(app, '\t', binding);
        }
        if let Some(cmd) = pending.push_for(app, '\t', binding) {
            return Some(cmd);
        }
        if !pending.busy() && app.keymap.has_control('i') {
            return pending.push_control(&app.keymap, 'i').and_then(binding);
        }
        return None;
    }
    if app.mode() == Mode::Normal
        && let Some(named) = named_key(&key)
    {
        if let Some(action) = pending.push_key(&app.keymap, named) {
            return binding(action);
        }
        if pending.busy() {
            return None;
        }
    }
    if pending.busy() && matches!(key.code, Esc | Enter) {
        pending.clear();
        return None;
    }
    if app.mode() == Mode::Normal
        && key.code == Enter
        && key.modifiers.is_empty()
        && app.focused_list().is_some_and(|l| l.document.is_some())
    {
        return pending.push_for(app, '\r', binding);
    }
    pending.clear();
    if key.code == Esc {
        if app.mode() == Mode::Normal && app.visual_selection() && app.keymap.modal.is_some() {
            return pending.push_for(app, '\x1b', binding);
        }
        if app.mode() == Mode::Normal
            && let Some((_, command)) = hits.escape.iter().find(|(id, _)| *id == app.panel())
        {
            return Some(command.clone());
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
        (Mode::Normal, Home) => Some(hits.scroll(app.panel())?.top.clone()),
        (Mode::Normal, End) => Some(hits.scroll(app.panel())?.end.clone()),
        _ => None,
    }
}

pub fn binding_command(_app: &App, _hits: &Hits, action: Binding) -> Option<Command> {
    match action {
        Binding::Callback(id) => Some(Command::Callback(id)),
        Binding::Expression(_) => None,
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
    fn prefix_alone_does_not_dispatch_or_change_mode() {
        let mut app = App::default();
        app.keymap
            .set_binding("i", Some(Binding::Callback(1)))
            .unwrap();
        app.keymap
            .set_binding("<leader>p", Some(Binding::Callback(2)))
            .unwrap();
        app.keymap
            .set_binding("<leader>n", Some(Binding::Callback(3)))
            .unwrap();
        app.keymap
            .set_binding("<leader><leader>", Some(Binding::Callback(4)))
            .unwrap();
        let mut pending = PendingKeys::default();
        for (next, expected) in [
            ('p', Some(Command::Callback(2))),
            ('n', Some(Command::Callback(3))),
            (' ', Some(Command::Callback(4))),
            ('q', None),
        ] {
            assert_eq!(press(&app, &mut pending, KeyCode::Char(' ')), None);
            assert_eq!(app.mode(), Mode::Normal);
            assert_eq!(press(&app, &mut pending, KeyCode::Char(next)), expected);
        }
        assert_eq!(
            press(&app, &mut pending, KeyCode::Char('i')),
            Some(Command::Callback(1))
        );
    }

    #[test]
    fn control_chord_sequences_and_caret_aliases_dispatch() {
        let mut app = App::default();
        assert_eq!(
            press(&app, &mut PendingKeys::default(), KeyCode::Char('x')),
            None
        );
        app.keymap
            .set_binding("<C-w>v", Some(Binding::Callback(1)))
            .unwrap();
        app.keymap
            .set_binding("<C-w><C-w>", Some(Binding::Callback(2)))
            .unwrap();
        app.keymap
            .set_binding("<C-^>", Some(Binding::Callback(3)))
            .unwrap();
        let mut pending = PendingKeys::default();
        let ctrl = |code, mods| Event::Key(KeyEvent::new(code, KeyModifiers::CONTROL | mods));
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('w'), KeyModifiers::NONE)
            ),
            None
        );
        assert_eq!(pending.prefix(), "<C-w>");
        assert_eq!(
            press(&app, &mut pending, KeyCode::Char('v')),
            Some(Command::Callback(1))
        );
        assert!(pending.prefix().is_empty());
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('w'), KeyModifiers::NONE)
            ),
            None
        );
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('w'), KeyModifiers::NONE)
            ),
            Some(Command::Callback(2))
        );
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('6'), KeyModifiers::NONE)
            ),
            Some(Command::Callback(3))
        );
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('6'), KeyModifiers::SHIFT)
            ),
            Some(Command::Callback(3))
        );
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('^'), KeyModifiers::SHIFT)
            ),
            Some(Command::Callback(3))
        );
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('w'), KeyModifiers::NONE)
            ),
            None
        );
        assert_eq!(press(&app, &mut pending, KeyCode::Esc), None);
        assert!(pending.prefix().is_empty());
        assert_eq!(press(&app, &mut pending, KeyCode::Char('v')), None);
        assert_eq!(
            command(
                &app,
                &Hits::default(),
                &mut pending,
                &ctrl(KeyCode::Char('w'), KeyModifiers::NONE)
            ),
            None
        );
        assert_eq!(press(&app, &mut pending, KeyCode::Enter), None);
        assert!(pending.prefix().is_empty());
        assert!(
            app.keymap
                .set_binding("<leader><C-w>", Some(Binding::Callback(1)))
                .is_err()
        );
    }

    #[test]
    fn tab_completes_a_normal_mapping_before_ctrl_i_fallback() {
        let mut app = App::default();
        app.keymap
            .set_binding("<C-i>", Some(Binding::Callback(1)))
            .unwrap();
        app.keymap
            .set_binding("z<Tab>", Some(Binding::Callback(2)))
            .unwrap();
        let mut pending = PendingKeys::default();
        assert_eq!(press(&app, &mut pending, KeyCode::Char('z')), None);
        assert_eq!(
            press(&app, &mut pending, KeyCode::Tab),
            Some(Command::Callback(2))
        );
        assert_eq!(
            press(&app, &mut pending, KeyCode::Tab),
            Some(Command::Callback(1))
        );
    }

    #[test]
    fn ctrl_i_and_unclaimed_tab_dispatch_ctrl_i_mapping() {
        let mut app = App::default();
        app.keymap
            .set_binding("<C-i>", Some(Binding::Callback(3)))
            .unwrap();
        let mut pending = PendingKeys::default();
        let ctrl_i = Event::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::CONTROL));
        assert_eq!(
            command(&app, &Hits::default(), &mut pending, &ctrl_i),
            Some(Command::Callback(3))
        );
        app.open("/a".into());
        app.open("/b".into());
        let target = Some(Command::Callback(3));
        assert_eq!(
            command(&app, &Hits::default(), &mut pending, &ctrl_i),
            target
        );
        assert_eq!(press(&app, &mut pending, KeyCode::Tab), target);
        assert!(
            app.keymap
                .set_binding("<C-m>", Some(Binding::Callback(1)))
                .is_err()
        );
    }

    #[test]
    fn escape_and_click_clear_an_incomplete_mapping() {
        let mut app = App::default();
        app.keymap
            .set_binding("<leader>p", Some(Binding::Callback(1)))
            .unwrap();
        app.keymap
            .set_binding("<leader>n", Some(Binding::Callback(2)))
            .unwrap();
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
            crate::editor::mount_draft(&mut app);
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
            assert_eq!(editors.draft(&app).unwrap().text(), text);
            assert_eq!(app.mode(), Mode::Insert);
        }
    }

    #[test]
    fn escape_dismisses_matches_only_in_the_panel_that_has_them() {
        let mut app = App::default();
        app.open("/app".into());
        let notes = app.panels.text("notes", "Notes".into(), Some(1), false);
        let clear = Command::ListKey(notes, "<Esc>".into(), Some(1));
        let hits = Hits {
            escape: vec![(notes, clear.clone())],
            ..Hits::default()
        };
        let escape = |app: &App| {
            let key = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            command(app, &hits, &mut PendingKeys::default(), &key)
        };
        assert_eq!(escape(&app), Some(Command::Normal));
        app.dispatch(Command::FocusPanel(notes));
        assert_eq!(escape(&app), Some(clear));
        app.dispatch(Command::Insert);
        assert_eq!(escape(&app), Some(Command::Normal));
    }

    #[test]
    fn insert_ctrl_i_accepts_tab_alias_after_input_controls() {
        let mut app = App::default();
        app.open("/app".into());
        app.dispatch(Command::Insert);
        app.keymap
            .set_insert(
                "<C-i>",
                Some(naive_client::InsertAction::Run(Binding::Callback(7))),
            )
            .unwrap();
        let tab = Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        let ctrl_i = Event::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::CONTROL));
        let mut pending = PendingKeys::default();
        assert_eq!(
            command(&app, &Hits::default(), &mut pending, &tab),
            Some(Command::Callback(7))
        );
        assert_eq!(
            command(&app, &Hits::default(), &mut pending, &ctrl_i),
            Some(Command::Callback(7))
        );
        let hits = Hits {
            controls: vec![(app.panel(), InputAction::Control('\t'))],
            ..Hits::default()
        };
        assert_eq!(
            command(&app, &hits, &mut pending, &tab),
            Some(Command::Input(app.panel(), InputAction::Control('\t')))
        );
    }
}
