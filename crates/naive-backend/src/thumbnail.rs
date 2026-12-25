//! Decode near the provider, so a remote client never needs access to its files.
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs::File,
    hash::{BuildHasher, RandomState},
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, LazyLock, Mutex},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageReader, Limits};
use mlua::{Lua, Result, Table, UserData, UserDataMethods, Value};
use std::sync::mpsc;

const MAX_BYTES: u64 = 16 << 20;
// Encoded originals must fit in one frame of a client, next to other images.
const MAX_ORIGINAL: usize = 24 << 20;

fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    reader.decode().ok()
}

pub(super) fn thumbnail(lua: &Lua, source: Table) -> Result<Option<Table>> {
    let bytes = if let Some(path) = source.get::<Option<String>>("path")? {
        if let Some(root) = source.get::<Option<String>>("root")? {
            let Ok(root) = Path::new(&root).canonicalize() else {
                return Ok(None);
            };
            let Ok(path) = root.join(path).canonicalize() else {
                return Ok(None);
            };
            if !path.starts_with(root) {
                return Ok(None);
            }
            read(&path)
        } else {
            read(Path::new(&path))
        }
    } else if let Some(data) = source.get::<Option<mlua::LuaString>>("bytes")? {
        let bytes = data.as_bytes();
        (bytes.len() <= MAX_BYTES as usize).then(|| bytes.to_vec())
    } else if let Some(data) = source.get::<Option<mlua::LuaString>>("base64")?
        && data.as_bytes().len() <= (MAX_BYTES as usize).div_ceil(3) * 4
    {
        STANDARD.decode(data.as_bytes()).ok()
    } else {
        None
    };
    let Some(bytes) = bytes else { return Ok(None) };
    preview(&bytes)
        .map(|image| preview_table(lua, &image))
        .transpose()
}

// One bounded queue per workspace. Reuse the same cache for provider
// thumbnails and bytes from Lua, and keep the Lua VM on its owning thread.
type Job = Box<dyn FnOnce() + Send>;

/// Return a function that reports whether the work is done and its result.
fn enqueue<T: Send + 'static>(
    lua: &Lua,
    work: impl FnOnce() -> Option<T> + Send + 'static,
    finish: impl Fn(&Lua, T) -> Result<Table> + 'static,
) -> Result<mlua::Function> {
    if lua.app_data_ref::<mpsc::SyncSender<Job>>().is_none() {
        let (send, jobs) = mpsc::sync_channel::<Job>(4);
        std::thread::Builder::new()
            .name("image-decoder".into())
            .spawn(move || jobs.into_iter().for_each(|job| job()))
            .map_err(mlua::Error::external)?;
        lua.set_app_data(send);
    }
    let (tx, rx) = mpsc::channel();
    let queue = lua.app_data_ref::<mpsc::SyncSender<Job>>().unwrap();
    let job = Box::new(move || {
        let _ = tx.send(work());
    });
    if queue.try_send(job).is_err() {
        return lua.create_function(|_, ()| Ok(true));
    }
    lua.create_function(move |lua, ()| match rx.try_recv() {
        Ok(Some(value)) => Ok((true, Some(finish(lua, value)?))),
        Err(mpsc::TryRecvError::Empty) => Ok((false, None)),
        _ => Ok((true, None)),
    })
}

pub fn decode_image(lua: &Lua, bytes: mlua::LuaString) -> Result<mlua::Function> {
    if bytes.as_bytes().len() > MAX_BYTES as usize {
        return lua.create_function(|_, ()| Ok(true));
    }
    let bytes = bytes.as_bytes().to_vec();
    enqueue(
        lua,
        move || preview(&bytes),
        |lua, entry| preview_table(lua, &entry),
    )
}

/// Decode the source of a thumbnail again without the size limit of previews.
/// The result owns its pixels, so they never displace previews from the cache.
pub fn original_image(lua: &Lua, thumbnail: Table) -> Result<mlua::Function> {
    let Value::String(key) = thumbnail.get("graphic")? else {
        return lua.create_function(|_, ()| Ok(true));
    };
    let key = key.to_string_lossy();
    enqueue(
        lua,
        move || original(&key),
        move |lua, image| {
            let result = lua.create_table()?;
            for name in ["width", "height", "columns", "rows", "rgba"] {
                result.set(name, thumbnail.get::<Value>(name)?)?;
            }
            result.set("graphic", OriginalImage(RefCell::new(Some(image))))?;
            Ok(result)
        },
    )
}

/// Pixels held by Lua until it releases them or drops the handle.
pub struct OriginalImage(RefCell<Option<(String, Graphic)>>);

impl OriginalImage {
    pub fn get(&self) -> Option<(String, Graphic)> {
        self.0.borrow().clone()
    }
}

impl UserData for OriginalImage {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("release", |_, image, ()| {
            image.0.take();
            Ok(())
        });
    }
}

fn original(key: &str) -> Option<(String, Graphic)> {
    let source = SOURCES.lock().ok().and_then(|sources| {
        let (_, bytes) = sources.iter().find(|(other, _)| other == key)?;
        Some(bytes.clone())
    });
    let Some(source) = source else {
        // A small image was never scaled down, so its preview is complete.
        let cache = CACHE.lock().ok()?;
        let entry = cache.iter().find(|entry| entry.key == key)?;
        let image = entry.graphic.clone()?;
        return (entry.original == (image.width, image.height)).then(|| (key.into(), image));
    };
    Some((
        format!("{key}:original"),
        bounded(decode(&source)?, MAX_ORIGINAL)?,
    ))
}

/// Keep every pixel unless the encoded image is too large to send.
fn bounded(mut image: DynamicImage, limit: usize) -> Option<Graphic> {
    for _ in 0..4 {
        let graphic = encode(&image)?;
        if graphic.png.len() <= limit {
            return Some(graphic);
        }
        let scale = (limit as f64 / graphic.png.len() as f64).sqrt() * 0.95;
        let scaled = |n: u32| ((f64::from(n) * scale) as u32).max(1);
        image = downsample(&image, scaled(image.width()), scaled(image.height()))?;
    }
    None
}

/// Keep the compressed file of each image whose preview lost detail.
fn remember(key: &str, bytes: &[u8]) {
    let Ok(mut sources) = SOURCES.lock() else {
        return;
    };
    let index = sources.iter().position(|(other, _)| other == key);
    let source = index
        .and_then(|index| sources.remove(index))
        .unwrap_or_else(|| (key.into(), bytes.into()));
    sources.push_back(source);
    let mut size = sources.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
    while size > 64 << 20 {
        size -= sources.pop_front().unwrap().1.len();
    }
}

fn preview(bytes: &[u8]) -> Option<Arc<Entry>> {
    if bytes.len() > MAX_BYTES as usize {
        return None;
    }
    let key = format!("{:016x}", HASH.hash_one(bytes));
    let cached = CACHE.lock().ok().and_then(|mut cache| {
        let index = cache.iter().position(|entry| entry.key == key)?;
        let entry = cache.remove(index)?;
        cache.push_back(entry.clone());
        Some(entry)
    });
    let entry = match cached {
        Some(entry) => entry,
        None => {
            let image = decode(bytes)?;
            let (small, graphic) = previews(&image);
            let entry = Arc::new(Entry {
                key,
                original: (image.width(), image.height()),
                size: small.dimensions(),
                rgba: STANDARD.encode(small.as_raw()),
                graphic,
            });
            if let Ok(mut cache) = CACHE.lock() {
                cache.push_back(entry.clone());
                let mut size = cache.iter().map(|entry| entry.bytes()).sum::<usize>();
                while size > 32 << 20 || cache.len() > 128 {
                    size -= cache.pop_front().unwrap().bytes();
                }
            }
            entry
        }
    };
    let complete = |g: &Graphic| (g.width, g.height) == entry.original;
    if !entry.graphic.as_ref().is_some_and(complete) {
        remember(&entry.key, bytes);
    }
    Some(entry)
}

fn preview_table(lua: &Lua, entry: &Entry) -> Result<Table> {
    let result = lua.create_table()?;
    if entry.graphic.is_some() {
        result.set("graphic", entry.key.as_str())?;
    }
    result.set("width", entry.original.0)?;
    result.set("height", entry.original.1)?;
    result.set("columns", entry.size.0)?;
    result.set("rows", entry.size.1)?;
    result.set("rgba", entry.rgba.as_str())?;
    Ok(result)
}

// Keep display bytes out of item metadata and the per-frame Lua bridge. The
// compact RGBA rendition remains usable after this process-local cache evicts.
struct Entry {
    key: String,
    original: (u32, u32),
    size: (u32, u32),
    rgba: String,
    graphic: Option<Graphic>,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.rgba.len() + self.graphic.as_ref().map_or(0, |g| g.png.len())
    }
}

#[derive(Clone)]
pub struct Graphic {
    pub width: u32,
    pub height: u32,
    pub png: Arc<str>,
}

static CACHE: Mutex<VecDeque<Arc<Entry>>> = Mutex::new(VecDeque::new());
static SOURCES: Mutex<VecDeque<(String, Arc<[u8]>)>> = Mutex::new(VecDeque::new());
static HASH: LazyLock<RandomState> = LazyLock::new(RandomState::new);

pub fn graphic(key: &str) -> Option<Graphic> {
    let cache = CACHE.lock().ok()?;
    cache.iter().find(|entry| entry.key == key)?.graphic.clone()
}

// Filter before sampling so fine lines don't disappear at fractional scales.
// Keep the decoded pixel format until after scaling, especially for grayscale.
fn downsample(image: &DynamicImage, width: u32, height: u32) -> Option<DynamicImage> {
    let scale = (width as f64 / image.width() as f64).min(height as f64 / image.height() as f64);
    if scale >= 1.0 {
        return None;
    }
    let scaled = |n: u32| ((n as f64 * scale).round() as u32).max(1);
    let mut output =
        DynamicImage::new(scaled(image.width()), scaled(image.height()), image.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    if Resizer::new().resize(image, &mut output, &options).is_err() {
        return Some(image.thumbnail(width, height));
    }
    Some(output)
}

fn previews(image: &DynamicImage) -> (image::RgbaImage, Option<Graphic>) {
    // Read a large source only once. Both renditions stay in the worker cache.
    let scaled = downsample(image, 1440, 1080);
    let image = scaled.as_ref().unwrap_or(image);
    let small =
        downsample(image, 128, 80).map_or_else(|| image.to_rgba8(), DynamicImage::into_rgba8);
    (small, encode(image))
}

fn encode(image: &DynamicImage) -> Option<Graphic> {
    let rgba;
    let image = match image {
        DynamicImage::ImageRgba8(_) | DynamicImage::ImageRgb8(_) => image,
        _ => {
            rgba = DynamicImage::ImageRgba8(image.to_rgba8());
            &rgba
        }
    };
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    image::ImageEncoder::write_image(
        encoder,
        image.as_bytes(),
        image.width(),
        image.height(),
        image.color().into(),
    )
    .ok()?;
    Some(Graphic {
        width: image.width(),
        height: image.height(),
        png: STANDARD.encode(png).into(),
    })
}

pub(super) fn markdown_links(lua: &Lua, text: mlua::LuaString) -> Result<Table> {
    use pulldown_cmark::{Event, Parser, Tag};
    let links = lua.create_table()?;
    let text = text.to_str()?;
    for (event, range) in Parser::new(&text).into_offset_iter() {
        if let Event::Start(tag @ (Tag::Link { .. } | Tag::Image { .. })) = event {
            let link = lua.create_table()?;
            link.set("image", matches!(tag, Tag::Image { .. }))?;
            if let Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } = tag {
                link.set("url", dest_url.as_ref())?;
            }
            link.set("offset", range.end)?;
            links.raw_push(link)?;
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn downsampling_keeps_hidden_colors_out_of_transparent_edges() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(4, 2, |x, _| {
            if x % 2 == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 0])
            }
        }));
        let pixels = downsample(&source, 2, 2).unwrap().into_rgba8();
        assert_eq!(pixels.dimensions(), (2, 1));
        for Rgba([red, _, blue, alpha]) in pixels.pixels() {
            assert!(*red >= 254 && *blue == 0 && (1..255).contains(alpha));
        }
    }

    #[test]
    fn the_original_keeps_the_pixels_that_the_preview_lost() {
        let png = |width, height| {
            // Noise does not compress, like a photo.
            let mut seed = 1u32;
            let image = DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |_, _| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
            }));
            (
                STANDARD.decode(&*encode(&image).unwrap().png).unwrap(),
                image,
            )
        };
        let (large, pixels) = png(1600, 20);
        let entry = preview(&large).unwrap();
        assert_eq!(entry.graphic.as_ref().unwrap().width, 1440);
        let (key, image) = original(&entry.key).unwrap();
        assert_ne!(key, entry.key);
        assert_eq!((image.width, image.height), (1600, 20));
        let bytes = STANDARD.decode(&*image.png).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!(decoded.as_bytes(), pixels.as_bytes());

        // A complete preview already has them. Terminals keep the same copy.
        let (small, _) = png(30, 20);
        let entry = preview(&small).unwrap();
        let (key, image) = original(&entry.key).unwrap();
        assert_eq!((key, image.width), (entry.key.clone(), 30));
        assert!(original("missing").is_none());

        let limit = 40_000;
        let image = bounded(pixels, limit).unwrap();
        assert!(image.png.len() <= limit && image.width < 1600);
    }

    #[test]
    fn native_png_is_bounded_and_never_upscaled() {
        for (w, h, expected) in [(3, 2, (3, 2)), (2880, 4, (1440, 2)), (1, 2200, (1, 1080))] {
            let (small, graphic) = previews(&DynamicImage::new_rgb8(w, h));
            assert!(small.width() <= 128 && small.height() <= 80);
            let graphic = graphic.unwrap();
            let bytes = STANDARD.decode(&*graphic.png).unwrap();
            let pixels = image::load_from_memory(&bytes).unwrap();
            assert_eq!((graphic.width, graphic.height), expected);
            assert_eq!((pixels.width(), pixels.height()), expected);
        }
    }
}
