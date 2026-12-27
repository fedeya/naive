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
            Self::Document(d) => d.track(event, |p, at| p.finish(hits, at)),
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
    /// Screen columns where the source has a tab.
    pub tabs: Vec<u16>,
    /// The cell of a table that holds this text. The area leaves out what the
    /// layout adds, and is empty if the row shows no text of the cell. A cell
    /// where the pointer has no place says that the row is a border.
    pub cell: Option<Cell>,
}

impl TextLine {
    /// The cell, unless this is a border.
    fn text_cell(&self) -> Option<Cell> {
        self.cell.filter(|cell| cell.left < cell.right)
    }
}

/// A cell reads as one line however many rows it takes. A tab separates the
/// cells of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Different for every table in the region.
    pub table: usize,
    pub row: usize,
    pub column: usize,
    /// Columns of the screen where the pointer is over this cell.
    pub left: u16,
    pub right: u16,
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
    cells: Buffer,
    lines: Vec<TextLine>,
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
            source: Snapshot {
                lines: lines.collect(),
                cells,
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
    fn rows(&self) -> Vec<(Rect, Option<&TextLine>)> {
        let mut starts: Vec<(Cell, u16)> = Vec::new();
        for line in &self.source.lines {
            if let Some(cell) = line.text_cell()
                && !starts.iter().any(|(other, _)| same_row(*other, cell))
            {
                starts.push((cell, line.area.y));
            }
        }
        let key = |line: &TextLine| match line.text_cell() {
            Some(cell) => {
                let start = starts.iter().find(|(other, _)| same_row(*other, cell));
                let start = start.map_or(line.area.y, |(_, y)| *y);
                (start, cell.column, line.area.y)
            }
            None => (line.area.y, 0, line.area.y),
        };
        let place = |at: Position| {
            let cells = self.source.lines.iter().filter(|line| line.area.y == at.y);
            let cells = cells.filter_map(|line| Some((line, line.text_cell()?)));
            let nearest = cells.min_by_key(|(line, cell)| {
                let area = line.area;
                let text = distance(at.x, area.left(), area.right());
                (distance(at.x, cell.left, cell.right), area.is_empty(), text)
            });
            match nearest {
                Some((line, cell)) => {
                    let inside = (cell.left..cell.right).contains(&at.x);
                    ((key(line), at.x), inside.then_some(cell))
                }
                None => (((at.y, 0, at.y), at.x), None),
            }
        };
        let (mut from, mut to) = (place(self.origin), place(self.head.unwrap_or(self.origin)));
        if from.0 > to.0 {
            std::mem::swap(&mut from, &mut to);
        }
        let column = match (from.1, to.1) {
            (Some(a), Some(b)) if (a.table, a.column) == (b.table, b.column) => Some(a),
            _ => None,
        };
        let ((from, start), (to, end)) = (from.0, to.0);
        let part = |key, area: Rect| {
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
        let mut rows = Vec::new();
        for y in self.region.top()..self.region.bottom() {
            let mut described = false;
            for line in self.source.lines.iter().filter(|line| line.area.y == y) {
                described = true;
                let key = key(line);
                let border = line.cell.is_some() && line.text_cell().is_none();
                let other = column.is_some_and(|a| {
                    line.cell
                        .is_none_or(|b| (a.table, a.column) != (b.table, b.column))
                });
                if !border && !other && (from..=to).contains(&key) {
                    rows.push((key, part(key, line.area), Some(line)));
                }
            }
            let key = (y, 0, y);
            if !described && (from..=to).contains(&key) {
                let area = Rect::new(self.region.x, y, self.region.width, 1);
                rows.push((key, part(key, area), None));
            }
        }
        rows.sort_by_key(|(key, area, _)| (*key, area.x));
        rows.into_iter()
            .map(|(_, area, line)| (area, line))
            .collect()
    }

    /// The characters on part of a row.
    fn read(&self, area: Rect, line: Option<&TextLine>) -> String {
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
            let symbol = self.source.cells[at].symbol();
            covered = at.x + (symbol.width() as u16).max(1);
            row.push_str(symbol);
        }
        row
    }

    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut last: Option<(Option<Cell>, u16)> = None;
        let mut blanks: Option<String> = None;
        for (area, line) in self.rows() {
            let row = self.read(area, line);
            let cell = line.and_then(|line| line.cell);
            let join = line.and_then(|line| line.join.as_deref());
            match (last.replace((cell, area.y)), cell) {
                (Some((Some(a), y)), Some(b)) if same_row(a, b) && a.column == b.column => {
                    if let Some(blanks) = &mut blanks
                        && y != area.y
                    {
                        match join {
                            Some(join) => blanks.push_str(join),
                            None if blanks.is_empty() => blanks.push(' '),
                            None => {}
                        }
                    }
                }
                (before, cell) => {
                    blanks = None;
                    match (before, cell) {
                        (None, _) => {}
                        (Some((Some(a), _)), Some(b)) if same_row(a, b) => text.push('\t'),
                        (_, None) => text.push_str(join.unwrap_or("\n")),
                        _ => text.push('\n'),
                    }
                }
            }
            if cell.is_none() {
                text.push_str(row.trim_end());
            } else if !row.is_empty() {
                text.extend(blanks.replace(String::new()));
                text.push_str(&row);
            }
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
        for (area, _) in self.rows() {
            for at in area.positions() {
                palette.select(&mut buffer[at]);
            }
        }
    }
}

fn distance(x: u16, left: u16, right: u16) -> u16 {
    left.saturating_sub(x).max((x + 1).saturating_sub(right))
}

fn same_row(a: Cell, b: Cell) -> bool {
    (a.table, a.row) == (b.table, b.row)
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
            tabs: Vec::new(),
            cell: None,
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
    fn tables_read_cell_by_cell_without_their_box() {
        let screen = Buffer::with_lines([
            "intro        ",
            "┌─────┬────┐ ",
            "│ a b │  1 │ ",
            "│ c   │    │ ",
            "├─────┼────┤ ",
            "│     │ 22 │ ",
            "└─────┴────┘ ",
            "┌───┐        ",
            "│ z │        ",
        ]);
        let cell = |table, row, column| (table, row, column);
        let line = |x, y, width, (table, row, column)| {
            let (left, right) = [(2, 5), (8, 10)][column];
            let right = if x == 0 { left } else { right };
            TextLine {
                area: Rect::new(x, y, width, 1),
                join: None,
                tabs: Vec::new(),
                cell: Some(Cell {
                    table,
                    row,
                    column,
                    left,
                    right,
                }),
            }
        };
        let lines = [
            line(0, 1, 0, cell(1, 0, 0)),
            line(2, 2, 3, cell(1, 0, 0)),
            line(9, 2, 1, cell(1, 0, 1)),
            line(2, 3, 1, cell(1, 0, 0)),
            line(8, 3, 0, cell(1, 0, 1)),
            line(0, 4, 0, cell(1, 0, 0)),
            line(2, 5, 0, cell(1, 1, 0)),
            line(8, 5, 2, cell(1, 1, 1)),
            line(0, 6, 0, cell(1, 1, 0)),
            line(0, 7, 0, cell(2, 0, 0)),
            line(2, 8, 1, cell(2, 0, 0)),
        ];
        let select = |from: (u16, u16), to: (u16, u16)| {
            let mut press = Press::new(from.into(), screen.area, None, &screen, &lines);
            drag(&mut press, to.0, to.1);
            let areas: Vec<_> = press.rows().into_iter().map(|(area, _)| area).collect();
            (press.text(), areas)
        };
        let (text, areas) = select((0, 0), (12, 8));
        assert_eq!(text, "intro\na b c\t1\n\t22\nz");
        assert!(areas.contains(&Rect::new(2, 3, 1, 1)));
        assert!(areas.iter().all(|area| area.y == 0 || area.x >= 2));
        assert_eq!(select((4, 2), (8, 5)).0, "b c\t1\n\t2");
        assert_eq!(select((9, 2), (2, 3)).0, "c\t1");
        assert_eq!(select((2, 2), (2, 3)).0, "a b c");
        assert_eq!(select((9, 2), (9, 5)).0, "1\n22");
        assert_eq!(select((9, 5), (8, 2)).0, "1\n22");
        assert_eq!(select((2, 5), (2, 8)).0, "\t22\nz");
        assert_eq!(select((0, 1), (12, 1)).0, "");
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
