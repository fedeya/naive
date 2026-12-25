//! Native images belong to the outer terminal. Only encoded, worker-generated
//! PNGs reach this writer. A child PTY cannot supply terminal commands here.
use std::{
    collections::BTreeMap,
    io::{self, Write},
    sync::Arc,
};

use crossterm::{cursor::MoveTo, queue};
use naive_ui::{Graphic, PixelRow, Section, Viewport};
use ratatui::{buffer::Buffer, layout::Rect};

#[derive(Debug)]
pub(crate) struct Strip {
    image: Arc<Graphic>,
    pub(crate) area: Rect,
    layout: Layout,
}

#[derive(Debug)]
enum Layout {
    Inline { first: u16, total: u16 },
    Centered { bounds: Rect },
    Viewport { bounds: Rect, view: Viewport },
}

pub(crate) fn line(
    row: &PixelRow,
    palette: &crate::palette::Palette,
) -> ratatui::text::Line<'static> {
    use ratatui::style::Stylize;
    ratatui::text::Line::from_iter(
        row.cells
            .iter()
            .map(|&[top, bottom]| "▀".fg(palette.pixel(top)).bg(palette.pixel(bottom))),
    )
}

pub(crate) fn record(strips: &mut Vec<Strip>, area: Rect, row: &PixelRow) {
    let Some(image) = &row.graphic else { return };
    if let Some(last) = strips.last_mut()
        && Arc::ptr_eq(&last.image, image)
        && last.area.x == area.x
        && last.area.bottom() == area.y
        && let Layout::Inline { first, .. } = last.layout
        && first + last.area.height == row.index
    {
        last.area.height += 1;
        return;
    }
    strips.push(Strip {
        image: image.clone(),
        area: Rect::new(area.x, area.y, area.width.min(row.cells.len() as u16), 1),
        layout: Layout::Inline {
            first: row.index,
            total: row.count,
        },
    });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Placement {
    cells: Rect,
    x: u32,
    width: u32,
    y: u32,
    height: u32,
    /// Skip scaling, so image pixels land on terminal pixels.
    actual: bool,
}

impl Strip {
    pub(crate) fn centered(image: Arc<Graphic>, area: Rect, bounds: Rect) -> Self {
        Self {
            image,
            area,
            layout: Layout::Centered { bounds },
        }
    }

    pub(crate) fn viewport(image: Arc<Graphic>, area: Rect, bounds: Rect, view: Viewport) -> Self {
        Self {
            image,
            area,
            layout: Layout::Viewport { bounds, view },
        }
    }

    /// Keep the scale on clients with other fonts. They show more or less of the image.
    fn zoomed(
        &self,
        bounds: Rect,
        view: &Viewport,
        screen: Rect,
        cell: (u16, u16),
    ) -> Option<Placement> {
        let (x, y) = view.sections((bounds.width, bounds.height), cell);
        let area = Rect::new(bounds.x + x.offset, bounds.y + y.offset, x.cells, y.cells);
        let cells = area.intersection(screen);
        if cells.is_empty() {
            return None;
        }
        // A preview stands in for the original at the same scale until it loads.
        let crop = |section: Section, shown: u16, size: u32, pixels: u32| {
            let scale = f64::from(pixels) / f64::from(size);
            let start = ((section.start * scale).round() as u32).min(pixels - 1);
            let length = section.length * f64::from(shown) / f64::from(section.cells) * scale;
            (start, (length.round() as u32).clamp(1, pixels - start))
        };
        let (x, width) = crop(x, cells.width, view.size.0, self.image.width);
        let (y, height) = crop(y, cells.height, view.size.1, self.image.height);
        Some(Placement {
            cells,
            x,
            width,
            y,
            height,
            actual: view.zoom == 1.0 && view.size == (self.image.width, self.image.height),
        })
    }

    fn place(&self, screen: Rect, (cw, ch): (u16, u16)) -> Option<Placement> {
        if let Layout::Viewport { bounds, view } = &self.layout {
            return self.zoomed(*bounds, view, screen, (cw, ch));
        }
        // Fit within the shared cell layout even when clients use different fonts.
        let (first, total) = match self.layout {
            Layout::Inline { first, total } => (first, total),
            _ => (0, self.area.height),
        };
        let w = self.image.width as f64 / f64::from(cw);
        let h = self.image.height as f64 / f64::from(ch);
        let scale = (f64::from(self.area.width) / w).min(f64::from(total) / h);
        let columns = ((w * scale).round() as u16).clamp(1, self.area.width);
        let rows = ((h * scale).round() as u16).clamp(1, total);
        // Center once against the original bounds to avoid accumulating rounding
        // errors. Keep the placement inside the shared click and fallback area.
        let mut cells = match self.layout {
            Layout::Inline { .. } | Layout::Viewport { .. } => self.area,
            Layout::Centered { bounds } => Rect::new(
                bounds.x + (bounds.width - columns) / 2,
                bounds.y + (bounds.height - rows) / 2,
                columns,
                rows,
            ),
        }
        .intersection(screen);
        cells.width = cells.width.min(columns);
        cells.height = cells.height.min(rows.saturating_sub(first));
        if cells.is_empty() {
            return None;
        }
        let y = u32::from(first) * self.image.height / u32::from(rows);
        let bottom = u32::from(first + cells.height) * self.image.height / u32::from(rows);
        Some(Placement {
            cells,
            x: 0,
            actual: false,
            y,
            height: (bottom - y).max(1),
            width: (u32::from(cells.width) * self.image.width / u32::from(columns)).max(1),
        })
    }
}

#[derive(Default)]
pub(crate) struct Graphics {
    cell: Option<(u16, u16)>,
    next: u32,
    visible: BTreeMap<String, (u32, Vec<Placement>)>,
}

impl Graphics {
    pub fn new(cell: Option<(u16, u16)>) -> Self {
        let mut graphics = Self::default();
        graphics.set_cell(cell);
        graphics
    }

    pub fn set_cell(&mut self, cell: Option<(u16, u16)>) {
        self.cell = cell.filter(|&(w, h)| w > 0 && h > 0);
    }

    pub fn paint(
        &mut self,
        strips: &[Strip],
        buffer: &mut Buffer,
        resized: bool,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let Some(cell) = self.cell else { return Ok(()) };
        let mut wanted = BTreeMap::new();
        let mut budget = 32 << 20;
        for strip in strips {
            let Some(place) = strip.place(buffer.area, cell) else {
                continue;
            };
            let key = &strip.image.key;
            if !wanted.contains_key(key) {
                if strip.image.png.len() > budget {
                    continue;
                }
                budget -= strip.image.png.len();
            }
            // Replace the Unicode fallback for this client only.
            for pos in strip.area.intersection(buffer.area).positions() {
                buffer[pos].reset();
            }
            wanted
                .entry(key.clone())
                .or_insert_with(|| (&strip.image, Vec::new()))
                .1
                .push(place);
        }
        let mut old = std::mem::take(&mut self.visible);
        if resized {
            for (id, _) in std::mem::take(&mut old).values() {
                write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
            }
        }
        for (key, (image, places)) in wanted {
            let id = if let Some((id, previous)) = old.remove(&key) {
                if places == previous {
                    self.visible.insert(key, (id, places));
                    continue;
                }
                // Lowercase i removes placements but keeps the transmitted PNG.
                write!(out, "\x1b_Ga=d,d=i,i={id},q=2\x1b\\")?;
                id
            } else {
                self.next = self.next.wrapping_add(1).max(1);
                transmit(out, self.next, &image.png)?;
                self.next
            };
            for place in &places {
                let rect = place.cells;
                queue!(out, MoveTo(rect.x, rect.y))?;
                write!(
                    out,
                    "\x1b_Ga=p,i={id},q=2,C=1,x={},y={},w={},h={}",
                    place.x, place.y, place.width, place.height
                )?;
                if !place.actual {
                    write!(out, ",c={},r={}", rect.width, rect.height)?;
                }
                write!(out, "\x1b\\")?;
            }
            self.visible.insert(key, (id, places));
        }
        // Remove the rest last, so a sharper copy replaces a preview without a gap.
        for (id, _) in old.values() {
            write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
        }
        Ok(())
    }
}

fn transmit(out: &mut Vec<u8>, id: u32, png: &str) -> io::Result<()> {
    let mut chunks = png.as_bytes().chunks(4096).peekable();
    let mut first = true;
    while let Some(chunk) = chunks.next() {
        write!(out, "\x1b_G")?;
        if first {
            write!(out, "a=t,t=d,f=100,i={id},")?;
            first = false;
        }
        write!(out, "q=2,m={};", u8::from(chunks.peek().is_some()))?;
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostty_vt::{RenderState, Terminal, TerminalOptions, render::ImageIterator};

    #[test]
    fn placement_moves_without_retransmission_and_is_released() {
        use ghostty_vt::kitty::graphics::{RustPngDecoder, set_png_decoder};
        set_png_decoder(Some(Box::new(RustPngDecoder::new()))).unwrap();
        let mut term = Terminal::new(TerminalOptions::default()).unwrap();
        term.resize(80, 24, 8, 16).unwrap();
        term.set_kitty_image_storage_limit(4 << 20).unwrap();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        let mut strip = Strip {
            image: Arc::new(Graphic {
                key:"sample".into(), width:1,height:2,
                png: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==".into(),
            }),
            area: Rect::new(5,2,8,8), layout: Layout::Inline { first:0, total:8 },
        };
        let mut graphics = Graphics::new(Some((8, 16)));
        let mut paint = |strips: &[Strip]| {
            let mut out = vec![];
            graphics
                .paint(strips, &mut buffer, false, &mut out)
                .unwrap();
            out
        };
        let mut renderer = RenderState::new().unwrap();
        let mut images = ImageIterator::new().unwrap();
        for y in [2, 1] {
            strip.area.y = y;
            let bytes = paint(std::slice::from_ref(&strip));
            assert_eq!(String::from_utf8_lossy(&bytes).contains("a=t,"), y == 2);
            term.vt_write(&bytes);
            let snapshot = renderer.update(&term).unwrap();
            let mut iter = images.update(&snapshot).unwrap();
            let p = iter.next().expect("visible image").unwrap();
            assert_eq!(
                (p.viewport_col, p.viewport_row, p.grid_cols, p.grid_rows),
                (5, y.into(), 8, 8)
            );
            assert!(iter.next().is_none());
            assert!(paint(std::slice::from_ref(&strip)).is_empty());
        }
        term.vt_write(&paint(&[]));
        assert!(term.kitty_graphics().unwrap().image(1).is_none());
        set_png_decoder(None).unwrap();
    }

    #[test]
    fn centered_image_accounts_for_each_clients_cell_aspect() {
        let image = Arc::new(Graphic {
            key: "sample".into(),
            width: 400,
            height: 400,
            png: "".into(),
        });
        let bounds = Rect::new(3, 4, 101, 40);
        let strip = Strip::centered(image, Rect::new(13, 4, 80, 40), bounds);
        for (cell, expected) in [
            ((8, 16), Rect::new(13, 4, 80, 40)),
            ((10, 16), Rect::new(21, 4, 64, 40)),
            ((8, 20), Rect::new(13, 8, 80, 32)),
        ] {
            let placement = strip.place(bounds, cell).unwrap();
            assert_eq!(placement.cells, expected);
            assert_eq!(
                (placement.y, placement.width, placement.height),
                (0, 400, 400)
            );
        }
    }

    #[test]
    fn a_viewport_crops_the_image_at_the_scale_of_each_client() {
        let graphic = |width, height| {
            Arc::new(Graphic {
                key: "sample".into(),
                width,
                height,
                png: "".into(),
            })
        };
        let view = |zoom| Viewport {
            size: (2000, 1000),
            zoom,
            center: (0.5, 0.5),
            cell: (10, 20),
        };
        let bounds = Rect::new(1, 1, 100, 40);
        let place = |image, zoom, screen, cell| {
            let strip = Strip::viewport(image, bounds, bounds, view(zoom));
            strip.place(screen, cell).unwrap()
        };
        let all = Rect::new(0, 0, 102, 42);
        let expected = Placement {
            cells: bounds,
            x: 500,
            width: 1000,
            y: 100,
            height: 800,
            actual: true,
        };
        assert_eq!(place(graphic(2000, 1000), 1.0, all, (10, 20)), expected);
        // A preview with half the pixels shows the same region.
        let preview = place(graphic(1000, 500), 1.0, all, (10, 20));
        assert_eq!((preview.x, preview.width), (250, 500));
        assert_eq!((preview.y, preview.height), (50, 400));
        assert!(!preview.actual);
        // Smaller cells show less of the image. A smaller window cuts the rest.
        let other = place(graphic(2000, 1000), 1.0, all, (5, 10));
        assert_eq!((other.x, other.width, other.height), (750, 500, 400));
        let cut = place(graphic(2000, 1000), 2.0, Rect::new(0, 0, 51, 21), (10, 20));
        assert_eq!(cut.cells, Rect::new(1, 1, 50, 20));
        assert_eq!((cut.x, cut.width), (750, 250));
        assert_eq!((cut.y, cut.height), (300, 200));
    }

    #[test]
    fn clipped_placement_and_chunk_boundaries() {
        let strip = Strip {
            image: Arc::new(Graphic {
                key: "sample".into(),
                width: 160,
                height: 100,
                png: "A".repeat(4100).into(),
            }),
            area: Rect::new(5, 0, 16, 3),
            layout: Layout::Inline { first: 2, total: 5 },
        };
        let mut buffer = Buffer::empty(Rect::new(0, 0, 13, 2));
        let mut out = Vec::new();
        let strips = [strip];
        Graphics::default()
            .paint(&strips, &mut buffer, false, &mut out)
            .unwrap();
        assert!(out.is_empty());
        Graphics::new(Some((8, 16)))
            .paint(&strips, &mut buffer, false, &mut out)
            .unwrap();
        let data = String::from_utf8(out).unwrap();
        assert!(data.contains(&format!(
            "m=1;{}\x1b\\\x1b_Gq=2,m=0;AAAA\x1b\\",
            "A".repeat(4096)
        )));
        assert!(data.contains("y=40,w=80,h=40,c=8,r=2"));
    }
}
