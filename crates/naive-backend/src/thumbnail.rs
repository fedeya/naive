//! Decode near the provider, so a remote client never needs access to its files.
use std::{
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
use mlua::{Lua, Result, Table};
use std::sync::mpsc;

const MAX_BYTES: u64 = 16 << 20;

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
type Job = (Vec<u8>, mpsc::Sender<Option<Arc<Entry>>>);

pub fn decode_image(lua: &Lua, bytes: mlua::LuaString) -> Result<mlua::Function> {
    if bytes.as_bytes().len() > MAX_BYTES as usize {
        return lua.create_function(|_, ()| Ok(true));
    }
    if lua.app_data_ref::<mpsc::SyncSender<Job>>().is_none() {
        let (send, jobs) = mpsc::sync_channel::<Job>(4);
        std::thread::Builder::new()
            .name("image-decoder".into())
            .spawn(move || {
                for (data, reply) in jobs {
                    let _ = reply.send(preview(&data));
                }
            })
            .map_err(mlua::Error::external)?;
        lua.set_app_data(send);
    }
    let (tx, rx) = mpsc::channel();
    let queue = lua.app_data_ref::<mpsc::SyncSender<Job>>().unwrap();
    if queue.try_send((bytes.as_bytes().to_vec(), tx)).is_err() {
        return lua.create_function(|_, ()| Ok(true));
    }
    lua.create_function(move |lua, ()| match rx.try_recv() {
        Ok(Some(entry)) => Ok((true, Some(preview_table(lua, &entry)?))),
        Err(mpsc::TryRecvError::Empty) => Ok((false, None)),
        _ => Ok((true, None)),
    })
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
