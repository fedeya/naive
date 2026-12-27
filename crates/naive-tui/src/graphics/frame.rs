use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder},
};
use naive_ui::{Graphic, Pixels};

use super::{Fit, Layout, Placement, Planned, UPLOAD_BUDGET, Upload};

const PNG_THRESHOLD: usize = 64 << 10;
const LIMIT: usize = UPLOAD_BUDGET / 4 * 3;

/// A snapshot shared by the emulator's mirror and every attached writer.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(super) info: Arc<Graphic>,
    data: Arc<Vec<u8>>,
    full: OnceLock<Option<Arc<Graphic>>>,
}

impl Frame {
    pub(crate) fn new(
        key: String,
        (width, height): (u32, u32),
        pixels: Pixels,
        data: Arc<Vec<u8>>,
    ) -> Self {
        Self {
            info: Arc::new(Graphic {
                key,
                width,
                height,
                pixels,
                ..Default::default()
            }),
            data,
            full: OnceLock::new(),
        }
    }

    pub(crate) fn raw_budget(&self) -> usize {
        self.data.len().div_ceil(3) * 4
    }

    pub(crate) fn budget(&self) -> usize {
        match self.full.get() {
            Some(Some(image)) => image.data.len(),
            _ => self.raw_budget(),
        }
    }

    pub(super) fn full(&self) -> Option<&Arc<Graphic>> {
        self.full
            .get_or_init(|| {
                encode(
                    &self.info.key,
                    self.info.width,
                    self.info.height,
                    self.info.pixels,
                    &self.data,
                    LIMIT,
                )
            })
            .as_ref()
    }

    fn region(&self, key: &str, place: Placement, budget: usize) -> Option<Arc<Graphic>> {
        let limit = budget / 4 * 3;
        if limit < 4 {
            return None;
        }
        let (w, h) = (place.width, place.height);
        let mut format = self.info.pixels;
        let mut bytes = if format == Pixels::Rgba { 4 } else { 3 };
        if place.x.checked_add(w)? > self.info.width || place.y.checked_add(h)? > self.info.height {
            return None;
        }
        let crop;
        let mut data = self.data.as_slice();
        if (w, h) != (self.info.width, self.info.height) {
            let start = place.x as usize * bytes;
            let rows = data
                .chunks_exact(self.info.width as usize * bytes)
                .skip(place.y as usize)
                .take(h as usize);
            let mut pixels = Vec::with_capacity(w as usize * h as usize * bytes);
            for row in rows {
                pixels.extend_from_slice(&row[start..start + w as usize * bytes]);
            }
            if let Some(image) = encode(key, w, h, format, &pixels, limit) {
                return Some(image);
            }
            crop = pixels;
            data = &crop;
        } else if let Some(image) = self.full()
            && image.data.len() <= budget
        {
            return Some(image.clone());
        } else if data.len() < PNG_THRESHOLD
            && let Some(image) = encode(key, w, h, format, data, limit)
        {
            return Some(image);
        }
        let rgb;
        if format == Pixels::Rgba && data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255) {
            rgb = data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, _]| [r, g, b])
                .collect::<Vec<_>>();
            format = Pixels::Rgb;
            bytes = 3;
            data = &rgb;
            if let Some(image) = encode(key, w, h, format, data, limit) {
                return Some(image);
            }
        }
        let max = (limit / bytes) as u32;
        let scale = (f64::from(max) / (f64::from(w) * f64::from(h))).sqrt();
        let width = ((f64::from(w) * scale) as u32).clamp(1, max);
        let height = ((f64::from(h) * scale) as u32).clamp(1, max / width);
        let kind = if bytes == 4 {
            PixelType::U8x4
        } else {
            PixelType::U8x3
        };
        let source = ImageRef::new(w, h, data, kind).ok()?;
        let mut target = Image::new(width, height, kind);
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
        Resizer::new().resize(&source, &mut target, &options).ok()?;
        Some(graphic(key, width, height, format, target.buffer()))
    }
}

fn encode(
    key: &str,
    width: u32,
    height: u32,
    format: Pixels,
    data: &[u8],
    limit: usize,
) -> Option<Arc<Graphic>> {
    if (data.len() >= PNG_THRESHOLD || data.len() > limit)
        && u64::from(width) * u64::from(height) <= super::STORAGE / 4
    {
        let color = if format == Pixels::Rgba {
            ExtendedColorType::Rgba8
        } else {
            ExtendedColorType::Rgb8
        };
        let capacity = data.len().min(limit + 1);
        let mut storage = vec![0; capacity];
        let mut png = std::io::Cursor::new(storage.as_mut_slice());
        let encoder = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, PngFilter::Sub);
        if encoder.write_image(data, width, height, color).is_ok()
            && (png.position() as usize) < capacity
        {
            let len = png.position() as usize;
            return Some(graphic(key, width, height, Pixels::Png, &storage[..len]));
        }
    }
    (data.len() <= limit).then(|| graphic(key, width, height, format, data))
}

fn graphic(key: &str, width: u32, height: u32, pixels: Pixels, data: &[u8]) -> Arc<Graphic> {
    Arc::new(Graphic {
        key: key.into(),
        width,
        height,
        pixels,
        data: STANDARD.encode(data).into(),
    })
}

/// Kitty can scale to whole cells only. Leave fractional edges at their
/// original pixel size so a reduced interior cannot cover adjacent content.
fn tiles(place: Placement, cell: (u16, u16), mut emit: impl FnMut(Placement)) {
    if place.fit != Fit::Actual {
        return emit(place);
    }
    let cuts = |length: u32, offset: u16, unit: u16| {
        let unit = u32::from(unit);
        let offset = u32::from(offset);
        let first = ((unit - offset) % unit).min(length);
        let last = length.saturating_sub((offset + length) % unit).max(first);
        [0, first, last, length]
    };
    let axis = |start: u16, offset: u16, unit: u16, skip: u32| {
        let pixel = u32::from(offset) + skip;
        (
            start + (pixel / u32::from(unit)) as u16,
            (pixel % u32::from(unit)) as u16,
        )
    };
    for &[top, bottom] in cuts(place.height, place.offset.1, cell.1).array_windows() {
        for &[left, right] in cuts(place.width, place.offset.0, cell.0).array_windows() {
            let (width, height) = (right - left, bottom - top);
            if width == 0 || height == 0 {
                continue;
            }
            let (x, dx) = axis(place.cells.x, place.offset.0, cell.0, left);
            let (y, dy) = axis(place.cells.y, place.offset.1, cell.1, top);
            let cols = width.div_ceil(cell.0.into()) as u16;
            let rows = height.div_ceil(cell.1.into()) as u16;
            emit(Placement {
                x: place.x + left,
                y: place.y + top,
                width,
                height,
                cells: ratatui::layout::Rect::new(x, y, cols, rows),
                offset: (dx, dy),
                fit: if width.is_multiple_of(cell.0.into()) && height.is_multiple_of(cell.1.into())
                {
                    Fit::Cells
                } else {
                    Fit::Actual
                },
                ..place
            });
        }
    }
}

/// Charge each visible frame once. Keep small frames and patches intact, then
/// divide the remaining space among distinct crops, including repeated layers.
pub(super) fn fit(
    wanted: &mut BTreeMap<String, Planned<'_>>,
    mut budget: usize,
    active: &BTreeMap<String, Upload>,
) -> usize {
    let mut frames: Vec<_> = wanted
        .extract_if(.., |_, plan| matches!(plan.layout, Layout::Embedded { .. }))
        .collect();
    frames.sort_by_key(|(_, plan)| plan.bytes);
    let mut crops = Vec::new();
    let mut left = frames.len();
    for (key, plan) in frames {
        if plan.bytes <= budget / left {
            budget -= plan.bytes;
            left -= 1;
            wanted.insert(key, plan);
        } else {
            let Layout::Embedded { frame, placed, .. } = plan.layout else {
                unreachable!()
            };
            let mut sources = BTreeMap::new();
            for place in plan.places {
                tiles(place, placed.cell, |tile| {
                    let source = [tile.x, tile.y, tile.width, tile.height];
                    sources.entry(source).or_insert_with(Vec::new).push(tile);
                });
            }
            for ([_, _, w, h], places) in sources {
                crops.push((u64::from(w) * u64::from(h), frame, plan.layout, places));
            }
        }
    }

    crops.sort_by_key(|(area, ..)| *area);
    let mut left = crops.len();
    for (_, frame, layout, mut places) in crops {
        let allowance = budget / left;
        left -= 1;
        let Some(region) = Region::prepare(frame, places[0], allowance, active) else {
            continue;
        };
        for place in &mut places {
            *place = region.place(*place);
        }
        budget -= region.bytes;
        wanted.insert(
            region.key,
            Planned {
                layout,
                places,
                bytes: region.bytes,
                image: region.pixels.unwrap_or_else(|| frame.info.clone()),
            },
        );
    }
    budget
}

struct Region {
    key: String,
    bytes: usize,
    width: u32,
    height: u32,
    pixels: Option<Arc<Graphic>>,
}

impl Region {
    fn prepare(
        frame: &Frame,
        place: Placement,
        budget: usize,
        active: &BTreeMap<String, Upload>,
    ) -> Option<Self> {
        let source = format!(
            "{}:{}:{}:{}:{}:",
            frame.info.key, place.x, place.y, place.width, place.height
        );
        let range = (
            std::ops::Bound::Included(source.as_str()),
            std::ops::Bound::Unbounded,
        );
        if let Some((key, previous)) = active.range::<str, _>(range).next()
            && let Some(limit) = key
                .strip_prefix(&source)
                .and_then(|s| s.parse::<usize>().ok())
            && previous.bytes <= budget
            && let Some(shown) = previous.places.first()
            && (budget <= limit || (shown.width, shown.height) == (place.width, place.height))
        {
            return Some(Region {
                key: key.clone(),
                bytes: previous.bytes,
                width: shown.width,
                height: shown.height,
                pixels: None,
            });
        }
        let key = format!("{source}{budget}");
        let pixels = frame.region(&key, place, budget)?;
        Some(Region {
            key,
            bytes: pixels.data.len(),
            width: pixels.width,
            height: pixels.height,
            pixels: Some(pixels),
        })
    }

    fn place(&self, place: Placement) -> Placement {
        Placement {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
            ..place
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn partial_cells_keep_their_offsets_and_end_at_the_original_pixel() {
        let original = Placement {
            cells: Rect::new(1, 2, 4, 3),
            x: 40,
            y: 20,
            width: 26,
            height: 39,
            offset: (3, 5),
            fit: Fit::Actual,
            z: 7,
        };
        let mut area = 0;
        tiles(original, (8, 16), |p| {
            assert_eq!(
                u32::from(p.cells.x) * 8 + u32::from(p.offset.0),
                11 + p.x - 40
            );
            assert_eq!(
                u32::from(p.cells.y) * 16 + u32::from(p.offset.1),
                37 + p.y - 20
            );
            assert!(p.x + p.width <= 66 && p.y + p.height <= 59);
            assert_eq!(p.z, 7);
            let aligned = p.width == u32::from(p.cells.width) * 8
                && p.height == u32::from(p.cells.height) * 16;
            assert_eq!(p.fit == Fit::Cells, aligned);
            area += p.width * p.height;
        });
        assert_eq!(area, 26 * 39);
    }

    #[test]
    fn a_frame_that_already_fits_still_shares_a_smaller_lossless_upload() {
        let data = Arc::new([40, 90, 210, 130].repeat(1920 * 1080));
        let frame = Frame::new("screen".into(), (1920, 1080), Pixels::Rgba, data.clone());
        let image = frame.full().unwrap();
        assert!(Arc::ptr_eq(image, frame.full().unwrap()));
        assert_eq!(image.pixels, Pixels::Png);
        assert!(image.data.len() < frame.raw_budget());
        let png = STANDARD.decode(image.data.as_bytes()).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (1920, 1080));
        assert!(decoded.as_raw() == data.as_ref());
    }

    #[test]
    fn a_larger_budget_recovers_a_lossless_crop_without_reusing_the_small_upload() {
        let data: Vec<_> = (0..128u32 * 64)
            .flat_map(|n| n.wrapping_mul(2654435761).to_le_bytes())
            .collect();
        let frame = Frame::new("frame".into(), (128, 64), Pixels::Rgba, Arc::new(data));
        let place = Placement {
            cells: Rect::new(2, 3, 8, 4),
            x: 16,
            y: 0,
            width: 64,
            height: 64,
            fit: Fit::Actual,
            offset: (0, 0),
            z: 2,
        };
        let mut active = BTreeMap::new();
        let small = Region::prepare(&frame, place, 128, &active).unwrap();
        let shown = small.place(place);
        assert!(shown.width < place.width && shown.height < place.height);
        assert_eq!(shown.cells, place.cells);
        active.insert(
            small.key.clone(),
            Upload {
                id: 7,
                bytes: small.bytes,
                places: vec![shown],
                reusable: false,
            },
        );
        let same = Region::prepare(&frame, place, 128, &active).unwrap();
        assert!(same.pixels.is_none());
        assert_eq!(same.place(place), shown);
        let exact = Region::prepare(&frame, place, UPLOAD_BUDGET, &active).unwrap();
        assert_ne!(small.key, exact.key);
        assert_eq!(exact.place(place), Placement { x: 0, ..place });
        assert_eq!(
            exact.pixels.as_ref().unwrap().data.len(),
            (64usize * 64 * 4).div_ceil(3) * 4
        );
    }
}
