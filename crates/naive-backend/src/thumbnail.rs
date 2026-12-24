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
use image::{ImageReader, Limits};
use mlua::{Lua, Result, Table};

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
    } else if let Some(data) = source.get::<Option<mlua::LuaString>>("base64")?
        && data.as_bytes().len() <= (MAX_BYTES as usize).div_ceil(3) * 4
    {
        STANDARD.decode(data.as_bytes()).ok()
    } else {
        None
    };
    let Some(bytes) = bytes else { return Ok(None) };
    let key = format!("{:016x}", HASH.hash_one(&bytes));
    cached_thumbnail(lua, key, || Some(bytes))
}

pub(super) fn filter_thumbnail(
    lua: &Lua,
    (path, argv): (String, Vec<String>),
) -> Result<Option<Table>> {
    let path = Path::new(&path);
    let Ok(meta) = path.metadata() else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Ok(None);
    }
    // Reopening history should not launch converters again for unchanged files.
    let key = format!(
        "{:016x}",
        HASH.hash_one((path, meta.len(), meta.modified().ok(), &argv))
    );
    cached_thumbnail(lua, key, || {
        crate::process::filter(File::open(path).ok()?, argv, MAX_BYTES)
    })
}

fn cached_thumbnail(
    lua: &Lua,
    key: String,
    load: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Option<Table>> {
    let cached = CACHE.lock().ok().and_then(|mut cache| {
        let index = cache.iter().position(|entry| entry.key == key)?;
        let entry = cache.remove(index)?;
        cache.push_back(entry.clone());
        Some(entry)
    });
    let entry = match cached {
        Some(entry) => entry,
        None => {
            let Some(image) = load().and_then(|bytes| decode(&bytes)) else {
                return Ok(None);
            };
            let small = image
                .thumbnail(image.width().min(128), image.height().min(80))
                .into_rgba8();
            let entry = Arc::new(Entry {
                key,
                original: (image.width(), image.height()),
                size: small.dimensions(),
                rgba: STANDARD.encode(small.as_raw()),
                graphic: encode(&image),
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
    let result = lua.create_table()?;
    if entry.graphic.is_some() {
        result.set("graphic", entry.key.as_str())?;
    }
    result.set("width", entry.original.0)?;
    result.set("height", entry.original.1)?;
    result.set("columns", entry.size.0)?;
    result.set("rows", entry.size.1)?;
    result.set("rgba", entry.rgba.as_str())?;
    Ok(Some(result))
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

fn encode(image: &image::DynamicImage) -> Option<Graphic> {
    let scaled;
    let image = if image.width() > 1440 || image.height() > 1080 {
        scaled = image.thumbnail(1440, 1080);
        &scaled
    } else {
        image
    };
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    image::ImageEncoder::write_image(
        encoder,
        &image.to_rgba8(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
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
