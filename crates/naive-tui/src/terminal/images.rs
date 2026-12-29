//! Images that an embedded program draws with the Kitty graphics protocol.
//! The emulator keeps the pixels and answers the program. Each frame copies the
//! visible placements, and every outer terminal draws them as its own images.
use std::{borrow::Cow, collections::HashMap, sync::Arc};

use ghostty_vt::{
    Terminal,
    alloc::Allocator,
    error::Result,
    kitty::graphics::{
        Compression, DecodePng, DecodedImage, Image, ImageFormat, RustPngDecoder, set_png_decoder,
    },
    render::{ImageIterator, ImageLayer, Snapshot},
};
use naive_ui::Pixels;

use crate::graphics::{Embedded, Frame, UPLOAD_BUDGET};

pub(super) use crate::graphics::STORAGE;

struct Decoder(RustPngDecoder);

impl DecodePng for Decoder {
    fn decode_png(&mut self, alloc: &Allocator, data: &[u8]) -> Option<DecodedImage> {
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

/// Let programs send images inline, in temporary files or in shared memory.
/// Reading any other file on their behalf stays off.
pub(super) fn enable(term: &mut Terminal) -> Result<()> {
    if term.kitty_image_storage_limit()? != STORAGE {
        configure(term)?;
    }
    Ok(())
}

pub(super) fn configure(term: &mut Terminal) -> Result<()> {
    set_png_decoder(Some(Box::new(Decoder(RustPngDecoder::new()))))?;
    term.set_kitty_image_storage_limit(STORAGE)?
        .set_kitty_image_temp_file_dir(std::env::temp_dir().to_str())?
        .set_kitty_image_from_shared_mem_allowed(true)?;
    term.set_size_reports(true);
    Ok(())
}

/// More parts than this over one image and a fresh copy replaces them all.
const PARTS: usize = 8;

/// A rectangle of an image, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Region {
    fn contains(&self, other: &Region) -> bool {
        self.intersection(other) == Some(*other)
    }

    fn intersection(&self, other: &Region) -> Option<Region> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (x < right && y < bottom).then(|| Region {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}

/// What the outer terminals hold of one image of a program.
struct Mirror {
    stamp: u64,
    format: Pixels,
    size: (u32, u32),
    /// The pixels on screen, to find what the next change touches.
    pixels: Arc<Vec<u8>>,
    base: Arc<Frame>,
    /// What changed after the base, drawn over it from the oldest.
    parts: Vec<(Region, Arc<Frame>)>,
}

impl Mirror {
    fn new(stamp: u64, size: (u32, u32), format: Pixels, pixels: Vec<u8>) -> Self {
        let pixels = Arc::new(pixels);
        Self {
            stamp,
            format,
            size,
            base: Arc::new(Frame::new(
                format!("terminal:{stamp}"),
                size,
                format,
                pixels.clone(),
            )),
            pixels,
            parts: Vec::new(),
        }
    }

    fn bytes(&self) -> usize {
        match self.format {
            Pixels::Rgba => 4,
            _ => 3,
        }
    }

    /// Send everything again as one image.
    fn renew(&mut self) {
        self.base = Arc::new(Frame::new(
            format!("terminal:{}", self.stamp),
            self.size,
            self.format,
            self.pixels.clone(),
        ));
        self.parts.clear();
    }

    /// Follow the pixels of the program. A small opaque change travels alone
    /// when `part` allows it, and anything else replaces the whole image.
    fn update(&mut self, stamp: u64, pixels: &[u8], part: bool) {
        self.stamp = stamp;
        if self.pixels.as_slice() == pixels {
            return;
        }
        let changed = if part && self.base.budget() < UPLOAD_BUDGET {
            self.changed(pixels)
        } else {
            None
        };
        if let Some(current) = Arc::get_mut(&mut self.pixels) {
            current.copy_from_slice(pixels);
        } else {
            self.pixels = Arc::new(pixels.to_vec());
        }
        let Some(changed) = changed else {
            return self.renew();
        };
        let small = u64::from(changed.width) * u64::from(changed.height) * 2
            <= u64::from(self.size.0) * u64::from(self.size.1);
        if small && self.opaque(changed) {
            self.parts.retain(|(old, _)| !changed.contains(old));
            let used = self.base.budget()
                + self
                    .parts
                    .iter()
                    .map(|(_, image)| image.raw_budget())
                    .sum::<usize>();
            let bytes = changed.width as usize * changed.height as usize * self.bytes();
            if self.parts.len() < PARTS && used + bytes.div_ceil(3) * 4 <= UPLOAD_BUDGET {
                let mut data = Vec::with_capacity(bytes);
                for row in self.rows(changed) {
                    data.extend_from_slice(row);
                }
                let part = Frame::new(
                    format!("terminal:{stamp}:part"),
                    (changed.width, changed.height),
                    self.format,
                    Arc::new(data),
                );
                return self.parts.push((changed, Arc::new(part)));
            }
        }
        self.renew();
    }

    /// The smallest rectangle that holds every pixel that differs.
    fn changed(&self, pixels: &[u8]) -> Option<Region> {
        let bytes = self.bytes();
        let row = self.size.0 as usize * bytes;
        let rows = || self.pixels.chunks_exact(row).zip(pixels.chunks_exact(row));
        let top = rows().position(|(old, new)| old != new)?;
        let bottom = rows().rposition(|(old, new)| old != new)?;
        let (mut left, mut right) = (row, 0);
        for (old, new) in rows().skip(top).take(bottom - top + 1) {
            let differ = || old.iter().zip(new).map(|(old, new)| old != new);
            if let Some(first) = differ().position(|differs| differs) {
                left = left.min(first);
                right = right.max(differ().rposition(|differs| differs).unwrap_or(first));
            }
        }
        let (left, right) = (left / bytes, right / bytes);
        Some(Region {
            x: left as u32,
            y: top as u32,
            width: (right - left + 1) as u32,
            height: (bottom - top + 1) as u32,
        })
    }

    fn rows(&self, region: Region) -> impl Iterator<Item = &[u8]> {
        let bytes = self.bytes();
        let row = self.size.0 as usize * bytes;
        let rows = self.pixels.chunks_exact(row);
        let (from, to) = (
            region.x as usize * bytes,
            (region.x + region.width) as usize * bytes,
        );
        rows.skip(region.y as usize)
            .take(region.height as usize)
            .map(move |row| &row[from..to])
    }

    /// A part drawn over the base must hide what is under it.
    fn opaque(&self, region: Region) -> bool {
        self.format != Pixels::Rgba
            || self
                .rows(region)
                .all(|row| row.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255))
    }
}

pub(super) struct Images {
    placements: ImageIterator,
    /// The copy of each visible image.
    copies: HashMap<u32, Mirror>,
    /// Whether a change can travel as a part drawn over the image.
    pub parts: bool,
}

impl Images {
    pub fn new() -> Result<Self> {
        Ok(Self {
            placements: ImageIterator::new()?,
            copies: HashMap::new(),
            parts: true,
        })
    }

    /// The images in view, from the lowest to the one drawn over the others.
    pub fn visible(
        &mut self,
        term: &Terminal,
        snapshot: &Snapshot,
    ) -> Result<Vec<(Arc<Frame>, Embedded)>> {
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
        placed.sort_by_key(|placement| (placement.layer, placement.z, placement.image_id));
        let mut scaled = std::collections::HashSet::new();
        for placement in &placed {
            let size = (placement.pixel_width, placement.pixel_height);
            if size != (placement.source_width, placement.source_height) {
                scaled.insert(placement.image_id);
            }
        }
        let mut images = Vec::new();
        let mut stacked: (Option<(ImageLayer, i32, u32)>, i32) = (None, 0);
        for placement in placed {
            let stamp = placement.image_generation;
            let id = placement.image_id;
            let layer = (placement.layer, placement.z, id);
            match stacked.0 {
                Some(below) if below == layer => {}
                Some((below, ..)) if below == placement.layer => stacked.1 += PARTS as i32 + 1,
                _ => stacked.1 = 0,
            }
            stacked.0 = Some(layer);
            let depth = stacked.1
                + match placement.layer {
                    ImageLayer::BelowBackground => i32::MIN,
                    ImageLayer::BelowText => i32::MIN / 2,
                    ImageLayer::AboveText => 0,
                };
            let parts = self.parts && !scaled.contains(&id);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.copies.entry(id) {
                let mut copy = previous.remove(&id);
                if copy.as_ref().is_none_or(|copy| copy.stamp != stamp) {
                    let Some(image) = term.kitty_graphics()?.image(id) else {
                        continue;
                    };
                    let Some((size, format, pixels)) = pixels(&image)? else {
                        continue;
                    };
                    copy = Some(match copy {
                        Some(mut copy) if (copy.size, copy.format) == (size, format) => {
                            copy.update(stamp, &pixels, parts);
                            copy
                        }
                        _ => Mirror::new(stamp, size, format, pixels.into_owned()),
                    });
                }
                let Some(mut copy) = copy else { continue };
                if !parts && !copy.parts.is_empty() {
                    copy.renew();
                }
                entry.insert(copy);
            }
            let copy = &self.copies[&id];
            let whole = Embedded {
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
                z: depth,
            };
            images.push((copy.base.clone(), whole));
            let source = Region {
                x: placement.source_x,
                y: placement.source_y,
                width: placement.source_width,
                height: placement.source_height,
            };
            for ((region, part), depth) in copy.parts.iter().zip(depth + 1..) {
                let Some(shown) = source.intersection(region) else {
                    continue;
                };
                let offset = (
                    whole.offset.0 + shown.x - source.x,
                    whole.offset.1 + shown.y - source.y,
                );
                let placed = Embedded {
                    offset,
                    size: (shown.width, shown.height),
                    source: [
                        shown.x - region.x,
                        shown.y - region.y,
                        shown.width,
                        shown.height,
                    ],
                    z: depth,
                    ..whole
                };
                images.push((part.clone(), placed));
            }
        }
        Ok(images)
    }
}

/// Pixels in a form that every outer terminal accepts, with their size. None
/// for an image that is still arriving.
#[allow(
    clippy::type_complexity,
    reason = "The pixel tuple borrows data from the terminal image"
)]
fn pixels<'t>(image: &Image<'t>) -> Result<Option<((u32, u32), Pixels, Cow<'t, [u8]>)>> {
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
    Ok(Some(((width, height), pixels, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Graphics;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ghostty_vt::{RenderState, TerminalOptions, render::ImagePlacement};
    use naive_ui::Graphic;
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
                .paint(strips, &[], &mut buffer, false, &mut bytes)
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

        /// The colors of a rectangle of the screen, as the terminal would
        /// draw its unscaled images over black, newest on top at equal depth.
        fn colors(&self, shown: &[ImagePlacement], area: Region) -> Vec<u8> {
            let mut screen = vec![0; (area.width * area.height * 3) as usize];
            let mut shown = shown.to_vec();
            shown.sort_by_key(|placement| (placement.z, placement.image_id));
            for placed in shown {
                assert_eq!(
                    (placed.pixel_width, placed.pixel_height),
                    (placed.source_width, placed.source_height)
                );
                let image = self.term.kitty_graphics().unwrap().image(placed.image_id);
                let image = image.unwrap();
                let bytes = if image.format().unwrap() == ImageFormat::Rgba {
                    4
                } else {
                    3
                };
                let (data, width) = (image.data().unwrap(), image.width().unwrap());
                let left = placed.viewport_col as u32 * 8 + placed.cell_offset_x;
                let top = placed.viewport_row as u32 * 16 + placed.cell_offset_y;
                for (y, x) in (0..placed.source_height)
                    .flat_map(|y| (0..placed.source_width).map(move |x| (y, x)))
                {
                    let (to_x, to_y) = (left + x, top + y);
                    if to_x < area.x || to_y < area.y {
                        continue;
                    }
                    let (to_x, to_y) = (to_x - area.x, to_y - area.y);
                    if to_x < area.width && to_y < area.height {
                        let from = ((placed.source_y + y) * width + placed.source_x + x) as usize;
                        let to = ((to_y * area.width + to_x) * 3) as usize;
                        screen[to..to + 3].copy_from_slice(&data[from * bytes..][..3]);
                    }
                }
            }
            screen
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
        let strips = outer.renderer.capture(&program).unwrap().images(pane);
        let mut bytes = Vec::new();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        outer
            .painter
            .paint(&strips, &[], &mut buffer, false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());

        let shown = outer.show(&program, Rect::new(10, 5, 4, 6));
        assert_eq!(cells(&shown[0]), (12, 6, 2, 2));
        assert_eq!(source(&shown[0]), [0, 0, 16, 32]);

        program.vt_write(b"\x1b[6;1H\n\n");
        let shown = outer.show(&program, pane);
        assert_eq!(cells(&shown[0]), (12, 5, 3, 1));
        assert_eq!(source(&shown[0]), [0, 16, 24, 16]);
        program.vt_write(b"\n");
        assert!(outer.show(&program, pane).is_empty());
        assert!(outer.term.kitty_graphics().unwrap().image(1).is_none());
    }

    fn chat() -> crate::graphics::Strip {
        let reply = Arc::new(Graphic {
            key: "reply".into(),
            width: 1,
            height: 2,
            pixels: Pixels::Png,
            data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==".into(),
        });
        let transcript = Rect::new(0, 0, 8, 8);
        let samples = naive_ui::Thumbnail::new(b"AAAAAAAAAAA=", 1, 2, 1, 1).unwrap();
        crate::graphics::Strip::viewport(
            reply,
            transcript,
            transcript,
            None,
            samples.into(),
            ratatui::style::Color::Reset,
        )
    }

    #[test]
    fn an_image_of_the_conversation_survives_those_of_a_program() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(40, 0, 20, 6);
        send(&mut program, "a=T,f=32,s=8,v=16,i=1", &[90; 8 * 16 * 4]);
        let frame = |outer: &mut Outer, program: &Terminal| {
            let mut strips = vec![chat()];
            strips.extend(outer.renderer.capture(program).unwrap().images(pane));
            let mut shown = outer.paint(&strips);
            shown.sort_by_key(|placement| placement.viewport_col);
            shown
        };
        let shown = frame(&mut outer, &program);
        assert_eq!(shown.len(), 2);
        assert_eq!(cells(&shown[1]), (40, 0, 1, 1));
        assert_ne!(shown[0].image_id, shown[1].image_id);
        send(&mut program, "a=d,d=A", b"");
        let shown = frame(&mut outer, &program);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].viewport_col, 0);
        assert_eq!(outer.pixels(shown[0].image_id).len(), 8);
    }

    /// The same pixels with an opaque alpha channel, as browsers send them.
    fn rgba(width: u32, height: u32) -> Vec<u8> {
        let pixels = rgb(width, height);
        let pixels = pixels.as_chunks::<3>().0.iter();
        pixels.flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
    }

    /// Change a rectangle of image 7 the way a browser repaints a region.
    fn repaint(term: &mut Terminal, at: (u32, u32), size: (u32, u32), shade: u8) {
        let keys = format!(
            "a=f,f=32,i=7,r=1,X=1,x={},y={},s={},v={}",
            at.0, at.1, size.0, size.1
        );
        let pixel = [shade, shade, shade, 255];
        send(term, &keys, &pixel.repeat((size.0 * size.1) as usize));
    }

    #[test]
    fn a_small_change_travels_alone_and_lands_on_the_same_pixels() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(3, 1, 9, 3);
        let seen = Region {
            x: 24,
            y: 16,
            width: 72,
            height: 48,
        };
        program.vt_write(b"\x1b[1;2H");
        send(
            &mut program,
            "a=T,f=32,s=80,v=64,i=7,X=3,Y=5",
            &rgba(80, 64),
        );
        let mut model = rgb(80, 64);
        let expected = |model: &[u8]| {
            let mut screen = vec![0; (seen.width * seen.height * 3) as usize];
            for (y, x) in (0..43u32).flat_map(|y| (0..61u32).map(move |x| (y, x))) {
                let to = (((y + 5) * seen.width + x + 11) * 3) as usize;
                let from = ((y * 80 + x) * 3) as usize;
                screen[to..to + 3].copy_from_slice(&model[from..from + 3]);
            }
            screen
        };
        let shown = outer.show(&program, pane);
        assert_eq!(outer.colors(&shown, seen), expected(&model));
        let whole = shown[0].image_id;

        for (at, size, shade) in [
            ((10, 6), (12, 9), 200),
            ((55, 30), (20, 20), 90),
            ((70, 50), (5, 5), 30),
        ] {
            repaint(&mut program, at, size, shade);
            for (y, x) in (0..size.1).flat_map(|y| (0..size.0).map(move |x| (y, x))) {
                let to = (((at.1 + y) * 80 + at.0 + x) * 3) as usize;
                model[to..to + 3].fill(shade);
            }
            let shown = outer.show(&program, pane);
            assert_eq!(outer.colors(&shown, seen), expected(&model));
            assert!(shown.iter().any(|placement| placement.image_id == whole));
            let other = shown.iter().filter(|placement| placement.image_id != whole);
            assert!(other.clone().all(|placement| placement.image_id > whole));
            for part in other {
                assert!(outer.pixels(part.image_id).len() <= 20 * 20 * 4);
            }
        }
        let before = outer.show(&program, pane).len();
        repaint(&mut program, (8, 4), (16, 13), 250);
        for (y, x) in (4..17u32).flat_map(|y| (8..24u32).map(move |x| (y, x))) {
            model[((y * 80 + x) * 3) as usize..][..3].fill(250);
        }
        let shown = outer.show(&program, pane);
        assert_eq!(shown.len(), before);
        assert_eq!(outer.colors(&shown, seen), expected(&model));

        repaint(&mut program, (0, 0), (80, 40), 7);
        for pixel in model[..80 * 40 * 3].iter_mut() {
            *pixel = 7;
        }
        let shown = outer.show(&program, pane);
        assert_eq!(shown.len(), 1);
        assert_ne!(shown[0].image_id, whole);
        assert_eq!(outer.colors(&shown, seen), expected(&model));
    }

    #[test]
    fn a_changed_image_stays_under_the_one_drawn_over_it() {
        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(0, 0, 20, 6);
        let corner = Region {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        };
        send(&mut program, "a=T,f=32,s=40,v=32,i=7,C=1", &rgba(40, 32));
        let cover = [200, 200, 200, 255].repeat(16 * 16);
        send(&mut program, "a=T,f=32,s=16,v=16,i=9,C=1", &cover);
        for (at, size) in [((2, 2), (3, 3)), ((0, 0), (40, 32))] {
            repaint(&mut program, at, size, 99);
            let shown = outer.show(&program, pane);
            assert_eq!(outer.colors(&shown, corner), [200; 16 * 16 * 3]);
        }
    }

    #[test]
    fn parts_give_way_when_they_could_not_line_up_or_cover() {
        let pane = Rect::new(0, 0, 20, 6);
        let whole_again = |setup: &dyn Fn(&mut Terminal, &mut Outer)| {
            let mut program = emulator(20, 6, (8, 16));
            let mut outer = Outer::new((8, 16));
            setup(&mut program, &mut outer);
            let first = outer.show(&program, pane)[0].image_id;
            repaint(&mut program, (2, 2), (3, 3), 99);
            let shown = outer.show(&program, pane);
            assert_eq!(shown.len(), 1);
            shown[0].image_id != first
        };
        assert!(whole_again(&|term, outer| {
            send(term, "a=T,f=32,s=40,v=32,i=7", &rgba(40, 32));
            outer.renderer.set_image_parts(false);
        }));
        assert!(whole_again(&|term, _| {
            send(term, "a=T,f=32,s=40,v=32,i=7,c=10,r=4", &rgba(40, 32));
        }));

        let mut program = emulator(20, 6, (8, 16));
        let mut outer = Outer::new((8, 16));
        send(&mut program, "a=T,f=32,s=40,v=32,i=7", &[255; 40 * 32 * 4]);
        let first = outer.show(&program, pane)[0].image_id;
        send(
            &mut program,
            "a=f,f=32,i=7,r=1,X=1,x=2,y=2,s=1,v=1",
            &[9, 9, 9, 0],
        );
        let shown = outer.show(&program, pane);
        assert_eq!(shown.len(), 1);
        assert_ne!(shown[0].image_id, first);
        send(
            &mut program,
            "a=f,f=32,i=7,r=1,X=1,x=2,y=2,s=1,v=1",
            &[9, 9, 9, 255],
        );
        assert_eq!(outer.show(&program, pane).len(), 2);

        let mut counts = Vec::new();
        for step in 0..PARTS as u32 + 2 {
            repaint(&mut program, (step * 3, 20), (1, 1), 50);
            counts.push(outer.show(&program, pane).len());
        }
        assert_eq!(counts, [3, 4, 5, 6, 7, 8, 9, 1, 2, 3]);
    }

    #[test]
    fn images_arrive_in_temporary_files_and_no_other_file_is_read() {
        use ratatui::layout::Size;
        let size = super::super::content_size(Size::new(20, 6), false, Some((8, 16)));
        let mut program = super::super::emulator(size).unwrap();
        let mut outer = Outer::new((8, 16));
        let pane = Rect::new(0, 0, 20, 6);
        let name = format!("tty-graphics-protocol-naive-{}.rgb", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, rgb(4, 2)).unwrap();
        let file = path.to_str().unwrap().as_bytes();
        send(&mut program, "a=T,t=f,f=24,s=4,v=2,i=7", file);
        assert!(outer.show(&program, pane).is_empty());
        assert!(path.exists());
        send(&mut program, "a=T,t=t,f=24,s=4,v=2,i=7", file);
        let shown = outer.show(&program, pane);
        assert_eq!(shown.len(), 1);
        assert_eq!(outer.pixels(shown[0].image_id), rgb(4, 2));
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn images_arrive_in_shared_memory() {
        use ratatui::layout::Size;
        let size = super::super::content_size(Size::new(20, 6), false, Some((8, 16)));
        let mut program = super::super::emulator(size).unwrap();
        let mut outer = Outer::new((8, 16));
        let name = format!("/naive-image-{}", std::process::id());
        let object = std::ffi::CString::new(name.as_str()).unwrap();
        let pixels = rgb(4, 2);
        // SAFETY: the mapping is as long as the object and outlives the copy.
        unsafe {
            let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
            let file = libc::shm_open(object.as_ptr(), flags, 0o600 as libc::c_uint);
            assert!(file >= 0);
            assert_eq!(libc::ftruncate(file, pixels.len() as libc::off_t), 0);
            let (access, kind) = (libc::PROT_WRITE, libc::MAP_SHARED);
            let memory = libc::mmap(std::ptr::null_mut(), pixels.len(), access, kind, file, 0);
            assert_ne!(memory, libc::MAP_FAILED);
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), memory.cast(), pixels.len());
            libc::munmap(memory, pixels.len());
            libc::close(file);
        }
        send(&mut program, "a=T,t=s,f=24,s=4,v=2,i=7", name.as_bytes());
        let shown = outer.show(&program, Rect::new(0, 0, 20, 6));
        assert_eq!(shown.len(), 1);
        assert_eq!(outer.pixels(shown[0].image_id), pixels);
        // SAFETY: the name is a valid C string.
        assert!(unsafe { libc::shm_open(object.as_ptr(), libc::O_RDONLY, 0 as libc::c_uint) } < 0);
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
            assert_eq!(source(&shown[0]), [0, 0, 3, 3]);
            assert_eq!(shown[0].z, i32::MIN / 2);
        }
    }

    #[test]
    fn placeholder_cells_show_their_part_of_the_image() {
        let mut program = emulator(20, 6, (8, 16));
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
        let mut huge = png.clone();
        huge[16..24].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
        send(&mut program, "a=T,f=100,i=8", &huge);
        assert!(program.kitty_graphics().unwrap().image(8).is_none());
    }

    #[cfg(unix)]
    async fn large_frame(data: &[u8]) -> super::super::Terminal {
        use naive_client::TerminalSpec;
        use tokio::sync::mpsc;

        let pane = Rect::new(0, 0, 80, 24);
        let file = tempfile::Builder::new()
            .prefix("tty-graphics-protocol-naive-")
            .tempfile()
            .unwrap();

        std::fs::write(file.path(), data).unwrap();
        let path = STANDARD.encode(file.path().as_os_str().as_encoded_bytes());
        let command =
            format!("\x1b_Ga=T,t=t,f=32,s=3000,v=2200,i=7,c=80,r=24,C=1,q=2;{path}\x1b\\");
        let spec = TerminalSpec {
            host: None,
            cwd: std::env::temp_dir(),
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "test -t 1 && printf '%s' \"$1\"".into(),
                "send".into(),
                command,
            ],
        };
        let (tx, mut rx) = mpsc::channel(8);
        let mut program =
            super::super::Terminal::spawn(&spec, pane.as_size(), tx, 1, None, Some((8, 16)))
                .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(chunk) = rx.recv().await {
                if chunk.bytes.is_empty() {
                    break;
                }
                program.process(&chunk.bytes, true);
            }
        })
        .await
        .unwrap();
        assert!(
            program
                .emulator
                .kitty_graphics()
                .unwrap()
                .image(7)
                .unwrap()
                .data()
                .unwrap()
                == data
        );
        program
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_large_translucent_frame_survives_a_live_pty_and_is_released() {
        let pane = Rect::new(0, 0, 80, 24);
        let data = [19, 127, 230, 128].repeat(3000 * 2200);
        let program = large_frame(&data).await;
        let mut outer = Outer::new((8, 16));
        let shown = outer.show(&program.emulator, pane);
        assert_eq!(shown.len(), 1);
        let id = shown[0].image_id;
        assert_eq!(cells(&shown[0]), (0, 0, 80, 24));
        assert!(outer.pixels(id) == data);
        drop(program);
        assert!(outer.paint(&[]).is_empty());
        assert!(outer.term.kitty_graphics().unwrap().image(id).is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_noisy_frame_keeps_its_alpha_and_a_zoom_recovers_original_pixels() {
        let data = noise(3000, 2200);
        let mut program = large_frame(&data).await;
        let pane = Rect::new(0, 0, 80, 24);
        let mut outer = Outer::new((8, 16));
        let strips = outer
            .renderer
            .capture(&program.emulator)
            .unwrap()
            .images(pane);
        let mut text = Graphics::new(None);
        let mut buffer = Buffer::empty(pane);
        let mut bytes = Vec::new();
        text.paint(&strips, &[], &mut buffer, false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());
        let shown = outer.paint(&strips);
        assert_eq!(shown.len(), 1);
        assert_eq!(cells(&shown[0]), (0, 0, 80, 24));
        let id = shown[0].image_id;
        let [x, y, w, h] = source(&shown[0]);
        assert_eq!((x, y), (0, 0));
        assert!(w >= 2929 && h >= 2147 && w < 3000 && h < 2200);
        assert!(w.abs_diff(h * 3000 / 2200) <= 2);
        let reduced = outer.pixels(id);
        assert_eq!(reduced.len(), (w * h * 4) as usize);
        assert!(reduced.len().div_ceil(3) * 4 <= UPLOAD_BUDGET);
        assert!(
            reduced
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0 && p[3] < 255)
        );
        outer
            .painter
            .paint(&strips, &[], &mut buffer, false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());

        let mut narrow = Outer::new((12, 24));
        let narrow_strips = outer
            .renderer
            .capture(&program.emulator)
            .unwrap()
            .images(Rect::new(0, 0, 40, 24));
        let crop = narrow.paint(&narrow_strips);
        assert_eq!(cells(&crop[0]), (0, 0, 40, 24));
        assert_eq!(source(&crop[0]), [0, 0, 1500, 2200]);
        let exact = narrow.pixels(crop[0].image_id);
        assert_eq!(exact.len(), 1500 * 2200 * 4);
        assert!(
            exact
                .as_chunks::<{ 1500 * 4 }>()
                .0
                .iter()
                .zip(data.as_chunks::<{ 3000 * 4 }>().0.iter())
                .all(|(sent, row)| sent == &row[..1500 * 4])
        );
        program.emulator.vt_write(
            concat!(
                "\x1b_Ga=d,d=i,i=7,q=2\x1b\\",
                "\x1b_Ga=p,i=7,x=731,y=503,w=640,h=384,c=80,r=24,C=1,q=2\x1b\\"
            )
            .as_bytes(),
        );
        let zoom = outer.show(&program.emulator, pane);
        assert_eq!(zoom.len(), 1);
        assert_eq!(cells(&zoom[0]), (0, 0, 80, 24));
        assert_eq!(source(&zoom[0]), [0, 0, 640, 384]);
        let exact = outer.pixels(zoom[0].image_id);
        assert_eq!(exact.len(), 640 * 384 * 4);
        assert!(
            exact
                .as_chunks::<{ 640 * 4 }>()
                .0
                .iter()
                .zip(data.as_chunks::<{ 3000 * 4 }>().0.iter().skip(503))
                .all(|(sent, row)| sent == &row[731 * 4..(731 + 640) * 4])
        );
        assert!(outer.term.kitty_graphics().unwrap().image(id).is_none());
        assert!(outer.paint(&[]).is_empty());
        assert!(
            outer
                .term
                .kitty_graphics()
                .unwrap()
                .image(zoom[0].image_id)
                .is_none()
        );
    }

    fn noise(width: usize, height: usize) -> Vec<u8> {
        let mut state = 7u32;
        let mut data = vec![0; width * height * 4];
        for pixel in data.as_chunks_mut::<4>().0 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            pixel.copy_from_slice(&state.to_le_bytes());
        }
        data
    }

    fn send_file(program: &mut Terminal, keys: &str, data: &[u8]) {
        let file = tempfile::Builder::new()
            .prefix("tty-graphics-protocol-naive-")
            .tempfile()
            .unwrap();
        std::fs::write(file.path(), data).unwrap();
        send(program, keys, file.path().as_os_str().as_encoded_bytes());
    }

    #[test]
    fn an_oversized_background_leaves_room_for_a_tile_and_its_updates() {
        let pane = Rect::new(0, 0, 80, 24);
        let mut program = emulator(80, 24, (8, 16));
        send_file(
            &mut program,
            "a=T,t=t,f=32,s=3456,v=2304,i=3,c=80,r=24,C=1",
            &noise(3456, 2304),
        );
        let tile = [246, 171, 39, 255].repeat(64 * 64);
        program.vt_write(b"\x1b[8;17H");
        send_file(&mut program, "a=T,t=t,f=32,s=64,v=64,i=7,C=1,z=1", &tile);
        let mut outer = Outer::new((8, 16));
        let strips = outer.renderer.capture(&program).unwrap().images(pane);
        assert_eq!(strips.len(), 2);
        let mut shown = outer.paint(&strips);
        shown.sort_by_key(|p| p.z);
        assert_eq!(shown.len(), 2);
        assert_eq!(cells(&shown[0]), (0, 0, 80, 24));
        assert_eq!(cells(&shown[1]), (16, 7, 8, 4));
        assert_eq!(outer.pixels(shown[1].image_id), tile);
        let total = shown
            .iter()
            .map(|p| outer.pixels(p.image_id).len().div_ceil(3) * 4)
            .sum::<usize>();
        assert!(total <= UPLOAD_BUDGET);
        let tile_id = shown[1].image_id;
        let mut bytes = Vec::new();
        outer
            .painter
            .paint(&strips, &[], &mut Buffer::empty(pane), false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());

        repaint(&mut program, (3, 5), (12, 20), 91);
        let mut strips = outer.renderer.capture(&program).unwrap().images(pane);
        assert_eq!(strips.len(), 3);
        strips.push(chat());
        for _ in 0..2 {
            let mut layers = outer.paint(&strips);
            assert_eq!(layers.len(), 4);
            layers.sort_by_key(|p| p.z);
            assert!(layers.iter().any(|p| p.image_id == shown[0].image_id));
            assert_eq!(layers[2].image_id, tile_id);
            let patch = &layers[3];
            assert_eq!(cells(patch), (16, 7, 2, 2));
            assert_eq!((patch.cell_offset_x, patch.cell_offset_y), (3, 5));
            assert_eq!((patch.pixel_width, patch.pixel_height), (12, 20));
            assert_eq!(
                outer.pixels(patch.image_id),
                [91, 91, 91, 255].repeat(12 * 20)
            );
            assert!(layers.iter().any(|p| source(p) == [0, 0, 1, 2]));
            strips.reverse();
        }
        outer
            .painter
            .paint(&strips, &[], &mut Buffer::empty(pane), false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());
        send(&mut program, "a=d,d=I,i=3", b"");
        let remaining = outer.show(&program, pane);
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|p| p.image_id == tile_id));
        assert!(outer.paint(&[]).is_empty());
        for p in remaining {
            assert!(
                outer
                    .term
                    .kitty_graphics()
                    .unwrap()
                    .image(p.image_id)
                    .is_none()
            );
        }
    }

    #[test]
    fn two_large_frames_share_space_and_the_survivor_recovers_its_pixels() {
        let pane = Rect::new(0, 0, 80, 24);
        let mut program = emulator(80, 24, (8, 16));
        let data = noise(2048, 2048);
        send_file(
            &mut program,
            "a=T,t=t,f=32,s=2048,v=2048,i=3,c=40,r=24,C=1",
            &data,
        );
        program.vt_write(b"\x1b[1;41H");
        send_file(
            &mut program,
            "a=T,t=t,f=32,s=2048,v=2048,i=4,c=40,r=24,C=1",
            &data,
        );
        let mut outer = Outer::new((8, 16));
        let mut strips = outer.renderer.capture(&program).unwrap().images(pane);
        let mut shown = outer.paint(&strips);
        shown.sort_by_key(|p| p.viewport_col);
        assert_eq!(shown.len(), 2);
        assert_eq!(cells(&shown[0]), (0, 0, 40, 24));
        assert_eq!(cells(&shown[1]), (40, 0, 40, 24));
        assert_ne!(shown[0].image_id, shown[1].image_id);
        let mut total = 0;
        for p in &shown {
            assert!((1773..=1774).contains(&p.source_width));
            assert_eq!(p.source_width, p.source_height);
            total += outer.pixels(p.image_id).len().div_ceil(3) * 4;
        }
        assert!(total <= UPLOAD_BUDGET);
        strips.reverse();
        let mut bytes = Vec::new();
        outer
            .painter
            .paint(&strips, &[], &mut Buffer::empty(pane), false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());
        send(&mut program, "a=d,d=I,i=3", b"");
        let remaining = outer.show(&program, pane);
        assert_eq!(remaining.len(), 1);
        assert_eq!(cells(&remaining[0]), (40, 0, 40, 24));
        assert!(outer.pixels(remaining[0].image_id) == data);
        for p in shown {
            assert!(
                outer
                    .term
                    .kitty_graphics()
                    .unwrap()
                    .image(p.image_id)
                    .is_none()
            );
        }
        assert!(outer.paint(&[]).is_empty());
        assert!(
            outer
                .term
                .kitty_graphics()
                .unwrap()
                .image(remaining[0].image_id)
                .is_none()
        );
    }
}
