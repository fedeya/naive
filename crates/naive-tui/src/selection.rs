//! Select visible text with the mouse. The area under the pointer keeps the
//! contents it had when the button went down, so streaming output cannot move
//! the text while someone selects it.
use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use naive_client::Command;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Modifier},
};
use unicode_width::UnicodeWidthStr;

use crate::palette::Palette;

/// Where a row shows text, without margins, guides or line numbers. A row that
/// nobody described counts as one line across its whole area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    pub area: Rect,
    /// Blanks where wrapping broke the line before this row. None starts a new line.
    pub join: Option<String>,
    /// Screen columns where the source has a tab.
    pub tabs: Vec<u16>,
}

/// The left button is down over text.
pub(crate) struct Press {
    origin: Position,
    /// The other end, once the pointer moved.
    head: Option<Position>,
    pub region: Rect,
    /// What a click does here. It waits, because this may become a selection.
    click: Option<Command>,
    cells: Buffer,
    lines: Vec<TextLine>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    /// The button is up, or this event has nothing to do with the selection.
    Forward,
    /// Something else happened first. The event still counts.
    Cancel,
    Consumed,
    Redraw,
    Run(Command),
}

impl Press {
    pub fn new(
        origin: Position,
        region: Rect,
        click: Option<Command>,
        screen: &Buffer,
        lines: &[TextLine],
    ) -> Self {
        let region = region.intersection(screen.area);
        let mut cells = Buffer::empty(region);
        for at in region.positions() {
            cells[at] = screen[at].clone();
        }
        let inside = |line: &&TextLine| region.contains(line.area.as_position());
        let lines = lines.iter().filter(inside).map(|line| TextLine {
            area: line.area.intersection(region),
            ..line.clone()
        });
        Self {
            origin,
            head: None,
            region,
            click,
            lines: lines.collect(),
            cells,
        }
    }

    /// Continue the gesture. Everything except `Consumed` and `Redraw` ends it.
    pub fn follow(&mut self, event: &Event) -> Follow {
        let selecting = self.head.is_some();
        let mouse = match event {
            Event::Mouse(mouse) => mouse,
            Event::FocusGained => return Follow::Forward,
            Event::Key(key) if key.kind == KeyEventKind::Release => return Follow::Forward,
            Event::Key(key) if key.code == KeyCode::Esc && selecting => {
                return Follow::Run(Command::SelectText(String::new()));
            }
            _ => return Follow::Cancel,
        };
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                let inside =
                    |at: u16, start: u16, end: u16| at.clamp(start, end.max(start + 1) - 1);
                let at = Position::new(
                    inside(mouse.column, self.region.left(), self.region.right()),
                    inside(mouse.row, self.region.top(), self.region.bottom()),
                );
                if self.head == Some(at) || (!selecting && at == self.origin) {
                    return Follow::Consumed;
                }
                self.head = Some(at);
                Follow::Redraw
            }
            MouseEventKind::Up(MouseButton::Left) if selecting => {
                Follow::Run(Command::SelectText(self.text()))
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.click.take().map_or(Follow::Cancel, Follow::Run)
            }
            // The release never arrived.
            MouseEventKind::Moved | MouseEventKind::Down(_) => Follow::Cancel,
            _ => Follow::Consumed,
        }
    }

    /// The selected columns of each row, from the first row to the last.
    fn rows(&self) -> impl Iterator<Item = (Rect, Option<&TextLine>)> {
        let head = self.head.unwrap_or(self.origin);
        let key = |at: Position| (at.y, at.x);
        let (from, to) = if key(self.origin) <= key(head) {
            (self.origin, head)
        } else {
            (head, self.origin)
        };
        (from.y..=to.y).map(move |y| {
            let line = self.lines.iter().find(|line| line.area.y == y);
            let whole = Rect::new(self.region.x, y, self.region.width, 1);
            let area = line.map_or(whole, |line| line.area);
            let mut left = area.left();
            let mut right = area.right();
            if y == from.y {
                left = left.max(from.x).min(right);
                // The second half of a wide character belongs to the first.
                if left > area.left() && self.cells[(left - 1, y)].symbol().width() > 1 {
                    left -= 1;
                }
            }
            if y == to.y {
                right = right.min(to.x + 1).max(left);
            }
            (Rect::new(left, y, right - left, 1), line)
        })
    }

    pub fn text(&self) -> String {
        let mut text = String::new();
        for (index, (area, line)) in self.rows().enumerate() {
            let mut row = String::new();
            let mut covered = 0;
            for at in area.positions() {
                if at.x < covered {
                    continue;
                }
                if line.is_some_and(|line| line.tabs.contains(&at.x)) {
                    covered = at.x + naive_ui::TAB.len() as u16;
                    row.push('\t');
                    continue;
                }
                let symbol = self.cells[at].symbol();
                covered = at.x + (symbol.width() as u16).max(1);
                row.push_str(symbol);
            }
            if index > 0 {
                let join = line.and_then(|line| line.join.as_deref());
                text.push_str(join.unwrap_or("\n"));
            }
            text.push_str(row.trim_end());
        }
        // A line break at the end would run a command pasted into a shell.
        text.truncate(text.trim_end().len());
        text
    }

    /// Show the area as it was, with the selection on top.
    pub fn draw(&self, buffer: &mut Buffer, palette: &Palette) {
        if self.head.is_none() {
            return;
        }
        for at in self.region.positions() {
            buffer[at] = self.cells[at].clone();
        }
        let color = palette.bg("text.selected");
        for (area, _) in self.rows() {
            for at in area.positions() {
                let cell = &mut buffer[at];
                if color == Color::Reset || cell.modifier.contains(Modifier::REVERSED) {
                    cell.modifier.toggle(Modifier::REVERSED);
                } else {
                    cell.bg = color;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEvent};

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn drag(press: &mut Press, column: u16, row: u16) -> Follow {
        press.follow(&mouse(MouseEventKind::Drag(MouseButton::Left), column, row))
    }

    fn press(origin: (u16, u16), lines: &[TextLine]) -> Press {
        let screen = Buffer::with_lines([
            "aside│ 1 one two  ",
            "aside│   three    ",
            "aside│ 2 日本 four",
            "aside│            ",
        ]);
        let region = Rect::new(6, 0, screen.area.width - 6, 4);
        Press::new(origin.into(), region, None, &screen, lines)
    }

    #[test]
    fn selections_stay_in_their_region_and_follow_the_direction_of_the_drag() {
        let mut down = press((9, 0), &[]);
        assert_eq!(drag(&mut down, 9, 0), Follow::Consumed);
        assert_eq!(drag(&mut down, 11, 0), Follow::Redraw);
        assert_eq!(down.text(), "one");
        // Leaving the region selects up to its edge.
        assert_eq!(drag(&mut down, 0, 1), Follow::Redraw);
        assert_eq!(down.text(), "one two");
        assert_eq!(drag(&mut down, 90, 90), Follow::Redraw);
        assert_eq!(down.text(), "one two\n   three\n 2 日本 four");
        let mut up = press((14, 1), &[]);
        drag(&mut up, 13, 0);
        assert_eq!(up.text(), "two\n   three");
    }

    #[test]
    fn wrapped_rows_join_and_decorations_stay_out() {
        let line = |y, join: Option<&str>| TextLine {
            area: Rect::new(9, y, 9, 1),
            join: join.map(Into::into),
            tabs: Vec::new(),
        };
        let lines = [line(0, None), line(1, Some(" ")), line(2, None)];
        let mut press = press((6, 0), &lines);
        drag(&mut press, 11, 2);
        assert_eq!(press.text(), "one two three\n日本");
        assert_eq!(drag(&mut press, 10, 2), Follow::Redraw);
        assert_eq!(press.text(), "one two three\n日");
        // Starting on the second half still takes the whole character.
        let mut half = super::tests::press((10, 2), &lines);
        drag(&mut half, 12, 2);
        assert_eq!(half.text(), "日本");
    }

    #[test]
    fn a_click_waits_for_the_release_and_a_drag_replaces_it() {
        let up = |x, y| mouse(MouseEventKind::Up(MouseButton::Left), x, y);
        let click = || {
            let mut press = press((9, 0), &[]);
            press.click = Some(Command::Quit);
            press
        };
        assert_eq!(click().follow(&up(9, 0)), Follow::Run(Command::Quit));
        let mut dragged = click();
        drag(&mut dragged, 11, 0);
        let copy = Command::SelectText("one".into());
        assert_eq!(dragged.follow(&up(11, 0)), Follow::Run(copy));
        assert_eq!(click().follow(&Event::FocusLost), Follow::Cancel);
        let escape = Event::Key(KeyCode::Esc.into());
        assert_eq!(click().follow(&escape), Follow::Cancel);
        let mut cancelled = click();
        drag(&mut cancelled, 11, 0);
        let nothing = Command::SelectText(String::new());
        assert_eq!(cancelled.follow(&escape), Follow::Run(nothing));
    }
}
