//! Images that an embedded program draws with the Kitty graphics protocol.
//! The emulator keeps the pixels and answers the program. Each frame copies the
//! visible placements, and every outer terminal draws them as its own images.
use std::{borrow::Cow, collections::HashMap, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};
use ghostty_vt::{
    Terminal,
    alloc::Allocator,
    error::Result,
    kitty::graphics::{
        Compression, DecodePng, DecodedImage, Image, ImageFormat, RustPngDecoder, set_png_decoder,
    },
    render::{ImageIterator, Snapshot},
};
use naive_ui::{Graphic, Pixels};

use crate::graphics::Embedded;

/// Pixels that one screen of a terminal keeps. Older images make room.
pub(super) const STORAGE: u64 = 64 << 20;

struct Decoder(RustPngDecoder);

impl DecodePng for Decoder {
    fn decode_png(&mut self, alloc: &Allocator, data: &[u8]) -> Option<DecodedImage> {
        // The header states the size before the decoder allocates anything.
        let side = |at: usize| {
            let bytes = data.get(at..at + 4)?.try_into().ok()?;
            Some(u64::from(u32::from_be_bytes(bytes)))
        };
        if data.get(12..16)? != b"IHDR" || side(16)? * side(20)? * 4 > STORAGE {
            return None;
        }
        self.0.decode_png(alloc, data)
    }
}

/// Let programs send images, with the pixels inline. Reading files or shared
/// memory on their behalf stays off.
pub(super) fn enable(term: &mut Terminal) -> Result<()> {
    if term.kitty_image_storage_limit()? != STORAGE {
        // The decoder belongs to the thread that feeds the emulator.
        set_png_decoder(Some(Box::new(Decoder(RustPngDecoder::new()))))?;
        term.set_kitty_image_storage_limit(STORAGE)?;
        term.set_size_reports(true);
    }
    Ok(())
}

pub(super) struct Images {
    placements: ImageIterator,
    /// The copy of each visible image, with the stamp of the pixels it holds.
    copies: HashMap<u32, (u64, Arc<Graphic>)>,
}

impl Images {
    pub fn new() -> Result<Self> {
        Ok(Self {
            placements: ImageIterator::new()?,
            copies: HashMap::new(),
        })
    }

    /// The images in view, from the lowest to the one drawn over the others.
    pub fn visible(
        &mut self,
        term: &Terminal,
        snapshot: &Snapshot,
    ) -> Result<Vec<(Arc<Graphic>, Embedded)>> {
        let mut previous = std::mem::take(&mut self.copies);
        let (columns, rows) = (u32::from(term.cols()?), u32::from(term.rows()?));
        let cell = (
            term.width_px()? / columns.max(1),
            term.height_px()? / rows.max(1),
        );
        let (Ok(width @ 1..), Ok(height @ 1..)) = (u16::try_from(cell.0), u16::try_from(cell.1))
        else {
            return Ok(Vec::new());
        };
        let mut placed = Vec::new();
        let mut placements = self.placements.update(snapshot)?;
        while let Some(placement) = placements.next() {
            placed.push(placement?);
        }
        placed.sort_by_key(|placement| (placement.layer, placement.z));
        let mut images = Vec::new();
        for placement in placed {
            let stamp = placement.image_generation;
            let id = placement.image_id;
            let known = self.copies.get(&id).cloned();
            let graphic = match known.or_else(|| previous.remove(&id)) {
                Some((known, graphic)) if known == stamp => graphic,
                _ => {
                    let image = term.kitty_graphics()?.image(id);
                    match image.map(|image| copy(&image, stamp)).transpose()? {
                        Some(Some(graphic)) => Arc::new(graphic),
                        _ => continue,
                    }
                }
            };
            self.copies.insert(id, (stamp, graphic.clone()));
            images.push((
                graphic,
                Embedded {
                    at: (placement.viewport_col, placement.viewport_row),
                    offset: (placement.cell_offset_x, placement.cell_offset_y),
                    size: (placement.pixel_width, placement.pixel_height),
                    source: [
                        placement.source_x,
                        placement.source_y,
                        placement.source_width,
                        placement.source_height,
                    ],
                    cell: (width, height),
                    z: placement.z,
                },
            ));
        }
        Ok(images)
    }
}

/// Pixels in a form that every outer terminal accepts. None for an image that
/// is still arriving.
fn copy(image: &Image, stamp: u64) -> Result<Option<Graphic>> {
    let (width, height) = (image.width()?, image.height()?);
    let data = image.data()?;
    let count = width as usize * height as usize;
    if count == 0 || image.compression()? != Compression::None {
        return Ok(None);
    }
    let (pixels, bytes): (_, Cow<[u8]>) = match image.format()? {
        ImageFormat::Rgb if data.len() == count * 3 => (Pixels::Rgb, data.into()),
        ImageFormat::Rgba if data.len() == count * 4 => (Pixels::Rgba, data.into()),
        ImageFormat::Gray if data.len() == count => {
            (Pixels::Rgb, data.iter().flat_map(|&v| [v, v, v]).collect())
        }
        ImageFormat::GrayAlpha if data.len() == count * 2 => {
            let rgba = data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[v, a]| [v, v, v, a]);
            (Pixels::Rgba, rgba.collect())
        }
        _ => return Ok(None),
    };
    Ok(Some(Graphic {
        // Stamps never repeat in this process, also across terminals.
        key: format!("terminal:{stamp}"),
        width,
        height,
        pixels,
        data: STANDARD.encode(bytes).into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Graphics;
    use ghostty_vt::{RenderState, TerminalOptions, render::ImagePlacement};
    use ratatui::{buffer::Buffer, layout::Rect};

    fn emulator(columns: u16, rows: u16, cell: (u32, u32)) -> Terminal {
        let mut term = Terminal::new(TerminalOptions::default()).unwrap();
        term.resize(columns, rows, cell.0, cell.1).unwrap();
        enable(&mut term).unwrap();
        term
    }

    /// Pixels that differ from each other, so a crop shows where it came from.
    fn rgb(width: u32, height: u32) -> Vec<u8> {
        let pixels = (0..height).flat_map(|y| (0..width).map(move |x| [x as u8, y as u8, 7]));
        pixels.flatten().collect()
    }

    fn send(term: &mut Terminal, keys: &str, payload: &[u8]) {
        let data = STANDARD.encode(payload);
        term.vt_write(format!("\x1b_G{keys},q=2;{data}\x1b\\").as_bytes());
    }

    /// One outer terminal with its own cells, showing a pane of the program.
    struct Outer {
        term: Terminal,
        painter: Graphics,
        renderer: super::super::render::Renderer,
        state: RenderState,
        placements: ImageIterator,
    }

    impl Outer {
        fn new(cell: (u16, u16)) -> Self {
            Self {
                term: emulator(80, 24, (cell.0.into(), cell.1.into())),
                painter: Graphics::new(Some(cell)),
                renderer: super::super::render::Renderer::new().unwrap(),
                state: RenderState::new().unwrap(),
                placements: ImageIterator::new().unwrap(),
            }
        }

        fn show(&mut self, program: &Terminal, pane: Rect) -> Vec<ImagePlacement> {
            let strips = self.renderer.capture(program).unwrap().images(pane);
            self.paint(&strips)
        }

        fn paint(&mut self, strips: &[crate::graphics::Strip]) -> Vec<ImagePlacement> {
            let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
            let mut bytes = Vec::new();
            self.painter
                .paint(strips, &mut buffer, false, &mut bytes)
                .unwrap();
            self.term.vt_write(&bytes);
            let snapshot = self.state.update(&self.term).unwrap();
            let mut placements = self.placements.update(&snapshot).unwrap();
            let mut shown = Vec::new();
            while let Some(placement) = placements.next() {
                shown.push(placement.unwrap());
            }
            shown
        }

        fn pixels(&self, id: u32) -> Vec<u8> {
            let image = self.term.kitty_graphics().unwrap().image(id).unwrap();
            image.data().unwrap().to_vec()
        }
    }

    fn cells(placement: &ImagePlacement) -> (i32, i32, u32, u32) {
        let ImagePlacement {
            viewport_col,
            viewport_row,
            grid_cols,
            grid_rows,
            ..
        } = *placement;
        (viewport_col, viewport_row, grid_cols, grid_rows)
    }

    fn source(placement: &ImagePlacement) -> [u32; 4] {
        let ImagePlacement {
            source_x,
            source_y,
            source_width,
            source_height,
            ..
        } = *placement;
        [source_x, source_y, source_width, source_height]
    }

    #[test]
    fn an_image_of_a_program_stays_inside_its_pane() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        program.vt_write(b"\x1b[2;3H");
        send(&mut program, "a=T,f=24,s=24,v=32,i=7", &rgb(24, 32));
        let pane = Rect::new(10, 5, 20, 6);
        let shown = outer.show(&program, pane);
        assert_eq!(shown.len(), 1);
        assert_eq!(cells(&shown[0]), (12, 6, 3, 2));
        assert_eq!(source(&shown[0]), [0, 0, 24, 32]);
        assert_eq!(outer.pixels(shown[0].image_id), rgb(24, 32));
        // Nothing changed, so nothing is sent again.
        let strips = outer.renderer.capture(&program).unwrap().images(pane);
        let mut bytes = Vec::new();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        outer
            .painter
            .paint(&strips, &mut buffer, false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());

        // A narrower pane cuts the image at its right edge.
        let shown = outer.show(&program, Rect::new(10, 5, 4, 6));
        assert_eq!(cells(&shown[0]), (12, 6, 2, 2));
        assert_eq!(source(&shown[0]), [0, 0, 16, 32]);

        // The image scrolls with the text and is cut at the top of the pane.
        program.vt_write(b"\x1b[6;1H\n\n");
        let shown = outer.show(&program, pane);
        assert_eq!(cells(&shown[0]), (12, 5, 3, 1));
        assert_eq!(source(&shown[0]), [0, 16, 24, 16]);
        program.vt_write(b"\n");
        assert!(outer.show(&program, pane).is_empty());
        assert!(outer.term.kitty_graphics().unwrap().image(1).is_none());
    }

    #[test]
    fn an_image_of_the_conversation_survives_those_of_a_program() {
        use crate::graphics::Strip;
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let reply = Arc::new(Graphic {
            key: "reply".into(),
            width: 1,
            height: 2,
            pixels: Pixels::Png,
            data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==".into(),
        });
        let transcript = Rect::new(0, 0, 8, 8);
        let pane = Rect::new(40, 0, 20, 6);
        // The program uses the id that the outer terminal gave to the reply.
        send(&mut program, "a=T,f=32,s=8,v=16,i=1", &[90; 8 * 16 * 4]);
        let frame = |outer: &mut Outer, program: &Terminal| {
            let mut strips = vec![Strip::centered(reply.clone(), transcript, transcript)];
            strips.extend(outer.renderer.capture(program).unwrap().images(pane));
            let mut shown = outer.paint(&strips);
            shown.sort_by_key(|placement| placement.viewport_col);
            shown
        };
        let shown = frame(&mut outer, &program);
        assert_eq!(shown.len(), 2);
        assert_eq!(cells(&shown[1]), (40, 0, 1, 1));
        assert_ne!(shown[0].image_id, shown[1].image_id);
        // Deleting every image of the program leaves the reply in place.
        send(&mut program, "a=d,d=A", b"");
        let shown = frame(&mut outer, &program);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].viewport_col, 0);
        assert_eq!(outer.pixels(shown[0].image_id).len(), 8);
    }

    #[test]
    fn a_new_frame_replaces_the_pixels_of_the_same_image() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(0, 0, 20, 6);
        for shade in [10, 200] {
            program.vt_write(b"\x1b[H");
            send(&mut program, "a=T,f=32,s=2,v=1,i=7,p=1", &[shade; 8]);
            let shown = outer.show(&program, pane);
            assert_eq!(shown.len(), 1);
            assert_eq!(outer.pixels(shown[0].image_id), [shade; 8]);
        }
        send(&mut program, "a=d,d=I,i=7", b"");
        assert!(outer.show(&program, pane).is_empty());
    }

    #[test]
    fn pixels_keep_their_size_on_the_same_cells_and_their_cells_on_others() {
        let mut program = emulator(20, 6, (8, 16));
        // The image ends inside a cell in both directions.
        program.vt_write(b"\x1b[1;2H");
        send(&mut program, "a=T,f=24,s=12,v=20,i=7,X=3,Y=5", &rgb(12, 20));
        let pane = Rect::new(4, 2, 20, 6);
        let mut same = Outer::new((8, 16));
        let shown = same.show(&program, pane);
        assert_eq!(cells(&shown[0]), (5, 2, 2, 2));
        let ImagePlacement {
            cell_offset_x,
            cell_offset_y,
            pixel_width,
            pixel_height,
            ..
        } = shown[0];
        assert_eq!((cell_offset_x, cell_offset_y), (3, 5));
        assert_eq!((pixel_width, pixel_height), (12, 20));

        // Larger cells show a larger image with the same proportions. Scaling
        // only reaches whole cells, so it fills the two columns.
        let mut other = Outer::new((16, 32));
        let shown = other.show(&program, pane);
        assert_eq!(cells(&shown[0]), (5, 2, 2, 2));
        assert_eq!(source(&shown[0]), [0, 0, 12, 20]);
        let ImagePlacement {
            pixel_width,
            pixel_height,
            ..
        } = shown[0];
        assert_eq!((pixel_width, pixel_height), (32, 53));
    }

    #[test]
    fn images_scaled_to_cells_fill_the_same_cells_of_any_terminal() {
        let mut program = emulator(20, 6, (8, 16));
        send(
            &mut program,
            "a=T,f=24,s=4,v=4,i=7,c=6,r=3,z=-1",
            &rgb(4, 4),
        );
        let pane = Rect::new(0, 1, 4, 2);
        for cell in [(8, 16), (10, 20)] {
            let mut outer = Outer::new(cell);
            let shown = outer.show(&program, pane);
            assert_eq!(cells(&shown[0]), (0, 1, 4, 2));
            // Four of six columns and two of three rows are in view.
            assert_eq!(source(&shown[0]), [0, 0, 3, 3]);
            assert_eq!(shown[0].z, -1);
        }
    }

    #[test]
    fn placeholder_cells_show_their_part_of_the_image() {
        let mut program = emulator(20, 6, (8, 16));
        // The image is stretched over two columns and two rows of placeholders.
        send(&mut program, "a=T,U=1,f=24,s=4,v=4,i=7,c=2,r=2", &rgb(4, 4));
        let marks = ['\u{305}', '\u{30D}'];
        for row in marks {
            let cells = marks.map(|column| format!("\u{10EEEE}{row}{column}"));
            let line = format!("\x1b[38;5;7m{}\x1b[39m\r\n", cells.concat());
            program.vt_write(line.as_bytes());
        }
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(3, 1, 20, 6);
        let mut shown = outer.show(&program, pane);
        shown.sort_by_key(|placement| placement.viewport_row);
        assert_eq!(shown.len(), 2);
        assert_eq!(cells(&shown[0]), (3, 1, 2, 1));
        assert_eq!(source(&shown[0]), [0, 0, 4, 2]);
        assert_eq!(cells(&shown[1]), (3, 2, 2, 1));
        assert_eq!(source(&shown[1]), [0, 2, 4, 2]);
        // The reserved cells stay empty under the image.
        let shot = outer.renderer.capture(&program).unwrap();
        let backend = ratatui::backend::TestBackend::new(20, 6);
        let mut tui = ratatui::Terminal::new(backend).unwrap();
        tui.draw(|frame| {
            shot.draw(frame, frame.area(), false, &mut Vec::new());
        })
        .unwrap();
        assert_eq!(tui.backend().buffer()[(0, 0)].symbol(), " ");
    }

    #[test]
    fn an_animation_shows_the_frame_that_is_due() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(0, 0, 20, 6);
        // Two frames of 40 ms each, played in a loop.
        send(&mut program, "a=T,f=32,s=1,v=1,i=7", &[10; 4]);
        send(&mut program, "a=f,f=32,i=7,s=1,v=1,z=40", &[200; 4]);
        send(&mut program, "a=a,i=7,r=1,z=40", b"");
        send(&mut program, "a=a,i=7,s=3,v=1", b"");
        for (now, due, shade) in [(0, 40, 10), (45, 85, 200), (50, 85, 200), (90, 130, 10)] {
            assert_eq!(program.tick_kitty_animations(now).unwrap(), Some(due));
            let shown = outer.show(&program, pane);
            assert_eq!(outer.pixels(shown[0].image_id), [shade; 4]);
        }
    }

    #[test]
    fn png_images_decode_within_the_storage_limit() {
        let mut program = emulator(20, 6, (8, 16));
        let png = STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==")
            .unwrap();
        send(&mut program, "a=T,f=100,i=7", &png);
        let mut outer = Outer::new((8, 16));
        let shown = outer.show(&program, Rect::new(0, 0, 20, 6));
        assert_eq!(shown.len(), 1);
        assert_eq!(outer.pixels(shown[0].image_id).len(), 8);
        // A header that promises more pixels than the store holds is refused.
        let mut huge = png.clone();
        huge[16..24].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
        send(&mut program, "a=T,f=100,i=8", &huge);
        assert!(program.kitty_graphics().unwrap().image(8).is_none());
    }
}
