use std::{ops::Range, sync::Arc};

use pulldown_cmark::Alignment;

use super::{MediaSlot, Part, Renderer, Run, TextStyle, cells};
use crate::text::{Cells, Glyph, MUTED, cell_source, cell_text, glyphs, tabs, wrap};

/// A table column can break words longer than this.
const WORD: usize = 12;

enum CellLine {
    Text(Range<usize>),
    Image(MediaSlot),
}

#[derive(Default)]
pub(super) struct Table<'a> {
    pub(super) alignments: Vec<Alignment>,
    /// The first row names the columns.
    pub(super) header: bool,
    pub(super) header_image: bool,
    pub(super) rows: Vec<Vec<Vec<Run<'a>>>>,
}

impl<'a> Table<'a> {
    /// The names of the columns and the rows of a table drawn as a list.
    pub(super) fn records(&self) -> (&[Vec<Run<'a>>], &[Vec<Vec<Run<'a>>>]) {
        match self.rows.split_first() {
            Some((labels, body)) if self.header && !self.header_image && !body.is_empty() => {
                (labels, body)
            }
            _ => (&[], &self.rows),
        }
    }
}

/// What the borders and margins of a box leave for the text of its columns.
pub(super) fn box_room(width: usize, indent: usize, columns: usize) -> usize {
    width.saturating_sub(indent + 3 * columns + 1)
}

impl Renderer<'_> {
    pub(super) fn draw_table(&mut self, mut table: Table, source: usize) {
        let (media, cell_size) = self.media;
        table.header_image |= media.iter().any(|m| m.row == 0);
        if self.logical {
            return self.records(&table, source);
        }
        let mut rows: Vec<Vec<Vec<Glyph>>> = Vec::new();
        for row in &table.rows {
            rows.push(row.iter().map(|cell| glyphs(cell)).collect());
        }
        for image in media.iter().filter(|m| m.pure) {
            rows[image.row][image.col].clear();
        }
        for glyph in (rows.iter_mut().take(table.header.into()).flatten()).flatten() {
            glyph.style.bold = true;
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let size = |glyphs: &[Glyph]| glyphs.iter().map(|g| g.cells).sum::<usize>();
        let (mut widths, mut words) = (vec![1; columns], vec![1; columns]);
        for row in &rows {
            for (column, cell) in row.iter().enumerate() {
                for line in cell.split(|g| g.text == "\n") {
                    widths[column] = widths[column].max(size(line));
                    for word in line.split(|g| g.text == " ") {
                        words[column] = words[column].max(size(word).min(WORD));
                    }
                }
            }
        }
        let room = box_room(self.width, self.indent(), columns);
        for image in media {
            let natural = image.fit(usize::MAX, cell_size).0;
            widths[image.col] = widths[image.col].max(natural);
            words[image.col] = words[image.col].max(natural.min(WORD));
        }
        if words.iter().sum::<usize>() > room {
            return self.records(&table, source);
        }
        let (first, rest) = self.prefixes();
        let floors_sum = |height: usize| -> usize {
            widths
                .iter()
                .zip(&words)
                .map(|(width, word)| width.div_ceil(height).max(*word))
                .sum()
        };
        let (mut low, mut high) = (1, widths.iter().copied().max().unwrap_or(1));
        while low < high {
            let middle = (low + high) / 2;
            if floors_sum(middle) > room {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let floors: Vec<usize> = widths
            .iter()
            .zip(&words)
            .map(|(width, word)| width.div_ceil(low).max(*word))
            .collect();
        let mut spare = room - floors.iter().sum::<usize>();
        let mut order: Vec<_> = (0..columns).collect();
        order.sort_by_key(|column| widths[*column] - floors[*column]);
        for (i, column) in order.into_iter().enumerate() {
            let available = if media.is_empty() {
                spare
            } else {
                spare.div_ceil(columns - i)
            };
            let extra = available.min(widths[column] - floors[column]);
            widths[column] = floors[column] + extra;
            spare -= extra;
        }
        let mut lines: Vec<Vec<_>> = rows
            .iter()
            .map(|row| {
                let cells = row.iter().zip(&widths);
                cells
                    .map(|(cell, width)| {
                        wrap(cell, *width, true)
                            .into_iter()
                            .map(CellLine::Text)
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .collect();
        for (index, image) in media.iter().enumerate() {
            let cell = &mut lines[image.row][image.col];
            if image.pure {
                cell.clear();
            }
            let (width, height) = image.fit(widths[image.col], cell_size);
            let spare = widths[image.col] - width;
            let column = match table.alignments.get(image.col) {
                Some(Alignment::Right) => spare,
                Some(Alignment::Center) => spare / 2,
                _ => 0,
            };
            cell.extend((1..=height).map(|row| {
                CellLine::Image(MediaSlot {
                    index,
                    column,
                    width,
                    height,
                    row,
                })
            }));
        }
        let tall = lines.iter().flatten().any(|cell| cell.len() > 1);
        let rule = |left: &str, middle: &str, right: &str| {
            let line: Vec<_> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
            format!("{left}{}{right}", line.join(middle))
        };
        let indent = self::cells(&rest);
        let mut start = indent + 2;
        let columns: Arc<[_]> = (widths.iter())
            .map(|width| {
                let column = start..start + width;
                start += width + 3;
                column
            })
            .collect();
        let border = |renderer: &mut Self, prefix: &[Part], line: String, row: usize| {
            renderer
                .push(source, prefix, [(line.as_str(), MUTED)], None)
                .cells = Some(Box::new(Cells {
                row,
                ..Default::default()
            }));
            renderer.writer.fill();
        };
        border(self, &first, rule("┌", "┬", "┐"), 0);
        let max_pad = widths.iter().copied().max().unwrap_or(0);
        let spaces = " ".repeat(max_pad);
        let mut parts: Vec<(&str, TextStyle)> = Vec::new();
        let mut sources = Vec::new();
        let prefix_bytes: usize = rest.iter().map(|(text, _)| text.len()).sum();
        for (index, (row, wrapped)) in rows.iter().zip(&lines).enumerate() {
            let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
            for line in 0..height {
                parts.clear();
                parts.push(("│ ", MUTED));
                let mut bytes = prefix_bytes + "│ ".len();
                sources.clear();
                let mut at = None;
                let mut slots = Vec::new();
                let mut targets = Vec::new();
                let (mut found, mut breaks) = (Vec::with_capacity(widths.len()), Vec::new());
                for (column, width) in widths.iter().enumerate() {
                    let range = match wrapped.get(column).and_then(|c| c.get(line)) {
                        Some(CellLine::Text(part)) => Some(part.clone()),
                        Some(CellLine::Image(slot)) => {
                            slots.push(MediaSlot {
                                column: columns[column].start + slot.column,
                                ..*slot
                            });
                            None
                        }
                        None => None,
                    };
                    let drawn = range.is_some();
                    let part = range.unwrap_or_default();
                    let cell = row.get(column).map_or(&[][..], |cell| cell);
                    let text = &cell[part.clone()];
                    at = at.or(text.first().map(|g| g.source));
                    let space = width.saturating_sub(size(text));
                    let left = match table.alignments.get(column) {
                        Some(Alignment::Right) => space,
                        Some(Alignment::Center) => space / 2,
                        _ => 0,
                    };
                    let start = columns[column].start + left;
                    if !self.actions.is_empty() {
                        targets.push((start, text));
                    }
                    bytes += left;
                    if self.source.is_some() && drawn {
                        let part = part.clone();
                        bytes = cell_source(&mut sources, column, cell, part, start, bytes, false);
                    }
                    if !text.is_empty() {
                        cell_text(&mut found, column, cell, part, start);
                        breaks.extend(tabs(text, start));
                    }
                    if left > 0 {
                        parts.push((&spaces[..left], TextStyle::default()));
                    }
                    parts.extend(text.iter().map(|g| (g.text, g.style)));
                    let right = space - left;
                    if right > 0 {
                        parts.push((&spaces[..right], TextStyle::default()));
                    }
                    let border = if column + 1 < widths.len() {
                        " │ "
                    } else {
                        " │"
                    };
                    bytes += right + border.len();
                    parts.push((border, MUTED));
                }
                let actions = self.actions;
                let drawn = self.push(at.unwrap_or(source), &rest, parts.iter().copied(), None);
                for (offset, text) in targets {
                    drawn.map_actions(actions, text, offset);
                }
                drawn.tabs = breaks;
                drawn.cells = Some(Box::new(Cells {
                    row: index,
                    columns: columns.clone(),
                    text: found,
                    sources: sources.as_slice().into(),
                    media: vec![],
                }));
                for slot in slots {
                    slot.place(media, drawn);
                }
            }
            if index + 1 < rows.len() && (tall || (index == 0 && table.header)) {
                border(self, &rest, rule("├", "┼", "┤"), index);
            }
        }
        border(self, &rest, rule("└", "┴", "┘"), rows.len() - 1);
    }

    /// A table too narrow for its columns lists the cells of each row under the
    /// name of their column.
    fn records(&mut self, table: &Table, source: usize) {
        let (labels, body) = table.records();
        let mut at = source;
        let header = table.rows.len() - body.len();
        for (index, row) in body.iter().enumerate() {
            let (number, from) = (header + index, self.writer.rows.len());
            if index > 0 {
                let (_, rest) = self.prefixes();
                self.rule(at, &rest).cells = Some(Box::new(Cells {
                    row: number,
                    ..Default::default()
                }));
                self.writer.fill();
            }
            let mut empty = Vec::new();
            for (column, cell) in row.iter().enumerate() {
                at = cell.first().map_or(at, |run| run.source.start);
                let (media, cell_size) = self.media;
                let first = media.partition_point(|m| (m.row, m.col) < (number, column));
                let images = media[first..]
                    .iter()
                    .take_while(|m| (m.row, m.col) == (number, column));
                let pure = images.clone().any(|m| m.pure);
                let label_runs = cell;
                let cell = if pure { &[][..] } else { cell.as_slice() };
                let label = labels.get(column).into_iter().flatten().map(|run| Run {
                    text: run.text.replace('\n', " ").into(),
                    source: at..at,
                    style: TextStyle {
                        bold: true,
                        ..run.style
                    },
                    added: true,
                    single: run.single,
                });
                let mut runs: Vec<Run> = label.collect();
                if !runs.is_empty() {
                    let text = if cell.is_empty() { ":" } else { ": " };
                    runs.push(Run {
                        text: text.into(),
                        source: at..at,
                        style: MUTED,
                        added: true,
                        single: false,
                    });
                }
                runs.extend(cell.iter().cloned());
                if runs.is_empty() {
                    cell_text(&mut empty, column, &[], 0..0, 0);
                } else {
                    self.cell = Some((number, column));
                    self.block(&runs, at, None);
                    self.cell = None;
                }
                for (i, image) in images.enumerate() {
                    if self.logical {
                        self.media_line(image, if pure { label_runs } else { &[] });
                        continue;
                    }
                    let (first_prefix, rest) = self.prefixes();
                    let x = cells(&rest);
                    let (width, height) = image.fit(self.width.saturating_sub(x), cell_size);
                    let blank = " ".repeat(width);
                    for row in 1..=height {
                        let prefix = if row == 1 { &first_prefix } else { &rest };
                        let drawn =
                            self.push(at, prefix, [(blank.as_str(), TextStyle::default())], None);
                        drawn.cells = Some(Box::new(Cells {
                            row: number,
                            ..Default::default()
                        }));
                        MediaSlot {
                            index: first + i,
                            column: x,
                            width,
                            height,
                            row,
                        }
                        .place(media, drawn);
                    }
                }
            }
            if let Some(cells) = (self.writer.rows[from..].last_mut())
                .and_then(|row| row.cells.as_mut())
                .filter(|_| !empty.is_empty())
            {
                cells.text.extend(empty);
            }
        }
    }
}
