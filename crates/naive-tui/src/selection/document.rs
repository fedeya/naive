use super::*;
use naive_client::{DocumentPoint, DocumentSelection, PanelId};
use naive_ui::SourceRow;

pub(crate) struct Drag {
    panel: PanelId,
    generation: i64,
    revision: u64,
    anchor: DocumentPoint,
}

fn byte(row: &SourceRow, column: u16) -> usize {
    let x = usize::from(column);
    row.cells
        .iter()
        .filter(|(cols, _)| !cols.is_empty())
        .min_by_key(|(cols, _)| {
            cols.start
                .saturating_sub(x)
                .max((x + 1).saturating_sub(cols.end))
        })
        .map_or(row.byte, |(_, bytes)| bytes.start)
}

fn point(row: &SourceRow, byte: usize) -> DocumentPoint {
    DocumentPoint {
        item: row.item.to_string(),
        line: row.line.clone(),
        byte,
        row_index: row.row_index,
    }
}

fn hit(hits: &Hits, panel: PanelId, at: Position) -> Option<(u16, &SourceRow, u16)> {
    let (_, rect, row) = hits.documents.iter().rev().find(|(id, rect, _)| {
        *id == panel && rect.y <= at.y && (rect.left()..rect.right()).contains(&at.x)
    })?;
    let column = if at.y > rect.y {
        rect.width
    } else {
        at.x - rect.x
    };
    Some((rect.y, row, column))
}

impl Drag {
    pub fn start(hits: &Hits, origin: Position) -> Option<Self> {
        let panel = hits.panel_at(origin)?;
        let (_, row, x) = hit(hits, panel, origin)?;
        Some(Self {
            panel,
            generation: row.generation,
            revision: row.revision,
            anchor: point(row, byte(row, x)),
        })
    }
}

impl Press<Drag> {
    fn endpoint<'a>(&self, hits: &'a Hits, at: Position) -> Option<(u16, &'a SourceRow, u16)> {
        if hits.panel_at(at) != Some(self.source.panel) {
            return None;
        }
        let (y, row, x) = hit(hits, self.source.panel, at)?;
        (row.generation == self.source.generation && row.revision == self.source.revision)
            .then_some((y, row, x))
    }

    pub fn valid(&self, hits: &Hits) -> bool {
        hits.text_region(self.origin) == Some(self.region)
            && self.endpoint(hits, self.origin).is_some_and(|(_, row, x)| {
                row.item.as_ref() == self.source.anchor.item
                    && row.line == self.source.anchor.line
                    && row.row_index == self.source.anchor.row_index
                    && byte(row, x) == self.source.anchor.byte
            })
            && self.head.is_none_or(|at| self.endpoint(hits, at).is_some())
    }

    pub fn active(&self) -> Option<(PanelId, i64)> {
        self.head
            .map(|_| (self.source.panel, self.source.generation))
    }

    fn endpoints<'a>(&self, hits: &'a Hits, head: Position) -> Option<[(&'a SourceRow, usize); 2]> {
        let (_, a, x) = self.endpoint(hits, self.origin)?;
        let (_, b, y) = self.endpoint(hits, head)?;
        let start = (self.origin.y, self.origin.x);
        let end = (head.y, head.x);
        let (lo, hi) = (start.min(end), start.max(end));
        let exact = |row: &'a SourceRow, column: u16| {
            if !row.mapped {
                return Some((row, byte(row, column)));
            }
            row.cells
                .iter()
                .find(|(cols, _)| cols.contains(&usize::from(column)))
                .map(|(_, bytes)| (row, bytes.start))
        };
        let anchor = exact(a, x);
        let cursor = exact(b, y);
        let mut touched = false;
        let mut bounds = None;
        let key = |(row, byte): (&SourceRow, usize)| (row.number, byte);
        for (id, rect, row) in &hits.documents {
            if *id != self.source.panel
                || row.generation != self.source.generation
                || row.revision != self.source.revision
                || !(lo.0..=hi.0).contains(&rect.y)
            {
                continue;
            }
            let mut include = |at| {
                let point = (row, at);
                let (first, last) = bounds.get_or_insert((point, point));
                if key(point) < key(*first) {
                    *first = point
                }
                if key(point) > key(*last) {
                    *last = point
                }
            };
            if row.row_index.is_some() {
                touched = true;
                include(0);
            }
            for (cols, bytes) in row.cells.iter() {
                let left = rect.x + cols.start as u16;
                let right = rect.x + cols.end as u16;
                if bytes.is_empty()
                    || cols.is_empty()
                    || (rect.y, left) > hi
                    || (rect.y, right) <= lo
                {
                    continue;
                }
                touched |= !row.mapped || lo.1 != hi.1 || (left..right).contains(&lo.1);
                include(bytes.start);
                if touched && anchor.is_some() && cursor.is_some() {
                    break;
                }
            }
            if touched && let (Some(a), Some(b)) = (anchor, cursor) {
                return Some([a, b]);
            }
        }
        if !touched {
            return None;
        }
        let (first, last) = bounds?;
        let (from, to) = if start <= end {
            (first, last)
        } else {
            (last, first)
        };
        Some([anchor.unwrap_or(from), cursor.unwrap_or(to)])
    }

    pub fn finish(&self, hits: &Hits, head: Position) -> Follow {
        let Some([(a, x), (b, y)]) = self.endpoints(hits, head) else {
            return Follow::Dismiss;
        };
        Follow::Run(Command::SelectDocument(
            self.source.panel,
            Box::new(DocumentSelection {
                generation: self.source.generation,
                revision: self.source.revision,
                anchor: point(a, x),
                cursor: point(b, y),
            }),
        ))
    }

    pub fn draw(&self, hits: &Hits, buffer: &mut Buffer, palette: &Palette) {
        let Some([(anchor, x), (cursor, y)]) =
            self.head.and_then(|head| self.endpoints(hits, head))
        else {
            return;
        };
        let a = (anchor.number, x);
        let b = (cursor.number, y);
        let selected = a.min(b)..=a.max(b);
        for (id, rect, row) in &hits.documents {
            if *id != self.source.panel || row.generation != self.source.generation {
                continue;
            }
            if row.row_index.is_some() {
                if selected.contains(&(row.number, 0))
                    && hits.panel_at(rect.as_position()) == Some(*id)
                {
                    palette.select(&mut buffer[rect.as_position()]);
                }
                continue;
            }
            for (cols, bytes) in row.cells.iter() {
                if selected.contains(&(row.number, bytes.start)) {
                    for col in cols.clone() {
                        let at = Position::new(rect.x + col as u16, rect.y);
                        if hits.panel_at(at) == Some(self.source.panel) {
                            palette.select(&mut buffer[at]);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEvent};

    #[test]
    fn the_front_reader_owns_the_whole_grapheme_and_expires_with_its_frame() {
        let app = naive_client::App::default();
        let front = app.panels.prompt();
        let back = app.panels.transcript();
        let area = Rect::new(3, 4, 16, 1);
        let row = SourceRow {
            number: 0,
            mapped: false,
            generation: 10,
            revision: 3,
            item: "item".into(),
            line: "line".into(),
            byte: 5,
            row_index: None,
            cells: [(2..4, 5..8), (4..6, 8..12), (6..7, 12..15)].into(),
        };
        let mut hits = Hits::default();
        hits.panels.extend([(front, area), (back, area)]);
        hits.documents
            .extend([(back, area, row.clone()), (front, area, row)]);
        let mut press = Gesture::document(&hits, Position::new(6, 4), area, &mut None).unwrap();
        let mouse = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: 8,
                row: 4,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert_eq!(
            press.follow(&mouse(MouseEventKind::Drag(MouseButton::Left)), &hits),
            Follow::Redraw
        );
        assert!(press.valid(&hits));
        let Follow::Run(Command::SelectDocument(panel, range)) =
            press.follow(&mouse(MouseEventKind::Up(MouseButton::Left)), &hits)
        else {
            panic!("expected logical selection")
        };
        assert_eq!(panel, front);
        assert_eq!((range.anchor.byte, range.cursor.byte), (5, 8));
        hits.documents[1].2.revision += 1;
        assert!(!press.valid(&hits));
        hits.documents[1].2.revision -= 1;
        hits.documents[1].2.generation += 1;
        assert!(!press.valid(&hits));
        hits.documents.pop();
        assert!(!press.valid(&hits));
    }
}
