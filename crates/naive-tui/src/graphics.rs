//! Native images belong to the outer terminal. Only pixels reach this writer,
//! from a worker or from the image store of an embedded terminal. A child PTY
//! cannot supply terminal commands here.
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    io::{self, Write},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use crossterm::{cursor::MoveTo, queue};
use naive_ui::{Graphic, PixelRow, Pixels, Section, Thumbnail, Viewport};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

#[derive(Debug)]
pub(crate) struct Strip {
    image: Arc<Graphic>,
    /// Bounds a native placement can occupy across attached terminals.
    pub(crate) area: Rect,
    layout: Layout,
}

#[derive(Debug)]
enum Layout {
    Fallback,
    Inline {
        first: u16,
        total: u16,
        cell: (u16, u16),
    },
    Viewport {
        fallback: Rect,
        view: Option<Viewport>,
        thumbnail: Arc<Thumbnail>,
        background: Color,
        deferred: Option<[u8; 3]>,
    },
    Embedded {
        pane: Rect,
        placed: Embedded,
    },
}

/// Where an embedded program put an image, measured in the pixels of its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Embedded {
    /// The top-left cell, counted from the corner of the pane. It can be outside.
    pub at: (i32, i32),
    /// Pixels from the corner of that cell to the image.
    pub offset: (u32, u32),
    /// The size to draw at.
    pub size: (u32, u32),
    /// The part of the image to draw, as x, y, width and height.
    pub source: [u32; 4],
    /// The cell size the program measured with.
    pub cell: (u16, u16),
    pub z: i32,
}

/// How the outer terminal sizes a placement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fit {
    /// Stretch over the columns and rows.
    Cells,
    /// Skip scaling, so image pixels land on terminal pixels.
    Actual,
    /// Transmit a small raster and place it at its own pixel size.
    Raster(u32, u32),
    /// Fill the columns and keep the proportions.
    Columns,
    /// Fill the rows and keep the proportions.
    Rows,
}

pub(crate) fn line(
    row: &PixelRow,
    palette: &crate::palette::Palette,
) -> ratatui::text::Line<'static> {
    pixel_line(row, palette.base_rgb())
}

/// Two pixels per cell. The background is the lower one.
pub const PIXELS: &str = "▀";

fn pixel_line(row: &PixelRow, base: [u8; 3]) -> ratatui::text::Line<'static> {
    use crate::palette::Palette;
    use ratatui::style::Stylize;
    ratatui::text::Line::from_iter(row.cells.iter().map(|&[top, bottom]| {
        PIXELS
            .fg(Palette::pixel_on(base, top))
            .bg(Palette::pixel_on(base, bottom))
    }))
}

pub(crate) fn draw_line(
    frame: &mut ratatui::Frame,
    strips: &mut Vec<Strip>,
    area: Rect,
    content: &naive_ui::Line,
    palette: &crate::palette::Palette,
) {
    draw_line_with_overlays(frame, strips, area, content, palette, |_| false)
}

pub(crate) fn draw_line_with_overlays(
    frame: &mut ratatui::Frame,
    strips: &mut Vec<Strip>,
    area: Rect,
    content: &naive_ui::Line,
    palette: &crate::palette::Palette,
    covered: impl Fn(std::ops::Range<u16>) -> bool,
) {
    for (column, pixels) in &content.graphics {
        if *column >= area.width {
            continue;
        }
        let width = (area.width - column).min(pixels.cells.len() as u16);
        let rect = Rect::new(area.x + column, area.y, width, 1);
        if covered(*column..*column + width) {
            if let Some(image) = &pixels.graphic {
                strips.push(Strip {
                    image: Arc::clone(image),
                    area: rect,
                    layout: Layout::Fallback,
                });
            }
        } else {
            record(strips, rect, pixels);
        }
        frame.render_widget(line(pixels, palette), rect);
    }
}

pub(crate) fn record(strips: &mut Vec<Strip>, area: Rect, row: &PixelRow) {
    let Some(image) = &row.graphic else { return };
    if row.index > 0
        && let Some(last) = strips.iter_mut().rev().find(|strip| {
            strip.area.x == area.x
                && strip.area.bottom() == area.y
                && Arc::ptr_eq(&strip.image, image)
        })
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
            cell: row.cell,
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
    fit: Fit,
    /// Pixels from the corner of the first cell.
    offset: (u16, u16),
    z: i32,
}

const UPLOAD_BUDGET: usize = 32 << 20;

pub(crate) fn draw_samples(
    buffer: &mut Buffer,
    thumbnail: &Thumbnail,
    view: Option<Viewport>,
    area: Rect,
    image: Rect,
    base: [u8; 3],
) {
    use ratatui::widgets::Widget;
    let rows = match view {
        Some(v) => thumbnail.view(&v, v.sections((area.width, area.height), v.cell)),
        None => thumbnail.fit(area.width.into(), area.height.into()),
    };
    for (rect, row) in image.rows().zip(&rows) {
        pixel_line(row, base).render(rect, buffer);
    }
}

impl Strip {
    pub(crate) fn defer_samples(&mut self, base: [u8; 3]) -> bool {
        if let Layout::Viewport { deferred, .. } = &mut self.layout
            && self.image.pixels == Pixels::Png
            && !self.image.data.is_empty()
            && self.image.data.len() <= UPLOAD_BUDGET
        {
            *deferred = Some(base);
            return true;
        }
        false
    }

    pub(crate) fn deferred(&self) -> bool {
        matches!(
            self.layout,
            Layout::Viewport {
                deferred: Some(_),
                ..
            }
        )
    }

    pub(crate) fn can_place(&self, screen: Rect, cell: Option<(u16, u16)>) -> bool {
        self.area.intersection(screen) == self.area
            && cell.is_some_and(|(w, h)| w > 0 && h > 0 && self.place(screen, (w, h)).is_some())
    }

    pub(crate) fn draw_deferred(&self, buffer: &mut Buffer) {
        if let Layout::Viewport {
            fallback,
            view,
            ref thumbnail,
            deferred: Some(base),
            ..
        } = self.layout
        {
            draw_samples(buffer, thumbnail, view, self.area, fallback, base);
        }
    }

    pub(crate) fn flush_samples(&mut self, buffer: &mut Buffer) {
        self.draw_deferred(buffer);
        if let Layout::Viewport { deferred, .. } = &mut self.layout {
            *deferred = None;
        }
    }

    fn fallback(&self) -> Rect {
        match self.layout {
            Layout::Viewport { fallback, .. } => fallback,
            _ => self.area,
        }
    }

    pub(crate) fn hit_area(&self, cell: (u16, u16)) -> Rect {
        self.place(self.area, cell)
            .map_or_else(|| self.fallback(), |p| p.cells)
    }

    pub(crate) fn viewport(
        image: Arc<Graphic>,
        fallback: Rect,
        area: Rect,
        view: Option<Viewport>,
        thumbnail: Arc<Thumbnail>,
        background: Color,
    ) -> Self {
        Self {
            image,
            area,
            layout: Layout::Viewport {
                fallback,
                view,
                thumbnail,
                background,
                deferred: None,
            },
        }
    }

    /// An image of the program in `pane`. None when the pane shows none of it.
    pub(crate) fn embedded(image: Arc<Graphic>, pane: Rect, placed: Embedded) -> Option<Self> {
        let (cw, ch) = (i64::from(placed.cell.0), i64::from(placed.cell.1));
        if cw == 0 || ch == 0 {
            return None;
        }
        let cells = |at: i32, offset: u32, size: u32, cell: i64, limit: u16| {
            let end = i64::from(at) + ceil(i64::from(offset) + i64::from(size), cell);
            let start = (i64::from(at) + i64::from(offset) / cell).clamp(0, i64::from(limit));
            (
                start as u16,
                (end.clamp(start, i64::from(limit)) - start) as u16,
            )
        };
        let (x, width) = cells(placed.at.0, placed.offset.0, placed.size.0, cw, pane.width);
        let (y, height) = cells(placed.at.1, placed.offset.1, placed.size.1, ch, pane.height);
        let area = Rect::new(pane.x + x, pane.y + y, width, height);
        (!area.is_empty()).then_some(Self {
            image,
            area,
            layout: Layout::Embedded { pane, placed },
        })
    }

    /// Cut the image at the edges of the pane. A client with the cells of the
    /// program shows its pixels unscaled. Another one fills the same cells.
    fn clipped(
        &self,
        pane: Rect,
        placed: &Embedded,
        screen: Rect,
        cell: (u16, u16),
    ) -> Option<Placement> {
        let visible = pane.intersection(screen);
        let [sx, sy, sw, sh] = placed.source;
        if visible.is_empty() || sw == 0 || sh == 0 {
            return None;
        }
        let axis = |at: i32, offset: u32, size: u32, cell: u16, from: u16, to: u16| {
            let cell = i64::from(cell);
            let start = i64::from(at) * cell + i64::from(offset);
            let low = start.max(i64::from(from) * cell);
            let high = (start + i64::from(size)).min(i64::from(to) * cell);
            (low < high).then_some((low - start, high - low, low, cell))
        };
        let (from, to) = (visible.x - pane.x, visible.right() - pane.x);
        let (skip_x, width, left, cw) = axis(
            placed.at.0,
            placed.offset.0,
            placed.size.0,
            placed.cell.0,
            from,
            to,
        )?;
        let (from, to) = (visible.y - pane.y, visible.bottom() - pane.y);
        let (skip_y, height, top, ch) = axis(
            placed.at.1,
            placed.offset.1,
            placed.size.1,
            placed.cell.1,
            from,
            to,
        )?;
        let (columns, rows) = (
            ceil(left + width, cw) - left / cw,
            ceil(top + height, ch) - top / ch,
        );
        let cells = Rect::new(
            pane.x + (left / cw) as u16,
            pane.y + (top / ch) as u16,
            columns as u16,
            rows as u16,
        );
        if placed.size == (sw, sh) && cell == placed.cell {
            return Some(Placement {
                cells,
                x: sx + skip_x as u32,
                width: width as u32,
                y: sy + skip_y as u32,
                height: height as u32,
                fit: Fit::Actual,
                offset: ((left % cw) as u16, (top % ch) as u16),
                z: placed.z,
            });
        }
        let crop = |skip: i64, length: i64, size: u32, source: u32| {
            let scale = f64::from(source) / f64::from(size);
            let start = ((skip as f64 * scale).round() as u32).min(source - 1);
            let length = (length as f64 * scale).round() as u32;
            (start, length.clamp(1, source - start))
        };
        let (x, source_width) = crop(skip_x, width, placed.size.0, sw);
        let (y, source_height) = crop(skip_y, height, placed.size.1, sh);
        let whole = |start: i64, length: i64, cell: i64| start % cell == 0 && length % cell == 0;
        let fit = if whole(left, width, cw) && whole(top, height, ch) {
            Fit::Cells
        } else if columns * cw * height <= rows * ch * width {
            Fit::Columns
        } else {
            Fit::Rows
        };
        Some(Placement {
            cells,
            x: sx + x,
            width: source_width,
            y: sy + y,
            height: source_height,
            fit,
            offset: (0, 0),
            z: placed.z,
        })
    }

    fn viewport_placement(
        &self,
        bounds: Rect,
        view: Option<Viewport>,
        size: (u32, u32),
        screen: Rect,
        cell: (u16, u16),
    ) -> Option<Placement> {
        let measured = cell != (1, 2);
        let view = view.filter(|_| measured);
        let bounds = if view.is_some() {
            bounds
        } else {
            bounds.intersection(screen)
        };
        if bounds.is_empty() {
            return None;
        }
        let (cw, ch) = (u32::from(cell.0), u32::from(cell.1));
        let (room_w, room_h) = (u32::from(bounds.width) * cw, u32::from(bounds.height) * ch);
        let zoom = view.map_or_else(
            || (f64::from(room_w) / f64::from(size.0)).min(f64::from(room_h) / f64::from(size.1)),
            |v| v.zoom,
        );
        let scaled = |n| ((f64::from(n) * zoom).round() as u32).max(1);
        let (w, h) = (scaled(size.0), scaled(size.1));
        let small = u64::from(w) * u64::from(h) <= 128 * 80;
        let actual = (view.is_some() || small)
            && zoom == 1.0
            && size == (self.image.width, self.image.height);
        if measured
            && w <= room_w
            && h <= room_h
            && bounds.intersection(screen) == bounds
            && (actual || (small && (!w.is_multiple_of(cw) || !h.is_multiple_of(ch))))
        {
            let (left, top) = ((room_w - w) / 2, (room_h - h) / 2);
            return Some(Placement {
                cells: Rect::new(
                    bounds.x + (left / cw) as u16,
                    bounds.y + (top / ch) as u16,
                    ((left % cw + w).div_ceil(cw)) as u16,
                    ((top % ch + h).div_ceil(ch)) as u16,
                ),
                x: 0,
                y: 0,
                width: self.image.width,
                height: self.image.height,
                fit: if actual {
                    Fit::Actual
                } else {
                    Fit::Raster(w, h)
                },
                offset: ((left % cw) as u16, (top % ch) as u16),
                z: 0,
            });
        }
        let Some(view) = view else {
            let (columns, rows) = Thumbnail::fit_cells(size, (bounds.width, bounds.height), cell);
            return Some(Placement {
                cells: Rect::new(
                    bounds.x + (bounds.width - columns) / 2,
                    bounds.y + (bounds.height - rows) / 2,
                    columns,
                    rows,
                ),
                x: 0,
                y: 0,
                width: self.image.width,
                height: self.image.height,
                fit: Fit::Cells,
                offset: (0, 0),
                z: 0,
            });
        };
        let (x, y) = view.sections((bounds.width, bounds.height), cell);
        let area = Rect::new(bounds.x + x.offset, bounds.y + y.offset, x.cells, y.cells);
        let cells = area.intersection(screen);
        if cells.is_empty() {
            return None;
        }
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
            fit: if actual { Fit::Actual } else { Fit::Cells },
            offset: (0, 0),
            z: 0,
        })
    }

    fn place(&self, screen: Rect, (cw, ch): (u16, u16)) -> Option<Placement> {
        let (first, total, (w, h)) = match &self.layout {
            Layout::Viewport {
                view, thumbnail, ..
            } => {
                let size = view.map_or(thumbnail.size, |v| v.size);
                return self.viewport_placement(self.area, *view, size, screen, (cw, ch));
            }
            Layout::Embedded { pane, placed } => {
                return self.clipped(*pane, placed, screen, (cw, ch));
            }
            Layout::Fallback => return None,
            Layout::Inline { first, total, cell } => (*first, *total, *cell),
        };
        let same_aspect = u32::from(w) * u32::from(ch) == u32::from(h) * u32::from(cw);
        let bounds = (self.area.width, total);
        let (columns, rows) = if same_aspect {
            bounds
        } else {
            naive_ui::Thumbnail::fit_cells((self.image.width, self.image.height), bounds, (cw, ch))
        };
        let mut cells = self.area.intersection(screen);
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
            fit: Fit::Cells,
            offset: (0, 0),
            z: 0,
            y,
            height: (bottom - y).max(1),
            width: (u32::from(cells.width) * self.image.width / u32::from(columns)).max(1),
        })
    }
}

/// Divide two lengths, rounding up.
fn ceil(length: i64, by: i64) -> i64 {
    (length + by - 1) / by
}

const RECENT_IMAGES: usize = 4;
const MAX_CACHED_PIXELS: u64 = (6 << 20) / 4;
const ANIMATION_PIXEL_BUDGET: u64 = 64 << 20;

#[derive(Default)]
pub(crate) struct Graphics {
    cell: Option<(u16, u16)>,
    next: u32,
    clock: u64,
    active: BTreeMap<String, Upload>,
    recent: VecDeque<(String, u32)>,
}

struct Upload {
    id: u32,
    bytes: usize,
    decoded: u64,
    places: Vec<Placement>,
    reusable: bool,
    group: Option<Arc<str>>,
    used: u64,
}

fn upload_group(image: &Graphic, fit: Fit) -> Option<Arc<str>> {
    let group = image.group.as_ref()?;
    Some(match fit {
        Fit::Raster(w, h) => format!("raster:{w}x{h}:{group}").into(),
        _ => Arc::clone(group),
    })
}

fn decoded_bytes(image: &Graphic, fit: Fit) -> u64 {
    let (width, height) = match fit {
        Fit::Raster(w, h) => (w, h),
        _ => (image.width, image.height),
    };
    u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4)
}

pub(crate) fn resolve(
    strips: &mut Vec<Strip>,
    enabled: bool,
    resolve: impl FnOnce(&mut BTreeMap<String, naive_ui::VisibleGraphic>),
) {
    let mut visible: BTreeMap<String, naive_ui::VisibleGraphic> = BTreeMap::new();
    for strip in strips.iter() {
        if strip.area.is_empty() || matches!(strip.layout, Layout::Embedded { .. }) {
            continue;
        }
        if strip.image.pixels == Pixels::Pending {
            if enabled {
                visible.entry(strip.image.key.clone()).or_default().pending = true;
            }
            continue;
        }
        if let Some(base) = strip
            .image
            .group
            .as_deref()
            .and_then(|group| group.strip_prefix("anim:"))
        {
            visible.entry(base.to_owned()).or_default().animated = true;
        } else if !strip.image.key.is_empty() {
            visible.entry(strip.image.key.clone()).or_default();
        }
    }
    resolve(&mut visible);
    strips.retain_mut(|strip| {
        if strip.image.pixels != Pixels::Pending {
            return true;
        }
        let Some(image) = visible
            .get(&strip.image.key)
            .and_then(|entry| entry.resolved.as_ref())
        else {
            return false;
        };
        strip.image = Arc::clone(image);
        true
    });
}

impl Strip {
    pub(crate) fn keep_when_covered(&self) -> bool {
        !matches!(self.layout, Layout::Embedded { .. })
    }

    fn upload(&self, screen: Rect, cell: (u16, u16)) -> Option<(String, usize, Placement)> {
        let place = self.place(screen, cell)?;
        let (key, bytes) = match place.fit {
            Fit::Raster(w, h) => (
                format!("raster:{w}x{h}:{}", self.image.key),
                (w * h * 4).div_ceil(3) as usize * 4,
            ),
            _ => (self.image.key.clone(), self.image.data.len()),
        };
        Some((key, bytes, place))
    }
}

#[derive(Default)]
struct Plan<'a> {
    visible: BTreeMap<String, (&'a Strip, usize, Vec<Placement>)>,
    remaining: usize,
}

fn placements<'a>(strips: &'a [Strip], buffer: &mut Buffer, cell: (u16, u16)) -> Plan<'a> {
    let mut wanted = BTreeMap::new();
    let mut budget = UPLOAD_BUDGET;
    for strip in strips {
        let Some((key, bytes, place)) = strip.upload(buffer.area, cell) else {
            continue;
        };
        if !wanted.contains_key(&key) {
            if bytes > budget {
                continue;
            }
            budget -= bytes;
        }
        if !matches!(strip.layout, Layout::Embedded { .. }) {
            for pos in strip.fallback().intersection(buffer.area).positions() {
                buffer[pos].reset();
                if let Layout::Viewport { background, .. } = strip.layout {
                    buffer[pos].set_bg(background);
                }
            }
        }
        wanted
            .entry(key)
            .or_insert_with(|| (strip, bytes, Vec::new()))
            .2
            .push(place);
    }
    Plan {
        visible: wanted,
        remaining: budget,
    }
}

pub struct NativeImage {
    pub png: Arc<str>,
    pub size: (u32, u32),
    /// Source and destination rectangles in pixels, x, y, width, height.
    pub source: [u32; 4],
    pub destination: [u32; 4],
}

pub(super) fn layers(strips: &[Strip], buffer: &mut Buffer, cell: (u16, u16)) -> Vec<NativeImage> {
    let mut layers = Vec::new();
    let (cw, ch) = (u32::from(cell.0), u32::from(cell.1));
    for (strip, _, places) in placements(strips, buffer, cell).visible.into_values() {
        let image = &strip.image;
        if !matches!(image.pixels, Pixels::Png) {
            continue;
        }
        for place in places {
            let cells = place.cells;
            let (width, height) = match place.fit {
                Fit::Actual => (place.width, place.height),
                Fit::Raster(w, h) => (w, h),
                _ => (u32::from(cells.width) * cw, u32::from(cells.height) * ch),
            };
            layers.push(NativeImage {
                png: image.data.clone(),
                size: (image.width, image.height),
                source: [place.x, place.y, place.width, place.height],
                destination: [
                    u32::from(cells.x) * cw + u32::from(place.offset.0),
                    u32::from(cells.y) * ch + u32::from(place.offset.1),
                    width,
                    height,
                ],
            });
        }
    }
    layers
}

impl Graphics {
    pub fn new(cell: Option<(u16, u16)>) -> Self {
        let mut graphics = Self::default();
        graphics.set_cell(cell);
        graphics
    }

    pub fn cell(&self) -> Option<(u16, u16)> {
        self.cell
    }

    pub fn visible_images(&self) -> usize {
        self.active
            .values()
            .filter(|upload| !upload.places.is_empty())
            .count()
    }

    pub fn has_active_uploads(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn set_cell(&mut self, cell: Option<(u16, u16)>) {
        self.cell = cell.filter(|&(w, h)| w > 0 && h > 0);
    }

    pub fn paint(
        &mut self,
        strips: &[Strip],
        covered: &[Strip],
        buffer: &mut Buffer,
        resized: bool,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let Plan {
            visible: wanted,
            mut remaining,
        } = self
            .cell
            .map(|cell| placements(strips, buffer, cell))
            .unwrap_or_default();
        self.clock = self.clock.wrapping_add(1);
        let mut active_groups = HashSet::new();
        let mut pixel_remaining = ANIMATION_PIXEL_BUDGET;
        for (strip, _, places) in wanted.values() {
            if let Some(place) = places.first()
                && let Some(group) = upload_group(&strip.image, place.fit)
            {
                active_groups.insert(group);
                pixel_remaining =
                    pixel_remaining.saturating_sub(decoded_bytes(&strip.image, place.fit));
            }
        }
        let mut old = std::mem::take(&mut self.active);
        if let Some(cell) = self.cell {
            for strip in covered {
                if let Some((key, _, place)) = strip.upload(buffer.area, cell) {
                    if let Some(group) = upload_group(&strip.image, place.fit) {
                        active_groups.insert(group);
                    }
                    if !wanted.contains_key(&key)
                        && let Some(mut upload) = old.remove(&key)
                    {
                        if upload.bytes > remaining
                            || (upload.group.is_some() && upload.decoded > pixel_remaining)
                        {
                            write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", upload.id)?;
                            continue;
                        }
                        remaining -= upload.bytes;
                        if upload.group.is_some() {
                            pixel_remaining -= upload.decoded;
                        }
                        if !upload.places.is_empty() {
                            write!(out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", upload.id)?;
                            upload.places.clear();
                        }
                        upload.reusable = false;
                        self.active.insert(key, upload);
                    }
                }
            }
        }
        if resized || self.cell.is_none() {
            let gone = old
                .extract_if(.., |key, _| !wanted.contains_key(key))
                .map(|(_, upload)| upload.id);
            let hidden = self.recent.drain(..).map(|(_, id)| id);
            for id in gone.chain(hidden) {
                write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
            }
        }
        for (key, (strip, bytes, places)) in wanted {
            let image = &strip.image;
            let group = upload_group(image, places[0].fit);
            let decoded = decoded_bytes(image, places[0].fit);
            let reusable = group.is_none()
                && matches!(strip.layout, Layout::Inline { .. })
                && u64::from(image.width) * u64::from(image.height) <= MAX_CACHED_PIXELS;
            let id = if let Some(previous) = old.remove(&key) {
                let id = previous.id;
                if !resized && places == previous.places {
                    self.active.insert(
                        key,
                        Upload {
                            decoded,
                            reusable,
                            group,
                            used: self.clock,
                            ..previous
                        },
                    );
                    continue;
                }
                if !previous.places.is_empty() {
                    write!(out, "\x1b_Ga=d,d=i,i={id},q=2\x1b\\")?;
                }
                id
            } else if let Some((_, id)) = self
                .recent
                .iter()
                .position(|(k, _)| k == &key)
                .and_then(|i| self.recent.remove(i))
            {
                id
            } else {
                self.next = self.next.wrapping_add(1).max(1);
                if let (Fit::Raster(width, height), Layout::Viewport { thumbnail, .. }) =
                    (places[0].fit, &strip.layout)
                {
                    let data = STANDARD.encode(thumbnail.scaled_rgba(width, height));
                    transmit(
                        out,
                        self.next,
                        &Graphic {
                            width,
                            height,
                            pixels: Pixels::Rgba,
                            data: data.into(),
                            ..Default::default()
                        },
                    )?;
                } else {
                    transmit(out, self.next, image)?;
                }
                self.next
            };
            for place in &places {
                let rect = place.cells;
                queue!(out, MoveTo(rect.x, rect.y))?;
                write!(out, "\x1b_Ga=p,i={id},q=2,C=1")?;
                if !matches!(place.fit, Fit::Raster(..)) {
                    write!(
                        out,
                        ",x={},y={},w={},h={}",
                        place.x, place.y, place.width, place.height
                    )?;
                }
                match place.fit {
                    Fit::Cells => write!(out, ",c={},r={}", rect.width, rect.height)?,
                    Fit::Columns => write!(out, ",c={}", rect.width)?,
                    Fit::Rows => write!(out, ",r={}", rect.height)?,
                    Fit::Actual | Fit::Raster(..) => {}
                }
                if place.offset != (0, 0) {
                    write!(out, ",X={},Y={}", place.offset.0, place.offset.1)?;
                }
                if place.z != 0 {
                    write!(out, ",z={}", place.z)?;
                }
                write!(out, "\x1b\\")?;
            }
            self.active.insert(
                key,
                Upload {
                    id,
                    bytes,
                    decoded,
                    places,
                    reusable,
                    group,
                    used: self.clock,
                },
            );
        }
        let mut retained = Vec::new();
        for (key, upload) in old {
            if !resized
                && self.cell.is_some()
                && upload
                    .group
                    .as_ref()
                    .is_some_and(|group| active_groups.contains(group))
            {
                retained.push((key, upload));
            } else {
                let id = upload.id;
                if upload.reusable {
                    write!(out, "\x1b_Ga=d,d=i,i={id},q=2\x1b\\")?;
                    self.recent.push_back((key, id));
                } else {
                    write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
                }
            }
        }
        retained.sort_unstable_by_key(|a| std::cmp::Reverse(a.1.used));
        for (key, mut upload) in retained {
            if upload.bytes <= remaining && upload.decoded <= pixel_remaining {
                remaining -= upload.bytes;
                pixel_remaining -= upload.decoded;
                if !upload.places.is_empty() {
                    write!(out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", upload.id)?;
                    upload.places.clear();
                }
                self.active.insert(key, upload);
            } else {
                write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", upload.id)?;
            }
        }
        while self.recent.len() > RECENT_IMAGES
            && let Some((_, id)) = self.recent.pop_front()
        {
            write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
        }
        Ok(())
    }
}

fn transmit(out: &mut Vec<u8>, id: u32, image: &Graphic) -> io::Result<()> {
    let mut chunks = image.data.as_bytes().chunks(4096).peekable();
    let mut first = true;
    while let Some(chunk) = chunks.next() {
        write!(out, "\x1b_G")?;
        if first {
            let (width, height) = (image.width, image.height);
            match image.pixels {
                Pixels::Pending => return Err(io::Error::other("Unresolved preview")),
                Pixels::Png => write!(out, "a=t,t=d,f=100,")?,
                Pixels::Rgb => write!(out, "a=t,t=d,f=24,s={width},v={height},")?,
                Pixels::Rgba => write!(out, "a=t,t=d,f=32,s={width},v={height},")?,
            }
            write!(out, "i={id},")?;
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
    fn only_visible_missing_graphics_need_resolution_and_occurrences_keep_their_positions() {
        let row = PixelRow {
            cells: vec![[[0; 4]; 2]; 4].into(),
            graphic: Some(Arc::new(Graphic {
                key: "missing".into(),
                pixels: Pixels::Pending,
                ..Default::default()
            })),
            index: 0,
            count: 1,
            cell: (8, 16),
        };
        let draw = || {
            let mut strips = Vec::new();
            for y in [0, 2] {
                record(&mut strips, Rect::new(0, y, 4, 1), &row);
            }
            strips
        };
        let mut hidden = draw();
        resolve(&mut hidden, false, |pending| assert!(pending.is_empty()));
        assert!(hidden.is_empty());

        let mut first = draw();
        resolve(&mut first, true, |visible| {
            assert_eq!(visible.len(), 1);
            assert!(visible["missing"].pending);
            assert!(visible["missing"].resolved.is_none());
        });
        assert!(first.is_empty());

        let mut next = draw();
        resolve(&mut next, true, |visible| {
            visible.get_mut("missing").unwrap().resolved = Some(Arc::new(Graphic {
                key: "missing".into(),
                width: 32,
                height: 16,
                ..Default::default()
            }));
        });
        assert_eq!(next.len(), 2);
        assert!(Arc::ptr_eq(&next[0].image, &next[1].image));
        assert_eq!((next[0].area.y, next[1].area.y), (0, 2));
        assert_eq!(row.graphic.unwrap().pixels, Pixels::Pending);

        let mut cached = vec![
            Strip {
                image: Arc::new(Graphic {
                    key: "still".into(),
                    pixels: Pixels::Png,
                    ..Default::default()
                }),
                area: Rect::new(0, 0, 4, 1),
                layout: Layout::Inline {
                    first: 0,
                    total: 1,
                    cell: (8, 16),
                },
            },
            Strip {
                image: Arc::new(Graphic {
                    key: "gif:frame:2".into(),
                    group: Some("anim:gif".into()),
                    pixels: Pixels::Png,
                    ..Default::default()
                }),
                area: Rect::new(0, 1, 4, 1),
                layout: Layout::Inline {
                    first: 0,
                    total: 1,
                    cell: (8, 16),
                },
            },
        ];
        resolve(&mut cached, false, |visible| {
            assert_eq!(visible.len(), 2);
            assert!(!visible["still"].pending && !visible["still"].animated);
            assert!(!visible["gif"].pending && visible["gif"].animated);
        });
        assert_eq!(cached.len(), 2);
    }

    #[test]
    fn adjacent_previews_keep_independent_native_placements_after_scrolling() {
        let mut strips = Vec::new();
        let graphic = Arc::new(Graphic {
            width: 32,
            height: 64,
            ..Default::default()
        });
        for index in 1..4 {
            for x in [3, 10] {
                let pixels = PixelRow {
                    cells: vec![[[0; 4]; 2]; 4].into(),
                    graphic: Some(graphic.clone()),
                    index,
                    count: 4,
                    cell: (1, 2),
                };
                record(&mut strips, Rect::new(x, index - 1, 4, 1), &pixels);
            }
        }
        assert_eq!(strips.len(), 2);
        let mut grid = Buffer::empty(Rect::new(0, 0, 20, 10));
        grid[(3, 0)].set_symbol("▀");
        grid[(2, 0)].set_symbol("A");
        let images = layers(&strips, &mut grid, (8, 16));
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].source, [0, 16, 32, 48]);
        assert_eq!(images[0].destination, [24, 0, 32, 48]);
        assert_eq!(images[1].destination, [80, 0, 32, 48]);
        assert_eq!(grid[(3, 0)].symbol(), " ");
        assert_eq!(grid[(2, 0)].symbol(), "A");
        for (strip, x) in strips.iter().zip([3, 10]) {
            let placed = strip.place(Rect::new(0, 0, 20, 10), (8, 16)).unwrap();
            assert_eq!(placed.cells, Rect::new(x, 0, 4, 3));
            assert_eq!((placed.y, placed.height), (16, 48));
        }
    }

    #[test]
    fn scrolled_portrait_keeps_the_last_row_for_the_layout_client() {
        let strip = Strip {
            image: Arc::new(Graphic {
                width: 12,
                height: 100,
                ..Default::default()
            }),
            area: Rect::new(1, 0, 2, 1),
            layout: Layout::Inline {
                first: 9,
                total: 10,
                cell: (8, 16),
            },
        };
        let screen = Rect::new(0, 0, 20, 10);
        let last = strip.place(screen, (8, 16)).unwrap();
        assert_eq!(last.cells, strip.area);
        assert_eq!((last.y, last.height), (90, 10));
        assert!(strip.place(screen, (8, 20)).is_none());
    }

    #[test]
    fn covered_handles_cost_the_bytes_already_uploaded() {
        let area = Rect::new(0, 0, 4, 1);
        let row = |key: &str, data: &str| Strip {
            image: Arc::new(Graphic {
                key: key.into(),
                group: None,
                width: 1,
                height: 1,
                pixels: Pixels::Rgb,
                data: data.into(),
            }),
            area,
            layout: Layout::Inline {
                first: 0,
                total: 1,
                cell: (8, 16),
            },
        };
        let mut graphics = Graphics::new(Some((8, 16)));
        let mut buffer = Buffer::empty(area);
        let mut out = Vec::new();
        graphics
            .paint(&[row("image", "AAAA")], &[], &mut buffer, false, &mut out)
            .unwrap();
        graphics
            .paint(&[], &[row("image", "")], &mut buffer, false, &mut out)
            .unwrap();
        assert_eq!(graphics.active["image"].bytes, 4);
        assert_eq!(graphics.visible_images(), 0);
        graphics.active.get_mut("image").unwrap().bytes = UPLOAD_BUDGET;
        out.clear();
        graphics
            .paint(
                &[row("panel", "AQID")],
                &[row("image", "")],
                &mut buffer,
                false,
                &mut out,
            )
            .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("d=I,i=1,"));
        assert_eq!(graphics.visible_images(), 1);
        assert!(!graphics.active.contains_key("image"));
    }

    #[test]
    fn inline_images_survive_scrolling_offscreen_until_eviction_or_resize() {
        use ghostty_vt::kitty::graphics::{RustPngDecoder, set_png_decoder};
        set_png_decoder(Some(Box::new(RustPngDecoder::new()))).unwrap();
        let mut term = Terminal::new(TerminalOptions::default()).unwrap();
        term.resize(80, 24, 8, 16).unwrap();
        term.set_kitty_image_storage_limit(4 << 20).unwrap();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        let mut strip = Strip {
            image: Arc::new(Graphic {
                key:"sample".into(), group: None, width:1,height:2, pixels: Pixels::Png,
                data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==".into(),
            }),
            area: Rect::new(5,2,8,8), layout: Layout::Inline { first:0, total:8, cell: (1, 2) },
        };
        let mut graphics = Graphics::new(Some((8, 16)));
        let mut paint = |strips: &[Strip]| {
            let mut out = vec![];
            graphics
                .paint(strips, &[], &mut buffer, false, &mut out)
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
        {
            let snapshot = renderer.update(&term).unwrap();
            assert!(images.update(&snapshot).unwrap().next().is_none());
        }
        let back = paint(std::slice::from_ref(&strip));
        assert!(!String::from_utf8_lossy(&back).contains("a=t,"));
        term.vt_write(&back);
        {
            let snapshot = renderer.update(&term).unwrap();
            let mut iter = images.update(&snapshot).unwrap();
            assert_eq!(iter.next().unwrap().unwrap().image_id, 1);
        }
        for n in 2..=5 {
            strip.image = Arc::new(Graphic {
                key: n.to_string(),
                group: None,
                width: 1,
                height: 2,
                pixels: Pixels::Png,
                data: strip.image.data.clone(),
            });
            term.vt_write(&paint(std::slice::from_ref(&strip)));
        }
        term.vt_write(&paint(&[]));
        assert!(term.kitty_graphics().unwrap().image(1).is_none());
        assert!(term.kitty_graphics().unwrap().image(2).is_some());
        let mut reset = vec![];
        graphics
            .paint(&[], &[], &mut buffer, true, &mut reset)
            .unwrap();
        term.vt_write(&reset);
        assert!(term.kitty_graphics().unwrap().image(2).is_none());
    }

    #[test]
    fn centered_image_accounts_for_each_clients_cell_aspect() {
        let image = Arc::new(Graphic {
            key: "sample".into(),
            group: None,
            width: 400,
            height: 400,
            pixels: Pixels::Png,
            data: "".into(),
        });
        let bounds = Rect::new(3, 4, 101, 40);
        let mut thumbnail = Thumbnail::new(b"AAAAAA==", 1, 1).unwrap();
        thumbnail.size = (400, 400);
        let strip = Strip::viewport(
            image,
            Rect::new(13, 4, 80, 40),
            bounds,
            None,
            thumbnail.into(),
            Color::Blue,
        );
        for (cell, expected) in [
            ((8, 16), Rect::new(13, 4, 80, 40)),
            ((10, 16), Rect::new(21, 4, 64, 40)),
            ((8, 20), Rect::new(3, 4, 100, 40)),
            ((10, 24), Rect::new(5, 4, 96, 40)),
            ((20, 40), Rect::new(13, 4, 80, 40)),
            ((1, 2), Rect::new(13, 4, 80, 40)),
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
    fn fitted_preview_and_original_share_destinations_and_hit_rows() {
        let bounds = Rect::new(1, 1, 120, 40);
        let fallback = Rect::new(21, 1, 80, 40);
        let make = |width, height| {
            let graphic = Arc::new(Graphic {
                width,
                height,
                ..Default::default()
            });
            let mut thumbnail = Thumbnail::new(b"AAAAAA==", 1, 1).unwrap();
            thumbnail.size = (1600, 1601);
            Strip::viewport(
                graphic,
                fallback,
                bounds,
                None,
                thumbnail.into(),
                Color::Blue,
            )
        };
        let preview = make(80, 81);
        let original = make(1600, 1601);
        assert_eq!(preview.area, bounds);
        let mut buffer = Buffer::empty(bounds);
        buffer[(13, 1)].set_bg(Color::Red);
        placements(std::slice::from_ref(&preview), &mut buffer, (10, 24));
        assert_eq!(buffer[(13, 1)].bg, Color::Red);
        assert_eq!(buffer[(21, 1)].bg, Color::Blue);
        for (cell, screen, expected) in [
            ((1, 2), bounds, fallback),
            ((20, 40), bounds, fallback),
            ((10, 24), bounds, Rect::new(13, 1, 96, 40)),
            ((10, 24), Rect::new(0, 0, 61, 41), Rect::new(1, 8, 60, 25)),
        ] {
            for strip in [&preview, &original] {
                let p = strip.place(screen, cell).unwrap();
                assert_eq!(p.cells, expected);
                assert_eq!(
                    (p.x, p.y, p.width, p.height),
                    (0, 0, strip.image.width, strip.image.height)
                );
                if screen == bounds {
                    assert_eq!(strip.hit_area(cell), expected);
                }
            }
        }
    }

    #[test]
    fn native_viewport_draws_subcell_zoom_at_the_requested_pixel_size() {
        for (side, cell) in [(16, (20, 40)), (32, (10, 24))] {
            let mut term = Terminal::new(TerminalOptions::default()).unwrap();
            term.resize(80, 24, cell.0, cell.1).unwrap();
            term.set_kitty_image_storage_limit(4 << 20).unwrap();
            let cell = (cell.0 as u16, cell.1 as u16);
            let mut state = RenderState::new().unwrap();
            let mut images = ImageIterator::new().unwrap();
            let mut graphics = Graphics::new(Some(cell));
            let bounds = Rect::new(0, 0, 80, 24);
            let mut buffer = Buffer::empty(bounds);
            let rgba = STANDARD.encode(vec![255; (side * side * 4) as usize]);
            let samples = Arc::new(Thumbnail::new(rgba.as_bytes(), side, side).unwrap());
            let image = Arc::new(Graphic {
                key: "icon".into(),
                group: None,
                width: side,
                height: side,
                pixels: Pixels::Rgba,
                data: rgba.into(),
            });
            for zoom in [1.0, 0.75, 0.5, 0.25, 0.75, 1.0, 1.1, 1.5, 2.0] {
                let view = Viewport {
                    size: (side, side),
                    zoom,
                    center: (0.5, 0.5),
                    cell,
                };
                let strips = [Strip::viewport(
                    image.clone(),
                    bounds,
                    bounds,
                    Some(view),
                    samples.clone(),
                    Color::Blue,
                )];
                let pixels = (f64::from(side) * zoom).round() as u32;
                let mut bytes = vec![];
                graphics
                    .paint(&strips, &[], &mut buffer, false, &mut bytes)
                    .unwrap();
                assert_eq!(buffer[(39, 11)].bg, Color::Blue);
                term.vt_write(&bytes);
                let snapshot = state.update(&term).unwrap();
                let mut iter = images.update(&snapshot).unwrap();
                let p = iter.next().unwrap().unwrap();
                assert!(iter.next().is_none());
                assert_eq!((p.pixel_width, p.pixel_height), (pixels, pixels));
                let left = p.viewport_col as u32 * u32::from(cell.0) + p.cell_offset_x;
                let top = p.viewport_row as u32 * u32::from(cell.1) + p.cell_offset_y;
                assert_eq!(left, (80 * u32::from(cell.0) - pixels) / 2);
                assert_eq!(top, (24 * u32::from(cell.1) - pixels) / 2);
                bytes.clear();
                graphics
                    .paint(&strips, &[], &mut buffer, false, &mut bytes)
                    .unwrap();
                assert!(bytes.is_empty());
            }
        }
    }

    #[test]
    fn zooming_a_large_image_reuses_the_terminal_upload() {
        let bounds = Rect::new(0, 0, 80, 24);
        let mut buffer = Buffer::empty(bounds);
        let mut graphics = Graphics::new(Some((10, 24)));
        let image = Arc::new(Graphic {
            width: 1600,
            height: 960,
            key: "screen".into(),
            data: "A".repeat(8192).into(),
            ..Default::default()
        });
        let samples = Arc::new(Thumbnail::new(b"AAAAAA==", 1, 1).unwrap());
        for zoom in [0.5, 0.75, 1.0, 2.0, 0.25] {
            let view = Viewport {
                size: (1600, 960),
                zoom,
                center: (0.5, 0.5),
                cell: (10, 24),
            };
            let strips = [Strip::viewport(
                image.clone(),
                bounds,
                bounds,
                Some(view),
                samples.clone(),
                Color::Reset,
            )];
            let mut bytes = vec![];
            graphics
                .paint(&strips, &[], &mut buffer, false, &mut bytes)
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&bytes).contains("a=t,"),
                zoom == 0.5
            );
        }
    }

    #[test]
    fn a_viewport_crops_the_image_at_the_scale_of_each_client() {
        let graphic = |width, height| {
            Arc::new(Graphic {
                key: "sample".into(),
                group: None,
                width,
                height,
                pixels: Pixels::Png,
                data: "".into(),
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
            let thumbnail = Arc::new(Thumbnail::new(b"AAAAAA==", 1, 1).unwrap());
            let strip = Strip::viewport(
                image,
                bounds,
                bounds,
                Some(view(zoom)),
                thumbnail,
                Color::Reset,
            );
            strip.place(screen, cell).unwrap()
        };
        let all = Rect::new(0, 0, 102, 42);
        let expected = Placement {
            cells: bounds,
            x: 500,
            width: 1000,
            y: 100,
            height: 800,
            fit: Fit::Actual,
            offset: (0, 0),
            z: 0,
        };
        assert_eq!(place(graphic(2000, 1000), 1.0, all, (10, 20)), expected);
        let preview = place(graphic(1000, 500), 1.0, all, (10, 20));
        assert_eq!((preview.x, preview.width), (250, 500));
        assert_eq!((preview.y, preview.height), (50, 400));
        assert_eq!(preview.fit, Fit::Cells);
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
                group: None,
                width: 160,
                height: 100,
                pixels: Pixels::Png,
                data: "A".repeat(4100).into(),
            }),
            area: Rect::new(5, 0, 16, 3),
            layout: Layout::Inline {
                first: 2,
                total: 5,
                cell: (1, 2),
            },
        };
        let mut buffer = Buffer::empty(Rect::new(0, 0, 13, 2));
        let mut out = Vec::new();
        let strips = [strip];
        Graphics::default()
            .paint(&strips, &[], &mut buffer, false, &mut out)
            .unwrap();
        assert!(out.is_empty());
        Graphics::new(Some((8, 16)))
            .paint(&strips, &[], &mut buffer, false, &mut out)
            .unwrap();
        let data = String::from_utf8(out).unwrap();
        assert!(data.contains(&format!(
            "m=1;{}\x1b\\\x1b_Gq=2,m=0;AAAA\x1b\\",
            "A".repeat(4096)
        )));
        assert!(data.contains("y=40,w=80,h=40,c=8,r=2"));
    }

    #[test]
    fn grouped_animation_frames_stay_uploaded_while_active_and_free_when_hidden() {
        let mut term = Terminal::new(TerminalOptions::default()).unwrap();
        term.resize(80, 24, 8, 16).unwrap();
        term.set_kitty_image_storage_limit(4 << 20).unwrap();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        let group: Arc<str> = "anim:demo".into();
        let frame = |index: usize, pixel: [u8; 4]| Strip {
            image: Arc::new(Graphic {
                key: format!("demo:f{index}"),
                group: Some(Arc::clone(&group)),
                width: 1,
                height: 1,
                pixels: Pixels::Rgba,
                data: STANDARD.encode(pixel).into(),
            }),
            area: Rect::new(2, 2, 4, 2),
            layout: Layout::Inline {
                first: 0,
                total: 2,
                cell: (8, 16),
            },
        };
        let frames = [
            frame(0, [255, 0, 0, 255]),
            frame(1, [0, 255, 0, 255]),
            frame(2, [0, 0, 255, 255]),
        ];
        let mut graphics = Graphics::new(Some((8, 16)));
        let mut state = RenderState::new().unwrap();
        let mut images = ImageIterator::new().unwrap();

        for (i, strip) in frames.iter().enumerate() {
            let mut out = Vec::new();
            graphics
                .paint(
                    std::slice::from_ref(strip),
                    &[],
                    &mut buffer,
                    false,
                    &mut out,
                )
                .unwrap();
            let text = String::from_utf8(out.clone()).unwrap();
            assert!(text.contains("a=t,"), "first pass frame {i} should upload");
            term.vt_write(&out);
            assert_eq!(graphics.visible_images(), 1);
            let snapshot = state.update(&term).unwrap();
            let mut iter = images.update(&snapshot).unwrap();
            let p = iter.next().unwrap().unwrap();
            assert_eq!(p.image_id, (i + 1) as u32);
            assert!(iter.next().is_none());
        }
        for id in 1..=3 {
            assert!(term.kitty_graphics().unwrap().image(id).is_some());
        }

        for (i, strip) in frames.iter().enumerate() {
            let mut out = Vec::new();
            graphics
                .paint(
                    std::slice::from_ref(strip),
                    &[],
                    &mut buffer,
                    false,
                    &mut out,
                )
                .unwrap();
            let text = String::from_utf8(out.clone()).unwrap();
            assert!(
                !text.contains("a=t,"),
                "second pass frame {i} should reuse upload"
            );
            assert!(text.contains(&format!("a=p,i={},", i + 1)));
            term.vt_write(&out);
            assert_eq!(graphics.visible_images(), 1);
        }

        let mut covered_out = Vec::new();
        graphics
            .paint(
                &[],
                std::slice::from_ref(&frames[2]),
                &mut buffer,
                false,
                &mut covered_out,
            )
            .unwrap();
        term.vt_write(&covered_out);
        assert_eq!(graphics.visible_images(), 0);
        for id in 1..=3 {
            assert!(term.kitty_graphics().unwrap().image(id).is_some());
        }

        let mut hide_out = Vec::new();
        graphics
            .paint(&[], &[], &mut buffer, false, &mut hide_out)
            .unwrap();
        term.vt_write(&hide_out);
        for id in 1..=3 {
            assert!(term.kitty_graphics().unwrap().image(id).is_none());
        }
    }

    #[test]
    fn retained_animation_uploads_stay_within_decoded_pixel_budget() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 24));
        let group: Arc<str> = "anim:huge".into();
        let frame = |index: usize| Strip {
            image: Arc::new(Graphic {
                key: format!("huge:f{index}"),
                group: Some(Arc::clone(&group)),
                width: 2048,
                height: 2048,
                pixels: Pixels::Png,
                data: "AAAA".into(),
            }),
            area: Rect::new(0, 0, 4, 2),
            layout: Layout::Inline {
                first: 0,
                total: 2,
                cell: (8, 16),
            },
        };
        let mut graphics = Graphics::new(Some((8, 16)));
        for i in 0..6 {
            let mut out = Vec::new();
            graphics
                .paint(
                    std::slice::from_ref(&frame(i)),
                    &[],
                    &mut buffer,
                    false,
                    &mut out,
                )
                .unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.contains("a=t,"), "frame {i} should upload");
            if i >= 4 {
                assert!(
                    text.contains(&format!("a=d,d=I,i={},", i - 3)),
                    "frame {} should be evicted past decoded pixel budget",
                    i - 4
                );
            }
            assert!(graphics.active.len() <= 4);
        }
        assert!(!graphics.active.contains_key("huge:f0"));
        assert!(!graphics.active.contains_key("huge:f1"));
        assert!(graphics.active.contains_key("huge:f5"));

        let mut replay = Vec::new();
        graphics
            .paint(
                std::slice::from_ref(&frame(0)),
                &[],
                &mut buffer,
                false,
                &mut replay,
            )
            .unwrap();
        let text = String::from_utf8(replay).unwrap();
        assert!(
            text.contains("a=t,"),
            "evicted frame 0 must retransmit on next loop"
        );
    }
}
