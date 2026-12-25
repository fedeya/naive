//! Attributes of embedded programs that a Ratatui cell cannot hold.
use std::{
    collections::HashMap,
    io::{self, Write},
    sync::Arc,
};

use ratatui::{
    backend::{Backend, CrosstermBackend},
    buffer::{Buffer, Cell},
    layout::Position,
    style::Modifier,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Decoration {
    /// The SGR 4 subparameter of anything but a plain underline, or zero.
    pub underline: u8,
    pub link: Option<Arc<str>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Decorated {
    pub at: Position,
    pub symbol: String,
    pub decoration: Decoration,
}

pub(crate) type Decorations = HashMap<Position, Decoration>;

/// Leave out cells that something else covered later in the same frame.
pub(crate) fn visible(cells: Vec<Decorated>, buffer: &Buffer) -> Decorations {
    cells
        .into_iter()
        .filter(|cell| {
            buffer.cell(cell.at).is_some_and(|shown| {
                shown.symbol() == cell.symbol
                    && (cell.decoration.underline == 0
                        || shown.modifier.contains(Modifier::UNDERLINED))
            })
        })
        .map(|cell| (cell.at, cell.decoration))
        .collect()
}

/// Print the cells that changed, including those where only the decoration did.
/// Return whether that moved the cursor.
pub(crate) fn paint(
    out: &mut Vec<u8>,
    (shown, shown_decorations): (&Buffer, &Decorations),
    (next, decorations): (&Buffer, &Decorations),
) -> io::Result<bool> {
    let mut cells = shown.diff_iter(next).peekable();
    if shown_decorations.is_empty() && decorations.is_empty() {
        let moved = cells.peek().is_some();
        if moved {
            CrosstermBackend::new(out).draw(cells)?;
        }
        return Ok(moved);
    }
    let mut changed: HashMap<_, _> = cells
        .map(|(x, y, cell)| (Position::new(x, y), cell))
        .collect();
    for at in shown_decorations.keys().chain(decorations.keys()) {
        if shown_decorations.get(at) != decorations.get(at)
            && let Some(cell) = next.cell(*at)
        {
            changed.insert(*at, cell);
        }
    }
    let mut changed: Vec<_> = changed.into_iter().collect();
    changed.sort_unstable_by_key(|(at, _)| (at.y, at.x));
    for run in changed.chunk_by(|(a, _), (b, _)| decorations.get(a) == decorations.get(b)) {
        let Some(decoration) = decorations.get(&run[0].0) else {
            let cells = run.iter().map(|(at, cell)| (at.x, at.y, *cell));
            CrosstermBackend::new(&mut *out).draw(cells)?;
            continue;
        };
        if let Some(link) = &decoration.link {
            write!(out, "\x1b]8;;{link}\x1b\\")?;
        }
        let mut cells: Vec<Cell> = run.iter().map(|(_, cell)| (*cell).clone()).collect();
        if decoration.underline != 0 {
            // Terminals that only know plain underlines ignore the second one.
            write!(out, "\x1b[4m\x1b[4:{}m", decoration.underline)?;
            for cell in &mut cells {
                cell.modifier.remove(Modifier::UNDERLINED);
            }
        }
        let cells = run.iter().zip(&cells);
        CrosstermBackend::new(&mut *out).draw(cells.map(|((at, _), cell)| (at.x, at.y, cell)))?;
        if decoration.link.is_some() {
            out.extend_from_slice(b"\x1b]8;;\x1b\\");
        }
    }
    Ok(!changed.is_empty())
}
