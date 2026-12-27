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

fn point(row: &SourceRow, column: u16) -> DocumentPoint {
    DocumentPoint {
        item: row.item.to_string(),
        line: row.line.clone(),
        byte: byte(row, column),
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
            anchor: point(row, x),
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

    fn covers_source(&self, hits: &Hits, head: Position) -> bool {
        let a = (self.origin.y, self.origin.x);
        let b = (head.y, head.x);
        let (start, end) = (a.min(b), a.max(b));
        hits.documents.iter().any(|(id, rect, row)| {
            *id == self.source.panel
                && row.generation == self.source.generation
                && row.revision == self.source.revision
                && (start.0..=end.0).contains(&rect.y)
                && (row.row_index.is_some()
                    || row.cells.iter().any(|(cols, bytes)| {
                        !bytes.is_empty()
                            && !cols.is_empty()
                            && (rect.y, rect.x + cols.start as u16) <= end
                            && (rect.y, rect.x + cols.end as u16) > start
                    }))
        })
    }

    pub fn finish(&self, hits: &Hits, head: Position) -> Follow {
        if !self.covers_source(hits, head) {
            return Follow::Dismiss;
        }
        let Some((_, row, x)) = self.endpoint(hits, head) else {
            return Follow::Dismiss;
        };
        Follow::Run(Command::SelectDocument(
            self.source.panel,
            Box::new(DocumentSelection {
                generation: self.source.generation,
                revision: self.source.revision,
                anchor: self.source.anchor.clone(),
                cursor: point(row, x),
            }),
        ))
    }

    pub fn draw(&self, hits: &Hits, buffer: &mut Buffer, palette: &Palette) {
        let Some(head) = self.head.filter(|&at| self.covers_source(hits, at)) else {
            return;
        };
        let Some((y, cursor, x)) = self.endpoint(hits, head) else {
            return;
        };
        let Some((origin, _, _)) = self.endpoint(hits, self.origin) else {
            return;
        };
        let a = (origin, self.source.anchor.byte);
        let b = (y, byte(cursor, x));
        let selected = a.min(b)..=a.max(b);
        for (id, rect, row) in &hits.documents {
            if *id != self.source.panel || row.generation != self.source.generation {
                continue;
            }
            if row.row_index.is_some() {
                let anchor = &self.source.anchor;
                if (selected.contains(&(rect.y, 0))
                    || row.item.as_ref() == anchor.item && row.line == anchor.line
                    || row.item == cursor.item && row.line == cursor.line)
                    && hits.panel_at(rect.as_position()) == Some(*id)
                {
                    palette.select(&mut buffer[rect.as_position()]);
                }
                continue;
            }
            for (cols, bytes) in row.cells.iter() {
                if selected.contains(&(rect.y, bytes.start)) {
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
