//! Decode near the provider, so a remote client never needs access to its files.
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{BufReader, Cursor, Read},
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageReader, Limits};
use mlua::{Lua, Result, Table, UserData, UserDataMethods, Value};
use tokio::sync::{mpsc, oneshot};

const GRAPHIC_SIZE: (u32, u32) = (1440, 1080);
const ANIMATION_SIZE: (u32, u32) = (960, 720);
const SAMPLE_SIZE: (u32, u32) = (128, 80);
const CACHE_BYTES: usize = 32 << 20;
const MAX_SIDE: u32 = 8192;
const MAX_BYTES: u64 = 16 << 20;
const MAX_ORIGINAL: usize = 24 << 20;
const MAX_ANIMATION_FRAMES: usize = 240;
const MAX_ANIMATION_BYTES: usize = 16 << 20;

fn open(path: &Path) -> Option<File> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    File::open(path).ok()
}

fn read(file: &File) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

const MAX_SVG_PIXELS: f64 = 16_000_000.0;

fn fonts() -> &'static resvg::usvg::FontdbResolver {
    static FONTS: OnceLock<resvg::usvg::FontdbResolver> = OnceLock::new();
    FONTS.get_or_init(|| {
        resvg::usvg::FontdbResolver::new(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            let fallback = db
                .faces()
                .next()
                .and_then(|face| face.families.first())
                .map(|(name, _)| name.clone());
            if let Some(fallback) = fallback {
                let missing = |db: &resvg::usvg::fontdb::Database, family| {
                    db.query(&resvg::usvg::fontdb::Query {
                        families: &[family],
                        ..Default::default()
                    })
                    .is_none()
                };
                if missing(&db, resvg::usvg::fontdb::Family::SansSerif) {
                    db.set_sans_serif_family(fallback.clone());
                }
                if missing(&db, resvg::usvg::fontdb::Family::Serif) {
                    db.set_serif_family(fallback.clone());
                }
                if missing(&db, resvg::usvg::fontdb::Family::Monospace) {
                    db.set_monospace_family(fallback);
                }
            }
            db
        })
    })
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let mut slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    slice = &slice[..slice.len().min(4096)];
    while let Some(i) = slice.iter().position(|b| !b.is_ascii_whitespace()) {
        slice = &slice[i..];
        if let Some(rest) = slice.strip_prefix(b"<?") {
            let Some(end) = rest.windows(2).position(|w| w == b"?>") else {
                return false;
            };
            slice = &rest[end + 2..];
        } else if let Some(rest) = slice.strip_prefix(b"<!--") {
            let Some(end) = rest.windows(3).position(|w| w == b"-->") else {
                return false;
            };
            slice = &rest[end + 3..];
        } else if slice.len() >= 9 && slice[..9].eq_ignore_ascii_case(b"<!doctype") {
            let Some(end) = slice.iter().position(|&b| b == b'>') else {
                return false;
            };
            slice = &slice[end + 1..];
        } else {
            return slice.len() >= 4
                && slice[..4].eq_ignore_ascii_case(b"<svg")
                && slice
                    .get(4)
                    .is_some_and(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/');
        }
    }
    false
}

fn decode_svg(bytes: &[u8]) -> Option<DynamicImage> {
    let options = resvg::usvg::Options {
        resources_dir: None,
        font_family: "sans-serif".to_owned(),
        ..Default::default()
    };
    let mut resolvers = resvg::usvg::Resolvers {
        font: fonts(),
        ..Default::default()
    };
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = resvg::usvg::Tree::from_data(bytes, &options, &resolvers).ok()?;
    let size = tree.size();
    let (w, h) = (f64::from(size.width()), f64::from(size.height()));
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut scale = (f64::from(MAX_SIDE) / w)
        .min(f64::from(MAX_SIDE) / h)
        .min(2.0);
    let area = (w * scale) * (h * scale);
    if area > MAX_SVG_PIXELS {
        scale *= (MAX_SVG_PIXELS / area).sqrt();
    }
    let pw = (w * scale).round().clamp(1.0, f64::from(MAX_SIDE)) as u32;
    let ph = (h * scale).round().clamp(1.0, f64::from(MAX_SIDE)) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        pw as f32 / size.width(),
        ph as f32 / size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut rgba = Vec::with_capacity((pw as usize) * (ph as usize) * 4);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        rgba.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    Some(DynamicImage::ImageRgba8(image::RgbaImage::from_raw(
        pw, ph, rgba,
    )?))
}

struct GifInfo {
    frames: usize,
    loops: u32,
}

fn skip_gif_subblocks(bytes: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let len = usize::from(*bytes.get(pos)?);
        pos += 1;
        if len == 0 {
            return Some(pos);
        }
        pos = pos.checked_add(len)?;
        if pos > bytes.len() {
            return None;
        }
    }
}

fn scan_gif(bytes: &[u8]) -> Option<GifInfo> {
    if bytes.len() < 13 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let mut pos = 13usize;
    let packed = bytes[10];
    if packed & 0x80 != 0 {
        let table = 3usize << ((packed & 0x07) + 1);
        pos = pos.checked_add(table)?;
        if pos > bytes.len() {
            return None;
        }
    }
    let mut frames = 0usize;
    let mut loops = 1u32;
    while let Some(&marker) = bytes.get(pos) {
        pos += 1;
        match marker {
            0x3B => break,
            0x2C => {
                let descriptor_end = pos.checked_add(9)?;
                let lct = *bytes.get(pos + 8)?;
                pos = descriptor_end;
                if lct & 0x80 != 0 {
                    let table = 3usize << ((lct & 0x07) + 1);
                    pos = pos.checked_add(table)?;
                }
                pos = pos.checked_add(1)?;
                pos = skip_gif_subblocks(bytes, pos)?;
                frames += 1;
            }
            0x21 => {
                let label = *bytes.get(pos)?;
                pos += 1;
                if label == 0xFF
                    && bytes.get(pos) == Some(&11)
                    && let Some(app) = bytes.get(pos + 1..pos + 12)
                    && (app == b"NETSCAPE2.0" || app == b"ANIMEXTS1.0")
                {
                    pos += 12;
                    if let Some(&sub_len) = bytes.get(pos)
                        && sub_len >= 3
                        && let Some(sub) = bytes.get(pos + 1..pos + 1 + usize::from(sub_len))
                        && sub[0] == 1
                    {
                        let repeat = u16::from_le_bytes([sub[1], sub[2]]);
                        loops = if repeat == 0 {
                            0
                        } else {
                            u32::from(repeat) + 1
                        };
                    }
                    pos = skip_gif_subblocks(bytes, pos)?;
                } else {
                    pos = skip_gif_subblocks(bytes, pos)?;
                }
            }
            _ => break,
        }
    }
    (frames > 0).then_some(GifInfo { frames, loops })
}

fn is_animated_gif(bytes: &[u8]) -> bool {
    scan_gif(bytes).is_some_and(|info| info.frames > 1)
}

fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    if looks_like_svg(bytes) {
        return decode_svg(bytes);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    reader.decode().ok()
}

fn file_key(file: &File) -> Option<String> {
    let meta = file.metadata().ok()?;
    let mut hash = blake3::Hasher::new();
    hash.update(&meta.dev().to_le_bytes());
    hash.update(&meta.ino().to_le_bytes());
    hash.update(&meta.len().to_le_bytes());
    for time in [
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ] {
        hash.update(&time.to_le_bytes());
    }
    Some(hash.finalize().to_hex().to_string())
}

fn placeholder(lua: &Lua, path: &Path, file: File, color: [u8; 4]) -> Result<Option<Table>> {
    let Some(key) = file_key(&file) else {
        return Ok(None);
    };
    let Ok(size) = imagesize::reader_size(BufReader::new(file)) else {
        return Ok(None);
    };
    let valid = 1..=MAX_SIDE as usize;
    if !valid.contains(&size.width) || !valid.contains(&size.height) {
        return Ok(None);
    }
    let (w, h) = (size.width as u32, size.height as u32);
    let (w1, h1) = scaled_size(w, h, GRAPHIC_SIZE);
    let (columns, rows) = scaled_size(w1, h1, SAMPLE_SIZE);
    let source = lua.create_table()?;
    source.set("path", path)?;
    source.set("key", key)?;
    let result = lua.create_table()?;
    result.set("source", source)?;
    result.set("width", w)?;
    result.set("height", h)?;
    result.set("columns", columns)?;
    result.set("rows", rows)?;
    result.set(
        "rgba",
        STANDARD.encode(color.repeat((columns * rows) as usize)),
    )?;
    Ok(Some(result))
}

pub(super) fn thumbnail(lua: &Lua, source: Table) -> Result<Option<Table>> {
    let bytes = if let Some(path) = source.get::<Option<String>>("path")? {
        let path = if let Some(root) = source.get::<Option<String>>("root")? {
            let Ok(root) = Path::new(&root).canonicalize() else {
                return Ok(None);
            };
            let Ok(path) = root.join(path).canonicalize() else {
                return Ok(None);
            };
            if !path.starts_with(root) {
                return Ok(None);
            }
            path
        } else {
            path.into()
        };
        let Some(file) = open(&path) else {
            return Ok(None);
        };
        if let Some(color) = source.get::<Option<[u8; 4]>>("placeholder")? {
            return placeholder(lua, &path, file, color);
        }
        read(&file)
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

type Job = Box<dyn FnOnce() + Send>;

/// Poll for admission and completion from the same suspendable Lua action.
/// Build the worker closure only after reserving space, so waiting for a slot
/// never copies a Lua byte string or creates a second queue of jobs.
fn enqueue<I: Send + 'static, T: Send + 'static>(
    lua: &Lua,
    prepare: impl FnOnce() -> I + 'static,
    work: fn(I) -> Option<T>,
    finish: impl Fn(&Lua, T) -> Result<Table> + 'static,
) -> Result<mlua::Function> {
    if lua.app_data_ref::<mpsc::Sender<Job>>().is_none() {
        let (send, mut jobs) = mpsc::channel::<Job>(4);
        std::thread::Builder::new()
            .name("image-decoder".into())
            .spawn(move || {
                while let Some(job) = jobs.blocking_recv() {
                    job();
                }
            })
            .map_err(mlua::Error::external)?;
        lua.set_app_data(send);
    }
    let mut prepare = Some(prepare);
    let mut result = None;
    lua.create_function_mut(move |lua, cancel: bool| {
        if cancel {
            prepare.take();
            result.take();
            return Ok((true, None));
        }
        if prepare.is_some() {
            let queue = lua.app_data_ref::<mpsc::Sender<Job>>().unwrap();
            let slot = match queue.try_reserve() {
                Ok(slot) => slot,
                Err(mpsc::error::TrySendError::Full(_)) => return Ok((false, None)),
                Err(mpsc::error::TrySendError::Closed(_)) => return Ok((true, None)),
            };
            let input = prepare.take().unwrap()();
            let (tx, rx) = oneshot::channel();
            slot.send(Box::new(move || {
                if !tx.is_closed() {
                    let _ = tx.send(work(input));
                }
            }));
            result = Some(rx);
            return Ok((false, None));
        }
        let Some(rx) = &mut result else {
            return Ok((true, None));
        };
        match rx.try_recv() {
            Ok(Some(value)) => Ok((true, Some(finish(lua, value)?))),
            Err(oneshot::error::TryRecvError::Empty) => Ok((false, None)),
            _ => Ok((true, None)),
        }
    })
}

pub fn decode_image(lua: &Lua, source: Value) -> Result<mlua::Function> {
    if let Value::Table(source) = source {
        if let Value::String(graphic) = source.get("graphic")? {
            let key = graphic.to_string_lossy();
            return enqueue(
                lua,
                move || key,
                |key| preview(&self::source(&key)?),
                |lua, entry| preview_table(lua, &entry),
            );
        }
        let path = source.get::<std::path::PathBuf>("path")?;
        let key = source.get::<Option<String>>("key")?;
        return enqueue(
            lua,
            move || (path, key),
            |(path, key)| {
                let file = open(&path)?;
                if let Some(key) = key.as_deref()
                    && file_key(&file)? != key
                {
                    return None;
                }
                let bytes = read(&file)?;
                if let Some(key) = key.as_deref()
                    && file_key(&file)? != key
                {
                    return None;
                }
                preview(&bytes)
            },
            |lua, entry| preview_table(lua, &entry),
        );
    }
    let Value::String(bytes) = source else {
        return Err(mlua::Error::runtime(
            "Expected image bytes or a thumbnail source",
        ));
    };
    if bytes.as_bytes().len() > MAX_BYTES as usize {
        return lua.create_function(|_, ()| Ok(true));
    }
    enqueue(
        lua,
        move || bytes.as_bytes().to_vec(),
        |bytes| preview(&bytes),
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
        move || key,
        |key| original(&key),
        move |lua, (key, image)| {
            let result = lua.create_table()?;
            for name in ["width", "height", "columns", "rows", "rgba"] {
                result.set(name, thumbnail.get::<Value>(name)?)?;
            }
            result.set(
                "graphic",
                OriginalImage(RefCell::new(Some((key, None, image)))),
            )?;
            Ok(result)
        },
    )
}

struct DecodedFrame {
    key: String,
    delay_ms: u32,
    size: (u32, u32),
    rgba: String,
    graphic: Graphic,
}

struct DecodedAnimation {
    original: (u32, u32),
    loops: u32,
    group: Arc<str>,
    frames: Vec<DecodedFrame>,
}

fn decode_animation(bytes: &[u8]) -> Option<DecodedAnimation> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let info = scan_gif(bytes)?;
    if info.frames < 2 {
        return None;
    }
    let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if !(1..=MAX_SIDE).contains(&width)
        || !(1..=MAX_SIDE).contains(&height)
        || u64::from(width) * u64::from(height) * 4 > (64 << 20)
    {
        return None;
    }
    let base_key = blake3::hash(bytes).to_hex().to_string();
    let group: Arc<str> = format!("anim:{base_key}").into();
    let mut frames = Vec::with_capacity(info.frames.min(MAX_ANIMATION_FRAMES));
    let mut total_bytes = 0usize;
    for (index, frame) in decoder.into_frames().take(MAX_ANIMATION_FRAMES).enumerate() {
        let Ok(frame) = frame else { break };
        let (numer, denom) = frame.delay().numer_denom_ms();
        let raw = numer / denom.max(1);
        let delay_ms = if raw <= 10 { 100 } else { raw.min(60_000) };
        let image = DynamicImage::ImageRgba8(frame.into_buffer());
        let scaled = downsample(&image, ANIMATION_SIZE);
        let frame_image = scaled.as_ref().unwrap_or(&image);
        let small = downsample(frame_image, SAMPLE_SIZE)
            .map_or_else(|| frame_image.to_rgba8(), DynamicImage::into_rgba8);
        let rgba = STANDARD.encode(small.as_raw());
        let graphic = encode(frame_image)?;
        let cost = rgba.len() + graphic.png.len();
        if total_bytes + cost > MAX_ANIMATION_BYTES && frames.len() >= 2 {
            break;
        }
        total_bytes += cost;
        frames.push(DecodedFrame {
            key: format!("{base_key}:f{index}"),
            delay_ms,
            size: small.dimensions(),
            rgba,
            graphic,
        });
    }
    (frames.len() >= 2).then_some(DecodedAnimation {
        original: (width, height),
        loops: info.loops,
        group,
        frames,
    })
}

fn animation_table(lua: &Lua, anim: DecodedAnimation) -> Result<Table> {
    let result = lua.create_table()?;
    result.set("width", anim.original.0)?;
    result.set("height", anim.original.1)?;
    result.set("loops", anim.loops)?;
    let frames = lua.create_table_with_capacity(anim.frames.len(), 0)?;
    for frame in anim.frames {
        let entry = lua.create_table()?;
        entry.set("width", anim.original.0)?;
        entry.set("height", anim.original.1)?;
        entry.set("columns", frame.size.0)?;
        entry.set("rows", frame.size.1)?;
        entry.set("rgba", frame.rgba)?;
        entry.set("delay_ms", frame.delay_ms)?;
        entry.set(
            "graphic",
            OriginalImage(RefCell::new(Some((
                frame.key,
                Some(Arc::clone(&anim.group)),
                frame.graphic,
            )))),
        )?;
        frames.raw_push(entry)?;
    }
    result.set("frames", frames)?;
    result.set(
        "release",
        lua.create_function(|_, this: Table| {
            if let Ok(frames) = this.get::<Table>("frames") {
                for frame in frames.sequence_values::<Table>() {
                    if let Ok(frame) = frame
                        && let Ok(Value::UserData(data)) = frame.get::<Value>("graphic")
                        && let Ok(graphic) = data.borrow::<OriginalImage>()
                    {
                        graphic.release();
                    }
                }
            }
            Ok(())
        })?,
    )?;
    Ok(result)
}

/// Decode all frames of an animated image on the background decoder thread.
/// Accepts a thumbnail table, a measured file source, or raw image bytes.
pub fn frames_image(lua: &Lua, source: Value) -> Result<mlua::Function> {
    if let Value::Table(source) = source {
        if let Value::String(graphic) = source.get("graphic")? {
            let key = graphic.to_string_lossy();
            return enqueue(
                lua,
                move || key,
                |key| decode_animation(&self::source(&key)?),
                animation_table,
            );
        }
        if let Value::String(_) = source.get("path")? {
            let path = source.get::<std::path::PathBuf>("path")?;
            let key = source.get::<Option<String>>("key")?;
            return enqueue(
                lua,
                move || (path, key),
                |(path, key)| {
                    let file = open(&path)?;
                    if let Some(key) = key.as_deref()
                        && file_key(&file)? != key
                    {
                        return None;
                    }
                    let bytes = read(&file)?;
                    if let Some(key) = key.as_deref()
                        && file_key(&file)? != key
                    {
                        return None;
                    }
                    decode_animation(&bytes)
                },
                animation_table,
            );
        }
        return lua.create_function(|_, ()| Ok(true));
    }
    let Value::String(bytes) = source else {
        return Err(mlua::Error::runtime(
            "Expected image bytes or a thumbnail source",
        ));
    };
    if bytes.as_bytes().len() > MAX_BYTES as usize {
        return lua.create_function(|_, ()| Ok(true));
    }
    enqueue(
        lua,
        move || bytes.as_bytes().to_vec(),
        |bytes| decode_animation(&bytes),
        animation_table,
    )
}

type HeldGraphic = (String, Option<Arc<str>>, Graphic);

/// Pixels held by Lua until it releases them or drops the handle.
pub struct OriginalImage(RefCell<Option<HeldGraphic>>);

impl OriginalImage {
    pub fn get(&self) -> Option<HeldGraphic> {
        self.0.borrow().clone()
    }

    pub fn release(&self) {
        self.0.take();
    }
}

impl UserData for OriginalImage {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("release", |_, image, ()| {
            image.release();
            Ok(())
        });
    }
}

struct ByteLru<V> {
    clock: u64,
    total_bytes: usize,
    entries: HashMap<String, (u64, usize, V)>,
    order: BTreeMap<u64, String>,
}

impl<V> ByteLru<V> {
    fn new() -> Self {
        Self {
            clock: 0,
            total_bytes: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(key).map(|(_, _, value)| value)
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn touch(&mut self, key: &str) -> Option<&V> {
        let entry = self.entries.get_mut(key)?;
        self.order.remove(&entry.0);
        self.clock += 1;
        entry.0 = self.clock;
        self.order.insert(self.clock, key.to_owned());
        Some(&entry.2)
    }

    fn insert(
        &mut self,
        key: String,
        bytes: usize,
        value: V,
        max_bytes: usize,
        max_len: Option<usize>,
    ) {
        if let Some((old_stamp, old_bytes, _)) = self.entries.remove(&key) {
            self.order.remove(&old_stamp);
            self.total_bytes -= old_bytes;
        }
        self.clock += 1;
        let stamp = self.clock;
        self.order.insert(stamp, key.clone());
        self.entries.insert(key, (stamp, bytes, value));
        self.total_bytes += bytes;
        while self.total_bytes > max_bytes || max_len.is_some_and(|max| self.entries.len() > max) {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((_, evicted_bytes, _)) = self.entries.remove(&oldest) {
                self.total_bytes -= evicted_bytes;
            }
        }
    }

    #[cfg(test)]
    fn remove(&mut self, key: &str) {
        if let Some((stamp, bytes, _)) = self.entries.remove(key) {
            self.order.remove(&stamp);
            self.total_bytes -= bytes;
        }
    }
}

fn source(key: &str) -> Option<Arc<[u8]>> {
    SOURCES.lock().ok()?.touch(key).cloned()
}

fn original(key: &str) -> Option<(String, Graphic)> {
    let Some(source) = source(key) else {
        let cache = CACHE.lock().ok()?;
        let entry = cache.get(key)?;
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
        image = downsample(&image, (scaled(image.width()), scaled(image.height())))?;
    }
    None
}

/// Keep the compressed file of each image whose preview lost detail.
fn remember(key: &str, bytes: &[u8]) {
    let Ok(mut sources) = SOURCES.lock() else {
        return;
    };
    if sources.touch(key).is_some() {
        return;
    }
    sources.insert(key.into(), bytes.len(), bytes.into(), 64 << 20, None);
}

fn cached(key: &str) -> Option<Arc<Entry>> {
    CACHE.lock().ok()?.touch(key).cloned()
}

fn cache_preview(entry: Arc<Entry>) {
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(
            entry.key.clone(),
            entry.bytes(),
            entry,
            CACHE_BYTES,
            Some(128),
        );
    }
}

fn preview(bytes: &[u8]) -> Option<Arc<Entry>> {
    if bytes.len() > MAX_BYTES as usize {
        return None;
    }
    let key = blake3::hash(bytes).to_hex().to_string();
    let entry = match cached(&key) {
        Some(entry) => entry,
        None => {
            let animated = is_animated_gif(bytes);
            let image = decode(bytes)?;
            let (small, graphic) = previews(&image);
            let entry = Arc::new(Entry {
                key,
                original: (image.width(), image.height()),
                size: small.dimensions(),
                rgba: STANDARD.encode(small.as_raw()),
                graphic,
                animated,
            });
            cache_preview(entry.clone());
            entry
        }
    };
    let complete = |g: &Graphic| !entry.animated && (g.width, g.height) == entry.original;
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
    if entry.animated {
        result.set("animated", true)?;
    }
    result.set("width", entry.original.0)?;
    result.set("height", entry.original.1)?;
    result.set("columns", entry.size.0)?;
    result.set("rows", entry.size.1)?;
    result.set("rgba", entry.rgba.as_str())?;
    Ok(result)
}

struct Entry {
    key: String,
    original: (u32, u32),
    size: (u32, u32),
    rgba: String,
    graphic: Option<Graphic>,
    animated: bool,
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

static CACHE: LazyLock<Mutex<ByteLru<Arc<Entry>>>> = LazyLock::new(|| Mutex::new(ByteLru::new()));
static SOURCES: LazyLock<Mutex<ByteLru<Arc<[u8]>>>> = LazyLock::new(|| Mutex::new(ByteLru::new()));

pub fn graphic(key: &str) -> Option<Graphic> {
    let cache = CACHE.lock().ok()?;
    cache.get(key)?.graphic.clone()
}

/// A layout probe must neither read a file nor promote the entire transcript
/// in the LRU. Only check for compressed bytes on a preview miss.
pub fn image_cached(key: &str) -> (bool, bool) {
    if graphic(key).is_some() {
        return (true, false);
    }
    let retained = SOURCES.lock().is_ok_and(|sources| sources.contains(key));
    (false, retained)
}

/// Refresh both LRU entries on a hit. A scaled preview alone cannot
/// satisfy a subsequent request for the original.
pub fn reuse_image(key: &str) -> bool {
    let Some(entry) = cached(key) else {
        return false;
    };
    let Some(graphic) = &entry.graphic else {
        return false;
    };
    (!entry.animated && entry.original == (graphic.width, graphic.height)) || source(key).is_some()
}

pub use naive_core::ImageHeader;

pub struct ImageTransfer {
    pub header: ImageHeader,
    pub png: Arc<str>,
    pub source: Option<Arc<[u8]>>,
}

pub fn export_image(key: &str) -> Option<ImageTransfer> {
    let entry = cached(key)?;
    let graphic = entry.graphic.as_ref()?;
    let source = source(key);
    Some(ImageTransfer {
        header: ImageHeader {
            key: entry.key.clone(),
            original: entry.original,
            size: entry.size,
            rgba: entry.rgba.clone(),
            dimensions: (graphic.width, graphic.height),
            png: u32::try_from(graphic.png.len()).ok()?,
            source: u32::try_from(source.as_ref().map_or(0, |bytes| bytes.len())).ok()?,
        },
        png: graphic.png.clone(),
        source,
    })
}

fn is_base64_alphabet(bytes: &[u8]) -> bool {
    bytes.chunks(4096).all(|block| {
        block.iter().fold(true, |valid, &b| {
            valid & (b.is_ascii_alphanumeric() | (b == b'+') | (b == b'/') | (b == b'='))
        })
    })
}

fn validate_header(header: &ImageHeader) -> std::io::Result<()> {
    use std::io::ErrorKind::InvalidData;
    let (w, h) = header.original;
    if !(1..=MAX_SIDE).contains(&w)
        || !(1..=MAX_SIDE).contains(&h)
        || header.dimensions != scaled_size(w, h, GRAPHIC_SIZE)
        || header.size != scaled_size(header.dimensions.0, header.dimensions.1, SAMPLE_SIZE)
        || header.rgba.len() != ((header.size.0 * header.size.1 * 4) as usize).div_ceil(3) * 4
        || header.png == 0
        || header.png as usize > CACHE_BYTES
        || u64::from(header.source) > MAX_BYTES
    {
        return Err(InvalidData.into());
    }
    Ok(())
}

pub fn restore_image(header: ImageHeader, payload: &[u8]) -> std::io::Result<()> {
    validate_header(&header)?;
    let total = header
        .png
        .checked_add(header.source)
        .ok_or(std::io::ErrorKind::InvalidData)?;
    if payload.len() != total as usize {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let (png, source) = payload.split_at(header.png as usize);
    install_image(header, png, source)
}

pub async fn receive_image(
    header: ImageHeader,
    input: &mut (impl tokio::io::AsyncRead + Unpin),
) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt;
    validate_header(&header)?;
    let mut png = vec![0; header.png as usize];
    input.read_exact(&mut png).await?;
    let mut source = vec![0; header.source as usize];
    input.read_exact(&mut source).await?;
    if png.len() + source.len() >= 256 << 10 {
        tokio::task::spawn_blocking(move || install_image(header, &png, &source))
            .await
            .map_err(std::io::Error::other)?
    } else {
        install_image(header, &png, &source)
    }
}

fn install_image(header: ImageHeader, png: &[u8], source: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind::InvalidData;
    let png = std::str::from_utf8(png).map_err(|_| InvalidData)?;
    if !is_base64_alphabet(png.as_bytes()) {
        return Err(InvalidData.into());
    }
    if !source.is_empty() {
        if blake3::hash(source).to_hex().as_str() != header.key {
            return Err(InvalidData.into());
        }
        remember(&header.key, source);
    }
    let animated = !source.is_empty() && is_animated_gif(source);
    cache_preview(Arc::new(Entry {
        key: header.key,
        original: header.original,
        size: header.size,
        rgba: header.rgba,
        graphic: Some(Graphic {
            width: header.dimensions.0,
            height: header.dimensions.1,
            png: png.into(),
        }),
        animated,
    }));
    Ok(())
}

fn scaled_size(w: u32, h: u32, (width, height): (u32, u32)) -> (u32, u32) {
    let scale = (width as f64 / w as f64)
        .min(height as f64 / h as f64)
        .min(1.0);
    let scaled = |n: u32| ((n as f64 * scale).round() as u32).max(1);
    (scaled(w), scaled(h))
}

fn downsample(image: &DynamicImage, bounds: (u32, u32)) -> Option<DynamicImage> {
    let (w, h) = scaled_size(image.width(), image.height(), bounds);
    if (w, h) == (image.width(), image.height()) {
        return None;
    }
    let mut output = DynamicImage::new(w, h, image.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    if Resizer::new().resize(image, &mut output, &options).is_err() {
        return Some(image.thumbnail_exact(w, h));
    }
    Some(output)
}

fn previews(image: &DynamicImage) -> (image::RgbaImage, Option<Graphic>) {
    let scaled = downsample(image, GRAPHIC_SIZE);
    let image = scaled.as_ref().unwrap_or(image);
    let small =
        downsample(image, SAMPLE_SIZE).map_or_else(|| image.to_rgba8(), DynamicImage::into_rgba8);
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

pub fn markdown_links(lua: &Lua, text: mlua::LuaString) -> Result<Table> {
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
    fn saturated_decoder_waits_for_space_then_finishes_each_request_once() -> Result<()> {
        let lua = Lua::new();
        let (send, mut jobs) = mpsc::channel::<Job>(4);
        for _ in 0..4 {
            send.try_send(Box::new(|| {})).unwrap();
        }
        lua.set_app_data(send);
        let png = encode(&DynamicImage::new_rgb8(21, 12)).unwrap();
        let bytes = STANDARD.decode(&*png.png).unwrap();
        let valid = decode_image(&lua, Value::String(lua.create_string(&bytes)?))?;
        let invalid = decode_image(&lua, Value::String(lua.create_string("broken")?))?;
        let pending = |poll: &mlua::Function| -> Result<()> {
            assert!(!poll.call::<bool>(())?);
            Ok(())
        };
        for _ in 0..3 {
            pending(&valid)?;
            pending(&invalid)?;
        }
        for _ in 0..4 {
            jobs.try_recv().unwrap()();
            pending(&valid)?;
        }
        jobs.try_recv().unwrap()();
        let (done, preview) = valid.call::<(bool, Table)>(())?;
        assert!(done);
        assert_eq!(preview.get::<u32>("width")?, 21);
        assert!(jobs.try_recv().is_err());

        let queue = lua.app_data_ref::<mpsc::Sender<Job>>().unwrap();
        for _ in 0..4 {
            queue.try_send(Box::new(|| {})).unwrap();
        }
        drop(queue);
        let original = original_image(&lua, preview)?;
        pending(&original)?;
        for _ in 0..4 {
            jobs.try_recv().unwrap()();
        }
        pending(&invalid)?;
        pending(&original)?;
        jobs.try_recv().unwrap()();
        jobs.try_recv().unwrap()();
        let (done, result) = invalid.call::<(bool, Option<Table>)>(())?;
        assert!(done && result.is_none());
        let (done, full) = original.call::<(bool, Table)>(())?;
        assert!(
            done && full
                .get::<mlua::AnyUserData>("graphic")?
                .is::<OriginalImage>()
        );
        assert!(jobs.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn cancellation_skips_waiting_and_queued_work_and_disconnect_is_terminal() -> Result<()> {
        let lua = Lua::new();
        let (send, mut jobs) = mpsc::channel::<Job>(1);
        lua.set_app_data(send);
        let request = || {
            enqueue(
                &lua,
                || (),
                |()| -> Option<()> { panic!("cancelled job ran") },
                |lua, ()| lua.create_table(),
            )
        };
        let queued = request()?;
        let waiting = request()?;
        assert!(!queued.call::<bool>(())?);
        assert!(!waiting.call::<bool>(())?);
        waiting.call::<()>(true)?;
        queued.call::<()>(true)?;
        jobs.try_recv().unwrap()();
        assert!(waiting.call::<bool>(())?);
        assert!(jobs.try_recv().is_err());

        let queued = request()?;
        let waiting = request()?;
        assert!(!queued.call::<bool>(())?);
        assert!(!waiting.call::<bool>(())?);
        drop(jobs);
        for poll in [queued, waiting] {
            let (done, image) = poll.call::<(bool, Option<Table>)>(())?;
            assert!(done && image.is_none());
        }
        Ok(())
    }

    #[test]
    fn headers_predict_the_samples_before_any_pixels_are_decoded() {
        let lua = Lua::new();
        let dir = tempfile::tempdir().unwrap();
        for (ext, w, h) in [
            ("png", 1555, 33),
            ("jpg", 3, 7),
            ("webp", 351, 190),
            ("gif", 1, 2),
        ] {
            let path = dir.path().join(format!("example.{ext}"));
            image::RgbImage::new(w, h).save(&path).unwrap();
            let source = lua.create_table().unwrap();
            source.set("path", path.as_path()).unwrap();
            source.set("placeholder", [80u8, 80, 80, 64]).unwrap();
            let pending = thumbnail(&lua, source.clone()).unwrap().unwrap();
            let token = pending.get::<Table>("source").unwrap();
            assert!(!pending.contains_key("graphic").unwrap());
            let decoded = preview(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(pending.get::<u32>("columns").unwrap(), decoded.size.0);
            assert_eq!(pending.get::<u32>("rows").unwrap(), decoded.size.1);
            assert_eq!(
                token.get::<String>("key").unwrap(),
                file_key(&open(&path).unwrap()).unwrap()
            );
            if ext == "png" {
                let file = File::options().write(true).open(&path).unwrap();
                file.set_len(24).unwrap();
                assert!(thumbnail(&lua, source).unwrap().is_some());
                assert!(preview(&std::fs::read(&path).unwrap()).is_none());
                assert_ne!(
                    token.get::<String>("key").unwrap(),
                    file_key(&file).unwrap()
                );
            }
        }
    }

    #[test]
    fn a_retargeted_symlink_invalidates_a_measured_file_even_at_the_same_size() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link.png");
        let replace = |name: &str| {
            let target = dir.path().join(name);
            image::RgbImage::new(4, 4).save(&target).unwrap();
            std::os::unix::fs::symlink(target, &link).unwrap();
            file_key(&open(&link).unwrap()).unwrap()
        };
        let key = replace("first.png");
        std::fs::remove_file(&link).unwrap();
        assert_ne!(key, replace("second.png"));
    }

    fn evict(key: &str) {
        CACHE.lock().unwrap().remove(key);
        assert!(graphic(key).is_none());
    }

    fn run_decode(lua: &Lua, input: Table) -> Result<Option<Table>> {
        let (send, mut jobs) = mpsc::channel::<Job>(1);
        lua.set_app_data(send);
        let poll = decode_image(lua, Value::Table(input))?;
        assert!(!poll.call::<bool>(())?);
        jobs.try_recv().unwrap()();
        let (done, image) = poll.call::<(bool, Option<Table>)>(())?;
        assert!(done);
        Ok(image)
    }

    #[test]
    fn measured_file_recovers_only_the_same_version_after_eviction() -> Result<()> {
        let lua = Lua::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.png");
        let pixels = image::RgbImage::new(139, 27);
        pixels.save(&path).unwrap();
        let input = lua.create_table()?;
        input.set("path", path.as_path())?;
        input.set("placeholder", [0u8; 4])?;
        let measured = thumbnail(&lua, input)?.unwrap().get::<Table>("source")?;
        let live = run_decode(&lua, measured.clone())?.unwrap();
        let key = live.get::<String>("graphic")?;
        let png = graphic(&key).unwrap().png;
        evict(&key);
        assert_eq!(image_cached(&key), (false, false));
        let restored = run_decode(&lua, measured.clone())?.unwrap();
        assert_eq!(restored.get::<String>("graphic")?, key);
        assert_eq!(graphic(&live.get::<String>("graphic")?).unwrap().png, png);

        evict(&key);
        let replacement = dir.path().join("second.png");
        pixels.save(&replacement).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert!(run_decode(&lua, measured.clone())?.is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(run_decode(&lua, measured)?.is_none());
        assert!(graphic(&key).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn agent_preview_recovers_only_with_transferred_bytes() -> Result<()> {
        let lua = Lua::new();
        for width in [83, 1603] {
            let png = encode(&DynamicImage::new_rgb8(width, 19)).unwrap();
            let entry = preview(&STANDARD.decode(&*png.png).unwrap()).unwrap();
            let key = &entry.key;
            let live = preview_table(&lua, &entry)?;
            let transfer = export_image(key).unwrap();
            let mut wire = transfer.png.as_bytes().to_vec();
            if let Some(bytes) = transfer.source {
                wire.extend_from_slice(&bytes);
            }
            evict(key);
            SOURCES.lock().unwrap().remove(key);
            receive_image(transfer.header.clone(), &mut wire.as_slice())
                .await
                .unwrap();
            assert!(image_cached(key).0);
            evict(key);
            SOURCES.lock().unwrap().remove(key);
            restore_image(transfer.header, &wire).unwrap();
            assert!(image_cached(key).0);
            evict(key);
            let scaled = width > GRAPHIC_SIZE.0;
            assert_eq!(image_cached(key), (false, scaled));
            let restored = run_decode(&lua, live.clone())?;
            assert_eq!(restored.is_some(), scaled);
            assert_eq!(reuse_image(key), scaled);
            if scaled {
                assert_eq!(graphic(key).unwrap().png, transfer.png);
                evict(key);
                SOURCES.lock().unwrap().remove(key);
                assert!(run_decode(&lua, live)?.is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn cache_answers_require_both_preview_and_zoom_pixels() {
        let make = |w| {
            let image = encode(&DynamicImage::new_rgb8(w, 17)).unwrap();
            preview(&STANDARD.decode(&*image.png).unwrap()).unwrap()
        };
        assert!(reuse_image(&make(77).key));
        let large = make(1601);
        assert!(reuse_image(&large.key));
        SOURCES.lock().unwrap().remove(&large.key);
        assert!(graphic(&large.key).is_some());
        assert!(!reuse_image(&large.key));

        let other = make(1602);
        CACHE.lock().unwrap().remove(&other.key);
        assert!(source(&other.key).is_some());
        assert!(!reuse_image(&other.key));
    }

    #[test]
    fn base64_alphabet_matches_the_previous_check_for_every_byte() {
        for byte in 0..=u8::MAX {
            let expected = byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
            assert_eq!(is_base64_alphabet(&[byte]), expected, "byte {byte}");
        }
    }

    #[test]
    fn base64_alphabet_checks_every_block_and_tail() {
        for len in [1, 15, 16, 17, 4095, 4096, 4097, 8192, 8193] {
            let mut png = vec![b'='; len];
            assert!(is_base64_alphabet(&png));
            for i in [0, len / 2, len - 1, 4095, 4096, 4097] {
                if i < len {
                    png[i] = b'\x1b';
                    assert!(!is_base64_alphabet(&png), "index {i} of {len}");
                    png[i] = b'=';
                }
            }
        }
    }

    #[tokio::test]
    async fn reject_oversized_truncated_or_unsafe_image_transfers() {
        use std::io::ErrorKind::{InvalidData, UnexpectedEof};
        let image = encode(&DynamicImage::new_rgb8(11, 7)).unwrap();
        let entry = preview(&STANDARD.decode(&*image.png).unwrap()).unwrap();
        let header = || export_image(&entry.key).unwrap().header;
        for len in [0, CACHE_BYTES as u32 + 1] {
            let mut invalid = header();
            invalid.png = len;
            assert_eq!(
                receive_image(invalid, &mut &[][..])
                    .await
                    .unwrap_err()
                    .kind(),
                InvalidData
            );
        }
        let mut mismatched = header();
        mismatched.source = 1;
        let mut payload = image.png.as_bytes().to_vec();
        payload.push(0);
        assert_eq!(
            receive_image(mismatched, &mut payload.as_slice())
                .await
                .unwrap_err()
                .kind(),
            InvalidData
        );
        let mut oversized = header();
        oversized.source = MAX_BYTES as u32 + 1;
        assert_eq!(
            receive_image(oversized, &mut &[][..])
                .await
                .unwrap_err()
                .kind(),
            InvalidData
        );
        assert_eq!(
            receive_image(header(), &mut &[][..])
                .await
                .unwrap_err()
                .kind(),
            UnexpectedEof
        );
        let mut unsafe_png = image.png.as_bytes().to_vec();
        unsafe_png[0] = 0x1b;
        assert_eq!(
            receive_image(header(), &mut unsafe_png.as_slice())
                .await
                .unwrap_err()
                .kind(),
            InvalidData
        );
        assert_eq!(
            restore_image(header(), &[]).unwrap_err().kind(),
            InvalidData
        );
    }

    #[test]
    fn downsampling_keeps_hidden_colors_out_of_transparent_edges() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(4, 2, |x, _| {
            if x % 2 == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 0])
            }
        }));
        let pixels = downsample(&source, (2, 2)).unwrap().into_rgba8();
        assert_eq!(pixels.dimensions(), (2, 1));
        for Rgba([red, _, blue, alpha]) in pixels.pixels() {
            assert!(*red >= 254 && *blue == 0 && (1..255).contains(alpha));
        }
    }

    #[test]
    fn the_original_keeps_the_pixels_that_the_preview_lost() {
        let png = |width, height| {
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

        SOURCES.lock().unwrap().remove(&entry.key);
        assert!(original(&entry.key).is_none());
        assert_eq!(graphic(&entry.key).unwrap().width, 1440);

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

    #[test]
    fn svg_decodes_crisp_rgba_with_text_and_blocks_external_resources() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.png");
        let png = encode(&DynamicImage::new_rgb8(8, 8)).unwrap();
        std::fs::write(&secret, STANDARD.decode(&*png.png).unwrap()).unwrap();

        let svg = format!(
            "\u{feff}<?xml version=\"1.0\"?><!-- diagram -->\
             <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60\" height=\"30\">\
             <rect x=\"0\" y=\"0\" width=\"30\" height=\"30\" fill=\"#ff0000\" fill-opacity=\"0.5\"/>\
             <image href=\"{}\" x=\"30\" y=\"0\" width=\"30\" height=\"30\"/>\
             <text x=\"4\" y=\"20\" font-size=\"14\" fill=\"#00ff00\">OK</text>\
             </svg>",
            secret.display()
        );
        let decoded = decode(svg.as_bytes())
            .expect("SVG should decode")
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (120, 60));

        let Rgba([r, g, b, a]) = *decoded.get_pixel(2, 2);
        assert!(r >= 250 && g == 0 && b == 0 && (120..=135).contains(&a));

        let Rgba([_, _, _, external_alpha]) = *decoded.get_pixel(90, 15);
        assert_eq!(external_alpha, 0, "external <image> href must not load");

        let has_green = decoded
            .pixels()
            .any(|Rgba([r, g, _, a])| *g > 150 && *r < 80 && *a > 100);
        assert!(has_green, "SVG <text> should rasterize visible pixels");

        let huge = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="10000"><rect width="20000" height="10000" fill="#123456"/></svg>"##;
        let clamped = decode(huge).expect("oversized SVG should scale down");
        assert!(clamped.width() <= MAX_SIDE && clamped.height() <= MAX_SIDE);
        assert!((clamped.width() as u64) * (clamped.height() as u64) <= MAX_SVG_PIXELS as u64);

        assert!(decode(b"<svg><broken").is_none());
        assert!(decode(b"<html><body>not svg</body></html>").is_none());
    }

    #[test]
    fn byte_lru_evicts_least_recently_used_by_bytes_and_count() {
        let mut lru = ByteLru::new();
        lru.insert("a".into(), 10, 1, 25, Some(3));
        lru.insert("b".into(), 10, 2, 25, Some(3));
        assert_eq!(lru.touch("a"), Some(&1));
        lru.insert("c".into(), 10, 3, 25, Some(3));
        assert!(!lru.contains("b"));
        assert_eq!(lru.get("a"), Some(&1));
        assert_eq!(lru.get("c"), Some(&3));
        assert_eq!(lru.total_bytes, 20);

        lru.insert("d".into(), 1, 4, 100, Some(2));
        assert!(!lru.contains("a"));
        assert_eq!(lru.get("c"), Some(&3));
        assert_eq!(lru.get("d"), Some(&4));
        assert_eq!(lru.total_bytes, 11);
    }

    fn make_gif(frames: &[([u8; 4], u32)], repeat: image::codecs::gif::Repeat) -> Vec<u8> {
        use image::{Delay, Frame, codecs::gif::GifEncoder};
        let mut out = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut out);
            encoder.set_repeat(repeat).unwrap();
            for &(color, ms) in frames {
                let buf = RgbaImage::from_pixel(4, 2, Rgba(color));
                encoder
                    .encode_frame(Frame::from_parts(
                        buf,
                        0,
                        0,
                        Delay::from_numer_denom_ms(ms, 1),
                    ))
                    .unwrap();
            }
        }
        out
    }

    #[test]
    fn animated_gif_decodes_frames_loops_and_retains_compressed_source() -> Result<()> {
        let lua = Lua::new();
        let gif = make_gif(
            &[
                ([255, 0, 0, 255], 50),
                ([0, 255, 0, 255], 80),
                ([0, 0, 255, 255], 0),
            ],
            image::codecs::gif::Repeat::Infinite,
        );
        let entry = preview(&gif).unwrap();
        assert!(entry.animated);
        let table = preview_table(&lua, &entry)?;
        assert!(table.get::<bool>("animated")?);
        assert!(source(&entry.key).is_some());
        assert!(reuse_image(&entry.key));

        let transfer = export_image(&entry.key).unwrap();
        assert!(transfer.source.is_some());
        let mut wire = transfer.png.as_bytes().to_vec();
        wire.extend_from_slice(transfer.source.as_ref().unwrap());
        evict(&entry.key);
        SOURCES.lock().unwrap().remove(&entry.key);
        restore_image(transfer.header, &wire).unwrap();
        assert!(cached(&entry.key).unwrap().animated);

        let (send, mut jobs) = mpsc::channel::<Job>(1);
        lua.set_app_data(send);
        let poll = frames_image(&lua, Value::Table(table))?;
        assert!(!poll.call::<bool>(())?);
        jobs.try_recv().unwrap()();
        let (done, anim) = poll.call::<(bool, Option<Table>)>(())?;
        assert!(done);
        let anim = anim.expect("animated GIF should decode frames");
        assert_eq!(anim.get::<u32>("width")?, 4);
        assert_eq!(anim.get::<u32>("height")?, 2);
        assert_eq!(anim.get::<u32>("loops")?, 0);
        let frames: Table = anim.get("frames")?;
        assert_eq!(frames.raw_len(), 3);
        let f1: Table = frames.get(1)?;
        let f2: Table = frames.get(2)?;
        let f3: Table = frames.get(3)?;
        assert_eq!(f1.get::<u32>("delay_ms")?, 50);
        assert_eq!(f2.get::<u32>("delay_ms")?, 80);
        assert_eq!(f3.get::<u32>("delay_ms")?, 100);
        assert_ne!(f1.get::<String>("rgba")?, f2.get::<String>("rgba")?);
        let g1 = f1.get::<mlua::AnyUserData>("graphic")?;
        let g2 = f2.get::<mlua::AnyUserData>("graphic")?;
        let (k1, group1, _) = g1.borrow::<OriginalImage>()?.get().unwrap();
        let (k2, group2, _) = g2.borrow::<OriginalImage>()?.get().unwrap();
        assert_ne!(k1, k2);
        assert!(group1.is_some() && group1 == group2);
        let release: mlua::Function = anim.get("release")?;
        release.call::<()>(anim)?;
        assert!(g1.borrow::<OriginalImage>()?.get().is_none());
        assert!(g2.borrow::<OriginalImage>()?.get().is_none());

        let finite = make_gif(
            &[([255, 0, 0, 255], 40), ([0, 0, 255, 255], 40)],
            image::codecs::gif::Repeat::Finite(2),
        );
        assert_eq!(decode_animation(&finite).unwrap().loops, 3);

        let still = make_gif(
            &[([255, 0, 0, 255], 50)],
            image::codecs::gif::Repeat::Infinite,
        );
        let still_entry = preview(&still).unwrap();
        assert!(!still_entry.animated);
        assert!(decode_animation(&still).is_none());

        SOURCES.lock().unwrap().remove(&entry.key);
        assert!(!reuse_image(&entry.key));
        Ok(())
    }
}
