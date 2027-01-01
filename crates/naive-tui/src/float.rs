//! Paint a dialog described by Lua and turn events into actions on it.
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton};
use crossterm::event::{MouseEvent, MouseEventKind};
use naive_client::{
    Bounds, Command, Float, FloatAction, FloatId, KeyMatch, Mode, Pointer, key_name,
};
#[cfg(test)]
use naive_ui::{Border, Line, Span};
use naive_ui::{FloatNode, FloatView};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Position, Rect},
    style::Stylize,
    widgets::{Block, Clear},
};

use crate::{
    editor::{Edit, Editors},
    palette::Palette,
};

/// The views that react to the mouse in the frame on screen.
pub struct Dialog {
    pub(crate) graphics: Vec<crate::graphics::Strip>,
    pub area: Rect,
    field: bool,
    pub(crate) has_image: bool,
    clicks: Vec<(Rect, usize)>,
    scrolls: Vec<(Rect, usize)>,
    drags: Vec<(Rect, usize)>,
    pub(crate) texts: Vec<Rect>,
}

impl Dialog {
    pub fn click_at(&self, point: Position) -> Option<FloatAction> {
        let &(area, view) = self.clicks.iter().find(|(area, _)| area.contains(point))?;
        Some(FloatAction::Click {
            view,
            row: usize::from(point.y - area.y),
        })
    }

    pub(crate) fn scroll_at(&self, point: Position, step: isize) -> Option<FloatAction> {
        let &(area, view) = self.scrolls.iter().find(|(area, _)| area.contains(point))?;
        Some(FloatAction::Scroll {
            view,
            step,
            at: Pointer {
                column: point.x - area.x,
                row: point.y - area.y,
                width: area.width,
                height: area.height,
            },
        })
    }
}

pub enum Layer<'a> {
    Active(&'a Float),
    Passive(&'a mut Vec<Buffer>),
}

pub fn draw(
    frame: &mut Frame,
    layer: Layer<'_>,
    view: &FloatView,
    editors: &mut Editors,
    palette: &Palette,
) -> Dialog {
    let screen = frame.area();
    let place = |bounds: &Bounds| {
        Rect::new(
            screen.x + bounds.x,
            screen.y + bounds.y,
            bounds.width,
            bounds.height,
        )
        .intersection(screen)
    };
    let area = place(&view.bounds);
    let mut dialog = Dialog {
        graphics: Vec::new(),
        area,
        field: false,
        has_image: false,
        clicks: Vec::new(),
        scrolls: Vec::new(),
        drags: Vec::new(),
        texts: Vec::new(),
    };
    let float = match layer {
        Layer::Active(float) => {
            frame.render_widget(Clear, area);
            Some(float)
        }
        Layer::Passive(covered) => {
            let buffer = frame.buffer_mut();
            let content = area
                .positions()
                .map(|at| std::mem::take(&mut buffer[at]))
                .collect();
            covered.push(Buffer { area, content });
            None
        }
    };
    let surface = palette.bg(&view.background);
    frame.render_widget(Block::new().bg(surface), area);
    for (index, (bounds, node)) in view.views.iter().enumerate() {
        let area = place(bounds);
        if area.is_empty() {
            continue;
        }
        match node {
            FloatNode::Frame(view) => crate::widgets::draw_frame(frame, area, palette, view),
            FloatNode::Rule => crate::widgets::rule(frame, area, palette),
            FloatNode::Image {
                thumbnail,
                viewport,
                clickable,
                scrollable,
                draggable,
            } => {
                use crate::graphics::Strip;
                let single = float.is_some()
                    && !dialog.has_image
                    && index + 1 == view.views.len()
                    && view.views[..index].iter().all(|(bounds, node)| {
                        matches!(node, FloatNode::Frame(_)) || !place(bounds).intersects(area)
                    });
                dialog.has_image = true;
                let (width, height) = match viewport {
                    Some(view) => {
                        let (x, y) = view.sections((area.width, area.height), view.cell);
                        (x.cells, y.cells)
                    }
                    None => naive_ui::Thumbnail::fit_cells(
                        thumbnail.size,
                        (area.width.min(1000), area.height.min(1000)),
                        thumbnail.cell,
                    ),
                };
                let image = Rect::new(
                    area.x + (area.width - width) / 2,
                    area.y + (area.height - height) / 2,
                    width,
                    height,
                );
                let mut hit = image;
                let mut deferred = false;
                let base = palette.base_rgb();
                if let Some(graphic) = thumbnail.graphic.clone() {
                    let mut strip = Strip::viewport(
                        graphic,
                        image,
                        area,
                        *viewport,
                        thumbnail.clone(),
                        surface,
                    );
                    if *clickable {
                        hit = strip.hit_area(thumbnail.cell);
                    }
                    deferred = single && strip.defer_samples(base);
                    dialog.graphics.push(strip);
                }
                if !deferred {
                    crate::graphics::draw_samples(
                        frame.buffer_mut(),
                        thumbnail,
                        *viewport,
                        area,
                        image,
                        base,
                    );
                }
                if *clickable {
                    dialog.clicks.push((hit, index));
                }
                if *scrollable {
                    dialog.scrolls.push((area, index));
                }
                if *draggable {
                    dialog.drags.push((area, index));
                }
            }
            FloatNode::Text {
                lines,
                layout,
                clickable,
                scrollable,
            } => {
                dialog.texts.push(area);
                crate::widgets::text(
                    frame,
                    palette,
                    area,
                    lines,
                    *layout,
                    &mut dialog.graphics,
                    |_, _| {},
                );
                if *clickable {
                    dialog.clicks.push((area, index));
                }
                if *scrollable {
                    dialog.scrolls.push((area, index));
                }
            }
            FloatNode::Field { placeholder } => {
                let Some(float) = float else { continue };
                dialog.field = true;
                if let Some(at) = editors.float(float).draw(
                    frame,
                    area,
                    placeholder,
                    Some(float.mode),
                    &[],
                    palette,
                ) {
                    frame.set_cursor_position(at);
                }
            }
        }
    }
    dialog
}

/// Keys pressed so far for a sequence such as `gg`.
#[derive(Default)]
pub struct Pending {
    float: Option<FloatId>,
    keys: Vec<String>,
    /// The view where the left button went down and the last position.
    drag: Option<(usize, Position)>,
}

pub enum Reply {
    Command(Command),
    Redraw,
    Ignored,
}

pub(crate) fn canonical(key: &KeyEvent) -> Option<String> {
    let name = match key.code {
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Char(ch) => ch.to_string(),
        KeyCode::Enter => "CR".into(),
        KeyCode::BackTab => "Tab".into(),
        KeyCode::Backspace => "BS".into(),
        KeyCode::Delete => "Del".into(),
        KeyCode::Esc
        | KeyCode::Tab
        | KeyCode::Up
        | KeyCode::Down
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Home
        | KeyCode::End
        | KeyCode::PageUp
        | KeyCode::PageDown => format!("{:?}", key.code),
        _ => return None,
    };
    key_name(
        &name,
        key.modifiers.contains(KeyModifiers::CONTROL),
        key.modifiers.contains(KeyModifiers::ALT),
        key.modifiers.contains(KeyModifiers::SHIFT) || key.code == KeyCode::BackTab,
    )
}

/// The dialog receives every event. Nothing below it reacts until it closes.
pub fn event(
    map: &naive_client::Keymap,
    float: &Float,
    dialog: Option<&Dialog>,
    pending: &mut Pending,
    editors: &mut Editors,
    event: &Event,
) -> Reply {
    if pending.float != Some(float.id()) {
        *pending = Pending {
            float: Some(float.id()),
            ..Pending::default()
        };
    }
    let act = |action| Reply::Command(Command::Float(float.id(), action));
    if let Event::Mouse(mouse) = event {
        return dialog
            .and_then(|dialog| pointer(dialog, &mut pending.drag, mouse))
            .map_or(Reply::Ignored, act);
    }
    let field = dialog.is_some_and(|dialog| dialog.field);
    if let Event::Key(key) = event {
        if key.kind == KeyEventKind::Release {
            return Reply::Ignored;
        }
        let busy = field && float.mode == Mode::Normal && editors.float(float).busy();
        if (!busy || !pending.keys.is_empty())
            && let Some(name) = canonical(key)
        {
            let waiting = !pending.keys.is_empty();
            pending.keys.push(name);
            match float.find(&pending.keys) {
                KeyMatch::Complete => {
                    let keys = std::mem::take(&mut pending.keys).concat();
                    return act(FloatAction::Key(keys));
                }
                KeyMatch::Partial => return Reply::Ignored,
                KeyMatch::None => pending.keys.clear(),
            }
            if waiting {
                return Reply::Ignored;
            }
        }
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
            return act(FloatAction::Close);
        }
    }
    if field && let Some(edit) = editors.float_keys(float, map).field(float, event) {
        return match edit {
            Edit::Changed(command) => Reply::Command(command),
            Edit::Cursor => Reply::Redraw,
        };
    }
    if matches!(event, Event::Key(key) if key.code == KeyCode::Esc) {
        return act(FloatAction::Close);
    }
    Reply::Ignored
}

fn pointer(
    dialog: &Dialog,
    drag: &mut Option<(usize, Position)>,
    mouse: &MouseEvent,
) -> Option<FloatAction> {
    let point = Position::new(mouse.column, mouse.row);
    let under = |views: &[(Rect, usize)]| {
        let found = views.iter().find(|(area, _)| area.contains(point));
        found.map(|&(area, view)| (view, area))
    };
    if let MouseEventKind::Drag(MouseButton::Left) = mouse.kind {
        let (view, last) = drag.as_mut()?;
        let from = std::mem::replace(last, point);
        let moved = |to: u16, from: u16| i32::from(to) - i32::from(from);
        let (columns, rows) = (moved(point.x, from.x), moved(point.y, from.y));
        return (columns != 0 || rows != 0).then_some(FloatAction::Drag {
            view: *view,
            columns,
            rows,
        });
    }
    if matches!(mouse.kind, MouseEventKind::Down(_) | MouseEventKind::Up(_)) {
        *drag = None;
    }
    let step = match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if !dialog.area.contains(point) => {
            return Some(FloatAction::Close);
        }
        MouseEventKind::Down(MouseButton::Left) => {
            *drag = under(&dialog.drags).map(|(view, _)| (view, point));
            let (view, area) = under(&dialog.clicks)?;
            let row = usize::from(point.y - area.y);
            return Some(FloatAction::Click { view, row });
        }
        MouseEventKind::ScrollUp => -1,
        MouseEventKind::ScrollDown => 1,
        _ => return None,
    };
    let (view, area) = under(&dialog.scrolls)?;
    let at = Pointer {
        column: point.x - area.x,
        row: point.y - area.y,
        width: area.width,
        height: area.height,
    };
    Some(FloatAction::Scroll { view, step, at })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn a_drag_continues_outside_its_view_until_the_release() {
        let area = Rect::new(2, 1, 10, 5);
        let dialog = Dialog {
            graphics: Vec::new(),
            area: Rect::new(0, 0, 20, 10),
            field: false,
            has_image: false,
            clicks: Vec::new(),
            scrolls: vec![(area, 3)],
            drags: vec![(area, 3)],
            texts: Vec::new(),
        };
        let left = MouseButton::Left;
        let mut drag = None;
        let mut send = |kind, column, row| {
            let mouse = MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            pointer(&dialog, &mut drag, &mouse)
        };
        assert_eq!(send(MouseEventKind::Drag(left), 5, 3), None);
        assert_eq!(send(MouseEventKind::Down(left), 5, 3), None);
        let moved = |columns, rows| {
            Some(FloatAction::Drag {
                view: 3,
                columns,
                rows,
            })
        };
        assert_eq!(send(MouseEventKind::Drag(left), 7, 2), moved(2, -1));
        assert_eq!(send(MouseEventKind::Drag(left), 7, 2), None);
        assert_eq!(send(MouseEventKind::Drag(left), 0, 2), moved(-7, 0));
        assert_eq!(send(MouseEventKind::Up(left), 0, 2), None);
        assert_eq!(send(MouseEventKind::Drag(left), 5, 3), None);

        let at = Pointer {
            column: 3,
            row: 2,
            width: 10,
            height: 5,
        };
        let expected = Some(FloatAction::Scroll {
            view: 3,
            step: -1,
            at,
        });
        assert_eq!(send(MouseEventKind::ScrollUp, 5, 3), expected);
        assert_eq!(send(MouseEventKind::ScrollUp, 1, 3), None);
    }

    #[test]
    fn every_border_keeps_the_labels_in_the_same_cells() {
        let rows = |border| framed(border, 12);
        assert_eq!(
            rows(Border::Single),
            ["┌Name───1/2┐", "├──────────┤", "└───────Esc┘"]
        );
        assert_eq!(
            rows(Border::Rounded),
            ["╭Name───1/2╮", "├──────────┤", "╰───────Esc╯"]
        );
        assert_eq!(
            rows(Border::Double),
            ["╔Name═══1/2╗", "╟──────────╢", "╚═══════Esc╝"]
        );
        assert_eq!(
            rows(Border::None),
            [" Name   1/2 ", " ────────── ", "        Esc "]
        );
    }

    #[test]
    fn frames_narrower_than_their_border_still_draw() {
        for border in [
            Border::None,
            Border::Single,
            Border::Rounded,
            Border::Double,
        ] {
            for width in 1..=3 {
                let rows = framed(border, width);
                assert_eq!(rows.len(), 3);
                assert!(
                    rows.iter()
                        .all(|row| row.chars().count() == usize::from(width))
                );
            }
        }
    }

    /// Paint a labelled frame of 3 rows around a rule.
    fn framed(border: Border, width: u16) -> Vec<String> {
        let bounds = Bounds {
            x: 0,
            y: 0,
            width,
            height: 3,
        };
        let label = |text: &str| {
            vec![Span {
                text: text.into(),
                ..Default::default()
            }]
        };
        let frame = FloatNode::Frame(naive_ui::FrameView {
            title: label("Name"),
            status: label("1/2"),
            footer: label("Esc"),
            style: "accent".into(),
            border,
            ..Default::default()
        });
        let rule = Bounds {
            x: 1,
            y: 1,
            width: width.saturating_sub(2),
            height: 1,
        };
        let view = FloatView {
            bounds,
            dim: true,
            background: "float".into(),
            views: vec![(bounds, frame), (rule, FloatNode::Rule)],
            redraw_after: None,
        };
        let float = Float::new(Mode::Normal, String::new(), vec![]);
        let mut terminal = Terminal::new(TestBackend::new(width, 3)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    Layer::Active(&float),
                    &view,
                    &mut Editors::default(),
                    &Palette(Default::default()),
                );
            })
            .unwrap();
        let cells = terminal.backend().buffer().content();
        let text = |row: &[ratatui::buffer::Cell]| row.iter().map(|c| c.symbol()).collect();
        cells.chunks(width.into()).map(text).collect()
    }

    fn painted(offset: u16, from_end: bool, height: Option<u16>) -> String {
        let layout = naive_ui::TextLayout {
            wrap: true,
            offset,
            from_end,
        };
        let lines = vec![Line {
            graphics: vec![],
            spans: vec![Span {
                text: "aaaa bbbb cccc dddd".into(),
                ..Default::default()
            }],
            background: None,
        }];
        let bounds = Bounds {
            x: 0,
            y: 0,
            width: 6,
            height: height.unwrap_or_else(|| layout.height(&lines, 6, 2)),
        };
        let node = FloatNode::Text {
            lines,
            layout,
            clickable: false,
            scrollable: false,
        };
        let view = FloatView {
            bounds,
            dim: true,
            background: "float".into(),
            views: vec![(bounds, node)],
            redraw_after: None,
        };
        let float = Float::new(Mode::Normal, String::new(), vec![]);
        let mut terminal = Terminal::new(TestBackend::new(6, 2)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    Layer::Active(&float),
                    &view,
                    &mut Editors::default(),
                    &Palette(Default::default()),
                );
            })
            .unwrap();
        let cells = terminal.backend().buffer().content().iter();
        cells.map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn wrapped_text_scrolls_from_either_end_and_stops_at_the_other() {
        let painted = |offset, from_end| painted(offset, from_end, Some(2));
        assert_eq!(painted(0, false), "aaaa  bbbb  ");
        assert_eq!(painted(99, false), "cccc  dddd  ");
        assert_eq!(painted(0, true), "cccc  dddd  ");
        assert_eq!(painted(1, true), "bbbb  cccc  ");
        assert_eq!(painted(99, true), "aaaa  bbbb  ");
    }

    #[test]
    fn measured_wrapped_text_skips_rows_from_the_requested_end() {
        assert_eq!(painted(1, false, None), "bbbb  cccc  ");
        assert_eq!(painted(3, false, None), "dddd        ");
        assert_eq!(painted(3, true, None), "aaaa        ");
        assert_eq!(painted(4, true, None), "            ");
    }
}
