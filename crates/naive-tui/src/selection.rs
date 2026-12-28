//! Document gestures track a published reader. Other surfaces freeze visible text on press.
use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use naive_client::Command;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
};
use unicode_width::UnicodeWidthStr;

use crate::{input::Hits, palette::Palette};
mod document;

pub(crate) enum Gesture {
    Screen(Press),
    Document(Press<document::Drag>),
}

impl Gesture {
    pub fn document(
        hits: &Hits,
        origin: Position,
        region: Rect,
        click: &mut Option<Command>,
    ) -> Option<Self> {
        let source = document::Drag::start(hits, origin)?;
        Some(Self::Document(Press {
            origin,
            region,
            head: None,
            click: click.take(),
            source,
        }))
    }

    pub fn active_document(&self) -> Option<(naive_client::PanelId, i64)> {
        match self {
            Self::Document(d) => d.active(),
            Self::Screen(_) => None,
        }
    }

    pub fn valid(&self, hits: &Hits) -> bool {
        match self {
            Self::Screen(p) => hits.text_region(p.region.as_position()) == Some(p.region),
            Self::Document(d) => d.valid(hits),
        }
    }

    pub fn follow(&mut self, event: &Event, hits: &Hits) -> Follow {
        match self {
            Self::Screen(p) => p.follow(event),
            Self::Document(d) => d.follow_document(event, hits),
        }
    }

    pub fn draw(&self, hits: &Hits, buffer: &mut Buffer, palette: &Palette) {
        match self {
            Self::Screen(p) => p.draw(buffer, palette),
            Self::Document(d) => d.draw(hits, buffer, palette),
        }
    }
}

/// Where a row shows text, without margins, guides or line numbers. A row that
/// nobody described counts as one line across its whole area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    pub area: Rect,
    /// Blanks where wrapping broke the line before this row. None starts a new line.
    pub join: Option<String>,
}

/// The left button is down over text.
pub(crate) struct Press<T = Snapshot> {
    origin: Position,
    /// The other end, once the pointer moved.
    head: Option<Position>,
    pub region: Rect,
    /// What a click does here. It waits, because this may become a selection.
    click: Option<Command>,
    source: T,
}

pub(crate) struct Snapshot {
    lines: Vec<TextLine>,
    cells: Buffer,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    /// The button is up, or this event has nothing to do with the selection.
    Forward,
    /// Something else happened first. The event still counts.
    Cancel,
    Dismiss,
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
        Self {
            origin,
            head: None,
            region,
            click,
            source: Snapshot {
                cells,
                lines: lines
                    .iter()
                    .filter(|line| region.contains(line.area.as_position()))
                    .cloned()
                    .collect(),
            },
        }
    }

    /// Undo passive layers in reverse so the first one restores the original
    /// text where two overlap. The snapshot already includes any active dialog.
    pub fn uncover(&mut self, covered: &[Buffer]) {
        for layer in covered.iter().rev() {
            for at in self.region.intersection(layer.area).positions() {
                self.source.cells[at] = layer[at].clone();
            }
        }
    }

    pub fn follow(&mut self, event: &Event) -> Follow {
        match self.track(event, |p, _| Follow::Run(Command::SelectText(p.text()))) {
            Follow::Dismiss => Follow::Run(Command::SelectText(String::new())),
            other => other,
        }
    }
}

impl<T> Press<T> {
    fn track(&mut self, event: &Event, finish: impl FnOnce(&Self, Position) -> Follow) -> Follow {
        let selecting = self.head.is_some();
        let mouse = match event {
            Event::Mouse(mouse) => mouse,
            Event::FocusGained => return Follow::Forward,
            Event::Key(key) if key.kind == KeyEventKind::Release => return Follow::Forward,
            Event::Key(key) if key.code == KeyCode::Esc && selecting => {
                return Follow::Dismiss;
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
            MouseEventKind::Up(MouseButton::Left) => match self.head {
                Some(at) => finish(self, at),
                None => self.click.take().map_or(Follow::Cancel, Follow::Run),
            },
            MouseEventKind::Moved | MouseEventKind::Down(_) => Follow::Cancel,
            _ => Follow::Consumed,
        }
    }
}

impl Press {
    /// The selected part of each piece of text, in the order it reads. A row of
    /// a table reads cell by cell, so a selection takes the same text however
    /// the table is drawn.
    fn rows(&self) -> impl Iterator<Item = Rect> + '_ {
        let a = self.origin;
        let b = self.head.unwrap_or(a);
        let (a, b) = if (a.y, a.x) <= (b.y, b.x) {
            (a, b)
        } else {
            (b, a)
        };
        let (from, start, to, end) = (a.y, a.x, b.y, b.x);
        let part = move |key, area: Rect| {
            let (mut left, mut right) = (area.left(), area.right());
            if key == from {
                left = left.max(start).min(right);
                if left > area.left() && self.source.cells[(left - 1, area.y)].symbol().width() > 1
                {
                    left -= 1;
                }
            }
            if key == to {
                right = right.min(end + 1).max(left);
            }
            Rect::new(left, area.y, right - left, 1)
        };
        self.region
            .rows()
            .filter(move |r| (from..=to).contains(&r.y))
            .map(move |r| {
                part(
                    r.y,
                    self.line(r).map_or(r, |line| line.area.intersection(r)),
                )
            })
    }

    /// The characters on part of a row.
    fn line(&self, area: Rect) -> Option<&TextLine> {
        self.source.lines.iter().find(|l| l.area.y == area.y)
    }
    fn read(&self, area: Rect) -> String {
        let mut row = String::new();
        let mut covered = 0;
        for at in area.positions() {
            if at.x < covered {
                continue;
            }
            let symbol = self.source.cells[at].symbol();
            covered = at.x + (symbol.width() as u16).max(1);
            row.push_str(symbol);
        }
        row
    }

    pub fn text(&self) -> String {
        let mut text = String::new();
        for (index, area) in self.rows().enumerate() {
            if index > 0 {
                text.push_str(
                    self.line(area)
                        .and_then(|l| l.join.as_deref())
                        .unwrap_or("\n"),
                );
            }
            text.push_str(self.read(area).trim_end());
        }
        text.truncate(text.trim_end().len());
        text
    }

    /// Show the area as it was, with the selection on top.
    pub fn draw(&self, buffer: &mut Buffer, palette: &Palette) {
        if self.head.is_none() {
            return;
        }
        for at in self.region.positions() {
            buffer[at] = self.source.cells[at].clone();
        }
        for area in self.rows() {
            for at in area.positions() {
                palette.select(&mut buffer[at]);
            }
        }
    }
}

#[cfg(test)]
mod tables;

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
        assert_eq!(drag(&mut down, 0, 1), Follow::Redraw);
        assert_eq!(down.text(), "one two");
        assert_eq!(drag(&mut down, 90, 90), Follow::Redraw);
        assert_eq!(down.text(), "one two\n   three\n 2 日本 four");
        let mut up = press((14, 1), &[]);
        drag(&mut up, 13, 0);
        assert_eq!(up.text(), "two\n   three");
    }

    #[test]
    fn overlapping_floats_restore_only_the_part_inside_the_selection_region() {
        let mut press = press((6, 0), &[]);
        let mut lower = Buffer::with_lines(["xxabcdef"]);
        lower.area.x = 4;
        let mut upper = Buffer::with_lines(["XXgh"]);
        upper.area.x = 10;
        press.uncover(&[lower, upper]);
        drag(&mut press, 13, 0);
        assert_eq!(press.text(), "abcdefgh");
    }

    #[test]
    fn wrapped_rows_join_and_decorations_stay_out() {
        let line = |y, join: Option<&str>| TextLine {
            area: Rect::new(9, y, 9, 1),
            join: join.map(Into::into),
        };
        let lines = [line(0, None), line(1, Some(" ")), line(2, None)];
        let mut press = press((6, 0), &lines);
        drag(&mut press, 11, 2);
        assert_eq!(press.text(), "one two three\n日本");
        assert_eq!(drag(&mut press, 10, 2), Follow::Redraw);
        assert_eq!(press.text(), "one two three\n日");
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
