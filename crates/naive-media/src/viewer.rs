//! Suspendable Lua requests for preview and full-size pixels.
use super::{
    DecodedAnimation, Graphic, MAX_BYTES, decode_animation, file_key, open, original, preview,
    preview_table, read,
};
use mlua::{Lua, Result, Table, UserData, UserDataMethods, Value};
use std::{cell::RefCell, sync::Arc};
use tokio::sync::{mpsc, oneshot};

pub(super) type Job = Box<dyn FnOnce() + Send>;

/// Wake the same suspendable action on admission and completion.
/// Build the worker closure only after reserving space, so waiting for a slot
/// never copies a Lua byte string or creates a second queue of jobs.
pub(super) fn enqueue<I: Send + 'static, T: Send + 'static>(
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
    let queue = lua.app_data_ref::<mpsc::Sender<Job>>().unwrap().clone();
    let mut job = Some(Box::pin(async move {
        let slot = queue.reserve().await.ok()?;
        let input = prepare();
        let (tx, rx) = oneshot::channel();
        slot.send(Box::new(move || {
            if !tx.is_closed() {
                let _ = tx.send(work(input));
            }
        }));
        rx.await.ok().flatten()
    }));
    lua.create_function_mut(
        move |lua, (cancel, wake): (bool, Option<mlua::AnyUserData>)| {
            if cancel {
                job.take();
            }
            let Some(future) = &mut job else {
                return Ok((true, None));
            };
            let wake = wake
                .as_ref()
                .map(|w| w.borrow::<std::task::Waker>())
                .transpose()?;
            let mut cx =
                std::task::Context::from_waker(wake.as_deref().unwrap_or(std::task::Waker::noop()));
            let std::task::Poll::Ready(value) = future.as_mut().poll(&mut cx) else {
                return Ok((false, None));
            };
            job.take();
            Ok((true, value.map(|value| finish(lua, value)).transpose()?))
        },
    )
}

pub fn decode_image(lua: &Lua, source: Value) -> Result<mlua::Function> {
    if let Value::Table(source) = source {
        if let Value::String(graphic) = source.get("graphic")? {
            let key = graphic.to_string_lossy();
            return enqueue(
                lua,
                move || key,
                |key| preview(&super::source(&key)?),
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

fn decode_file_animation(
    path: &std::path::Path,
    key: Option<&str>,
    expected_graphic: Option<&str>,
) -> Option<DecodedAnimation> {
    let file = open(path)?;
    if let Some(key) = key
        && file_key(&file)? != key
    {
        return None;
    }
    let bytes = read(&file)?;
    if let Some(key) = key
        && file_key(&file)? != key
    {
        return None;
    }
    if let Some(expected) = expected_graphic
        && blake3::hash(&bytes).to_hex().as_str() != expected
    {
        return None;
    }
    decode_animation(&bytes)
}

/// Decode all frames of an animated image on the background decoder thread.
/// Accepts a thumbnail table (with optional `path`/`key` fallback), a measured file source, or raw image bytes.
pub fn frames_image(lua: &Lua, source: Value) -> Result<mlua::Function> {
    if let Value::Table(source) = source {
        let path = source.get::<Option<std::path::PathBuf>>("path")?;
        let file_key = source.get::<Option<String>>("key")?;
        if let Value::String(graphic) = source.get("graphic")? {
            let key = graphic.to_string_lossy();
            match super::cache_animated(&key) {
                Some(false) => return lua.create_function(|_, ()| Ok(true)),
                None if path.is_none() && !super::has_source(&key) => {
                    return lua.create_function(|_, ()| Ok(true));
                }
                _ => {}
            }
            return enqueue(
                lua,
                move || (key, path, file_key),
                |(key, path, file_key)| {
                    super::source(&key)
                        .and_then(|bytes| decode_animation(&bytes))
                        .or_else(|| {
                            path.as_deref().and_then(|path| {
                                decode_file_animation(path, file_key.as_deref(), Some(&key))
                            })
                        })
                },
                animation_table,
            );
        }
        if let Some(path) = path {
            return enqueue(
                lua,
                move || (path, file_key),
                |(path, file_key)| decode_file_animation(&path, file_key.as_deref(), None),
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
