//! Suspendable Lua requests for preview and full-size pixels.
use super::{Graphic, MAX_BYTES, file_key, open, original, preview, preview_table, read};
use mlua::{Lua, Result, Table, UserData, UserDataMethods, Value};
use std::cell::RefCell;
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
