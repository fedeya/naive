use super::{TextFormat, TextRow};
use base64::{Engine, engine::general_purpose::STANDARD};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::RgbaImage;
use std::sync::Arc;

/// How the pixels of a graphic are stored before the base64 encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pixels {
    #[default]
    Png,
    /// Three bytes per pixel, row by row.
    Rgb,
    /// Four bytes per pixel, row by row.
    Rgba,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Graphic {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// The pixels in base64, ready for the outer terminal.
    pub data: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct PixelRow {
    pub cells: Box<[[[u8; 4]; 2]]>,
    pub graphic: Option<Arc<Graphic>>,
    pub cell: (u16, u16),
    pub index: u16,
    pub count: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Thumbnail {
    image: RgbaImage,
    pub size: (u32, u32),
    pub cell: (u16, u16),
    pub action: Option<Arc<str>>,
    pub graphic: Option<Arc<Graphic>>,
    columns: u32,
    rows: u32,
}

impl Thumbnail {
    pub fn new(rgba: &[u8], width: u32, height: u32, columns: u32, rows: u32) -> Option<Self> {
        if !(1..=128).contains(&width)
            || !(1..=80).contains(&height)
            || columns == 0
            || rows == 0
            || rgba.len() != (width * height * 4).div_ceil(3) as usize * 4
        {
            return None;
        }
        let bytes = STANDARD.decode(rgba).ok()?;
        if bytes.len() != (width * height * 4) as usize {
            return None;
        }
        Some(Self {
            graphic: None,
            size: (width, height),
            cell: (1, 2),
            action: None,
            image: RgbaImage::from_raw(width, height, bytes)?,
            columns: columns.min(128),
            rows: rows.min(40),
        })
    }
}

/// Part of an image at a chosen scale. Pixels are those of the original file
/// and of the terminal, so a zoom of 1 maps one to the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub size: (u32, u32),
    pub zoom: f64,
    /// The image point to center, as fractions of its size.
    pub center: (f64, f64),
    /// Pixels per cell of the terminal that sets the layout.
    pub cell: (u16, u16),
}

/// The cells to cover along one axis and the image pixels they show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub offset: u16,
    pub cells: u16,
    pub start: f64,
    pub length: f64,
}

impl Viewport {
    /// Horizontal and vertical sections for a view of this many cells.
    pub fn sections(&self, (columns, rows): (u16, u16), cell: (u16, u16)) -> (Section, Section) {
        (
            self.section(self.size.0, self.center.0, columns, cell.0),
            self.section(self.size.1, self.center.1, rows, cell.1),
        )
    }

    fn section(&self, size: u32, center: f64, cells: u16, cell: u16) -> Section {
        let size = f64::from(size);
        let room = f64::from(cells) * f64::from(cell);
        let covered = size * self.zoom / f64::from(cell);
        if covered > f64::from(cells) {
            let length = room / self.zoom;
            return Section {
                offset: 0,
                cells,
                start: (center * size - length / 2.0).clamp(0.0, (size - length).max(0.0)),
                length,
            };
        }
        // At actual size, the last cell can be partially covered.
        let covered = if self.zoom == 1.0 {
            covered.ceil()
        } else {
            covered.round()
        };
        let covered = (covered as u16).clamp(1, cells.max(1));
        Section {
            offset: cells.saturating_sub(covered) / 2,
            cells: covered,
            start: 0.0,
            length: size,
        }
    }
}

impl Thumbnail {
    /// Fit the source in whole cells before sampling either half of each row.
    pub fn fit_cells(
        (width, height): (u32, u32),
        (columns, rows): (u16, u16),
        (cw, ch): (u16, u16),
    ) -> (u16, u16) {
        let w = f64::from(width) / f64::from(cw);
        let h = f64::from(height) / f64::from(ch);
        let scale = (f64::from(columns) / w).min(f64::from(rows) / h);
        (
            ((w * scale).round() as u16).clamp(1, columns),
            ((h * scale).round() as u16).clamp(1, rows),
        )
    }

    pub fn fit(&self, width: u32, height: u32) -> Vec<PixelRow> {
        let bounds = (width.clamp(1, 1000) as u16, height.clamp(1, 1000) as u16);
        let (columns, rows) = Self::fit_cells(self.size, bounds, self.cell);
        self.sample(columns.into(), u32::from(rows) * 2, ResizeOptions::new())
    }

    /// Samples for the same region that a terminal with graphics shows.
    pub fn view(&self, view: &Viewport, (x, y): (Section, Section)) -> Vec<PixelRow> {
        let (w, h) = self.image.dimensions();
        // Rounding can push a crop just past the edge, which the resizer rejects.
        let crop = |section: Section, size: u32, samples: u32| {
            let samples = f64::from(samples);
            let scale = samples / f64::from(size.max(1));
            let start = (section.start * scale).min(samples);
            (start, (section.length * scale).min(samples - start))
        };
        let (left, width) = crop(x, view.size.0, w);
        let (top, height) = crop(y, view.size.1, h);
        let options = ResizeOptions::new().crop(left, top, width, height);
        self.sample(x.cells.into(), u32::from(y.cells) * 2, options)
    }

    /// Resample the already decoded color samples without reading the original PNG.
    pub fn scaled_rgba(&self, width: u32, height: u32) -> Vec<u8> {
        self.resize(width, height, ResizeOptions::new()).into_raw()
    }

    fn resize(&self, width: u32, height: u32, options: ResizeOptions) -> RgbaImage {
        let mut pixels = RgbaImage::new(width, height);
        let options = options.resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom));
        Resizer::new()
            .resize(&self.image, &mut pixels, &options)
            .expect("both images use RGBA8");
        pixels
    }

    fn sample(&self, width: u32, height: u32, options: ResizeOptions) -> Vec<PixelRow> {
        let pixels = self.resize(width, height, options);
        let mut rows = Vec::new();
        for y in (0..pixels.height()).step_by(2) {
            let bottom = (y + 1).min(pixels.height() - 1);
            let cells = (0..pixels.width())
                .map(|x| [pixels[(x, y)].0, pixels[(x, bottom)].0])
                .collect();
            rows.push(PixelRow {
                cells,
                graphic: self.graphic.clone(),
                cell: self.cell,
                index: (y / 2) as u16,
                count: pixels.height().div_ceil(2) as u16,
            });
        }
        rows
    }

    pub(super) fn lines(&self, text: &str, width: usize) -> Vec<TextRow> {
        let mut lines = Vec::new();
        for row in self.fit(self.columns.min(width.max(1) as u32), self.rows) {
            let mut line = TextRow {
                offset: lines.len() + 1,
                ..Default::default()
            };
            if let Some(value) = &self.action {
                line.actions.push(super::TextAction {
                    range: 0..row.cells.len(),
                    value: value.clone(),
                    underline: false,
                });
            }
            line.pixels = Some(Box::new(row));
            lines.push(line);
        }
        if !text.is_empty() {
            let count = lines.len();
            for mut row in TextFormat::Plain.rows(text, width) {
                row.offset += count;
                lines.push(row);
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_viewport_covers_the_view_or_centers_a_smaller_image() {
        let view = |zoom, center| Viewport {
            size: (1000, 400),
            zoom,
            center,
            cell: (10, 20),
        };
        let section = |offset, cells, start, length| Section {
            offset,
            cells,
            start,
            length,
        };
        let sections = |view: Viewport| view.sections((50, 30), view.cell);
        // Actual size overflows the width. The height is centered.
        assert_eq!(
            sections(view(1.0, (0.5, 0.5))),
            (section(0, 50, 250.0, 500.0), section(5, 20, 0.0, 400.0))
        );
        // The edges of the image stop at the edges of the view.
        assert_eq!(
            sections(view(2.0, (0.0, 1.0))),
            (section(0, 50, 0.0, 250.0), section(0, 30, 100.0, 300.0))
        );
        assert_eq!(
            sections(view(0.25, (0.0, 0.0))),
            (section(12, 25, 0.0, 1000.0), section(12, 5, 0.0, 400.0))
        );

        // Two samples, red on the left and blue on the right.
        let rgba = STANDARD.encode([255, 0, 0, 255, 0, 0, 255, 255]);
        let image = Thumbnail::new(rgba.as_bytes(), 2, 1, 8, 8).unwrap();
        let right = view(4.0, (1.0, 0.5));
        let rows = image.view(&right, sections(right));
        assert_eq!((rows.len(), rows[0].cells.len()), (30, 50));
        assert_eq!(rows[0].cells[49], [[0, 0, 255, 255]; 2]);
    }

    #[test]
    fn a_whole_image_never_samples_past_its_thumbnail() {
        let rgba = STANDARD.encode(vec![255; 128 * 61 * 4]);
        let image = Thumbnail::new(rgba.as_bytes(), 128, 61, 128, 40).unwrap();
        // The height of 990x468 scales to slightly more than 61 rows.
        for size in (129..2000).map(|w| (w, w * 61 / 128)).chain([(990, 468)]) {
            for (zoom, center) in [(0.1, 0.5), (3.0, 1.0)] {
                let view = Viewport {
                    size,
                    zoom,
                    center: (center, center),
                    cell: (10, 20),
                };
                let rows = image.view(&view, view.sections((20, 10), view.cell));
                assert!(!rows.is_empty(), "{size:?}");
            }
        }
    }

    #[test]
    fn pairs_pixels_and_preserves_text_in_narrow_views() {
        let rgba = STANDARD.encode([255, 0, 0, 255, 0, 0, 255, 255]);
        let body = Thumbnail::new(rgba.as_bytes(), 1, 2, 8, 8).unwrap();
        let rows = body.lines("ok", 1);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0].pixels.as_ref().unwrap().cells[0],
            [[255, 0, 0, 255], [0, 0, 255, 255]]
        );
        assert_eq!(rows[1].text, "o");
        assert_eq!(rows[2].offset, 3);
        assert_eq!(body.lines("", 5).len(), 5);
        assert!(Thumbnail::new(b"broken", 1, 2, 8, 8).is_none());
        assert!(Thumbnail::new(rgba.as_bytes(), 1, 1, 8, 8).is_none());
    }
}
