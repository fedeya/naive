use super::{TextFormat, TextRow};
use base64::{Engine, engine::general_purpose::STANDARD};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::RgbaImage;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub struct Graphic {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub png: Arc<str>,
}

#[derive(Debug)]
pub struct PixelRow {
    pub cells: Box<[[[u8; 4]; 2]]>,
    pub graphic: Option<Arc<Graphic>>,
    pub index: u16,
    pub count: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Thumbnail {
    image: RgbaImage,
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
            action: None,
            image: RgbaImage::from_raw(width, height, bytes)?,
            columns: columns.min(128),
            rows: rows.min(40),
        })
    }
}

impl Thumbnail {
    pub fn fit(&self, width: u32, height: u32) -> Vec<PixelRow> {
        let width = width.clamp(1, 1000);
        let height = height.clamp(1, 1000);
        // A terminal cell holds two vertical samples.
        let (w, h) = self.image.dimensions();
        let scale = (width as f64 / w as f64).min((height * 2) as f64 / h as f64);
        let scaled = |n: u32| ((n as f64 * scale).round() as u32).max(1);
        let mut pixels = RgbaImage::new(scaled(w), scaled(h));
        let options =
            ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom));
        Resizer::new()
            .resize(&self.image, &mut pixels, &options)
            .expect("both images use RGBA8");
        let mut rows = Vec::new();
        for y in (0..pixels.height()).step_by(2) {
            let bottom = (y + 1).min(pixels.height() - 1);
            let cells = (0..pixels.width())
                .map(|x| [pixels[(x, y)].0, pixels[(x, bottom)].0])
                .collect();
            rows.push(PixelRow {
                cells,
                graphic: self.graphic.clone(),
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
