use super::*;
use mlua::{Function, LuaSerdeExt};
use naive_core::{Change, LiveTurn, RunId};
use std::rc::Rc;
use tokio::sync::{Semaphore, SemaphorePermit};

const LIMIT: usize = 128;

#[derive(Clone, Debug)]
enum Proof {
    Complete(Weak<Entry>),
    Scaled(Weak<Source>, Weak<()>),
    Hot(Weak<()>),
}

struct Records {
    tables: Table,
    entries: Vec<(usize, blake3::Hash, Proof)>,
    next: usize,
}

fn fingerprint(table: &Table) -> Option<blake3::Hash> {
    if table.metatable().is_some() || table.pairs::<Value, Value>().take(7).count() != 6 {
        return None;
    }
    let Value::String(key) = table.raw_get("graphic").ok()? else {
        return None;
    };
    let Value::String(rgba) = table.raw_get("rgba").ok()? else {
        return None;
    };
    if key.as_bytes().len() != 64 {
        return None;
    }
    let mut hash = blake3::Hasher::new();
    hash.update(&key.as_bytes());
    for field in ["width", "height", "columns", "rows"] {
        let Value::Integer(n) = table.raw_get(field).ok()? else {
            return None;
        };
        hash.update(&n.to_le_bytes());
    }
    Some(hash.update(&rgba.as_bytes()).finalize())
}

impl Records {
    fn new(lua: &Lua) -> Result<Self> {
        let tables = lua.create_table()?;
        let meta = lua.create_table()?;
        meta.raw_set("__mode", "v")?;
        tables.set_metatable(Some(meta))?;
        Ok(Self {
            tables,
            entries: Vec::new(),
            next: 0,
        })
    }

    fn record(&mut self, table: &Table, proof: Proof) -> Result<()> {
        let Some(digest) = fingerprint(table) else {
            return Ok(());
        };
        self.tables.raw_set(self.next + 1, table)?;
        let record = (table.to_pointer() as usize, digest, proof);
        if self.next < self.entries.len() {
            self.entries[self.next] = record;
        } else {
            self.entries.push(record);
        }
        self.next = (self.next + 1) % LIMIT;
        Ok(())
    }

    fn claim(&self, table: &Table) -> Option<Proof> {
        for (index, (address, digest, proof)) in self.entries.iter().enumerate() {
            if *address == table.to_pointer() as usize
                && self
                    .tables
                    .raw_get::<Option<Table>>(index + 1)
                    .ok()?
                    .as_ref()
                    == Some(table)
            {
                return (fingerprint(table)? == *digest).then(|| proof.clone());
            }
        }
        None
    }
}

pub(crate) struct Legacy(RefCell<Records>);

impl Legacy {
    pub(crate) fn install(lua: &Lua) -> Result<()> {
        lua.set_app_data(Self(RefCell::new(Records::new(lua)?)));
        Ok(())
    }
    pub(super) fn record(&self, table: &Table, image: &Arc<Entry>) -> Result<()> {
        let generation = CACHE.lock().ok().and_then(|cache| cache.generation(image));
        if let Some(id) = generation {
            self.0.borrow_mut().record(table, Proof::Hot(id))?;
        }
        Ok(())
    }
}

pub(super) struct Scope(RefCell<Option<Records>>);

impl Scope {
    pub(super) fn record(
        &self,
        table: &Table,
        image: &Arc<Entry>,
        source: Option<Weak<Source>>,
    ) -> Result<()> {
        let proof = if image.complete() {
            Proof::Complete(Arc::downgrade(image))
        } else if let Some(id) = source {
            let hot = CACHE.lock().ok().and_then(|cache| cache.generation(image));
            Proof::Scaled(id, hot.unwrap_or_default())
        } else {
            return Ok(());
        };
        if let Some(records) = self.0.borrow_mut().as_mut() {
            records.record(table, proof)?;
        }
        Ok(())
    }
}

pub(crate) struct Operation {
    scope: Rc<Scope>,
    pub(crate) thumbnail: Function,
}

impl Operation {
    pub(crate) fn new(lua: &Lua) -> Result<Self> {
        let scope = Rc::new(Scope(RefCell::new(Some(Records::new(lua)?))));
        let weak = Rc::downgrade(&scope);
        let thumbnail = lua.create_function(move |lua, source: Value| {
            let Some(operation) = weak.upgrade() else {
                return Ok(None);
            };
            if operation.0.borrow().is_none() {
                return Ok(None);
            }
            let Value::Table(source) = source else {
                return Err(mlua::Error::runtime(
                    "Expected a source table. Call run.thumbnail(source) with a dot.",
                ));
            };
            create(lua, source, Some(&operation))
        })?;
        Ok(Self { scope, thumbnail })
    }

    fn claim(&self, table: &Table) -> Option<Proof> {
        self.scope.0.borrow().as_ref()?.claim(table)
    }

    pub(crate) fn closed(&self) -> bool {
        self.scope.0.borrow().is_none()
    }

    pub(crate) fn close(&self) {
        self.scope.0.borrow_mut().take();
    }
}

#[derive(Default, Debug)]
pub struct ImageProofs(std::collections::BTreeMap<String, Proof>);

impl ImageProofs {
    pub(crate) fn data(
        &mut self,
        lua: &Lua,
        scope: &Operation,
        value: Value,
    ) -> Result<serde_json::Value> {
        if let Value::Table(table) = &value
            && let Some(legacy) = lua.app_data_ref::<Legacy>()
            && !scope.closed()
        {
            let data = lua.from_value(value.clone())?;
            self.collect(scope, &legacy, table, &data);
            Ok(data)
        } else {
            lua.from_value(value)
        }
    }

    fn collect(
        &mut self,
        scope: &Operation,
        legacy: &Legacy,
        table: &Table,
        data: &serde_json::Value,
    ) {
        if self.0.len() >= LIMIT {
            return;
        }
        if let Some(key) = data.get("graphic").and_then(|v| v.as_str())
            && let Ok(Value::String(actual)) = table.raw_get("graphic")
            && actual.as_bytes().as_ref() == key.as_bytes()
            && let Some(proof) = scope
                .claim(table)
                .or_else(|| legacy.0.borrow().claim(table))
        {
            self.0
                .entry(key.to_owned())
                .and_modify(|old| {
                    if matches!(old, Proof::Hot(_)) {
                        *old = proof.clone()
                    }
                })
                .or_insert(proof);
        }
        match data {
            serde_json::Value::Object(map) => {
                for (key, v) in map {
                    if (v.is_object() || v.is_array())
                        && let Ok(Value::Table(child)) = table.raw_get(key.as_str())
                    {
                        self.collect(scope, legacy, &child, v)
                    }
                }
            }
            serde_json::Value::Array(array) => {
                for (index, v) in array.iter().enumerate() {
                    if (v.is_object() || v.is_array())
                        && let Ok(Value::Table(child)) = table.raw_get(index + 1)
                    {
                        self.collect(scope, legacy, &child, v)
                    }
                }
            }
            _ => {}
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn offers(mut self, keys: &[String]) -> ImageOffers {
        ImageOffers(
            keys.iter()
                .filter_map(|key| self.0.remove_entry(key))
                .filter_map(|(key, proof)| Some((key, proof.offer()?)))
                .collect(),
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone)]
enum Appearance {
    Item(Weak<serde_json::Value>),
    Request(blake3::Hash),
}

struct Record {
    run: RunId,
    at: Appearance,
    key: String,
    generation: Weak<()>,
}

/// A live turn can carry its original hot previews across a workspace restart.
#[derive(Default)]
pub struct TurnImages(VecDeque<Record>);

impl TurnImages {
    pub fn forget(&mut self, run: RunId) {
        self.0.retain(|record| record.run != run);
    }

    pub fn record(&mut self, run: RunId, change: &Change, proofs: &ImageProofs) {
        if let Change::Resolved(id) = change {
            let id = blake3::hash(id.as_bytes());
            self.0
                .retain(|r| r.run != run || !matches!(r.at, Appearance::Request(key) if key == id));
        }
        if proofs.is_empty() {
            return;
        }
        let at = match change {
            Change::Item(item) => {
                let Some(data) = item.info.data.share() else {
                    return;
                };
                Appearance::Item(Arc::downgrade(&data))
            }
            Change::Requested(request) => Appearance::Request(blake3::hash(request.id.as_bytes())),
            _ => return,
        };
        let Ok(cache) = CACHE.lock() else { return };
        self.0.retain(|r| {
            cache.hot(&r.generation).is_some()
                && !matches!(&r.at, Appearance::Item(data) if data.strong_count() == 0)
        });
        for (key, proof) in &proofs.0 {
            let generation = match proof {
                Proof::Complete(entry) => {
                    entry.upgrade().and_then(|image| cache.generation(&image))
                }
                Proof::Scaled(_, hot) | Proof::Hot(hot) => Some(hot.clone()),
            };
            if let Some(generation) = generation
                && cache.hot(&generation).is_some()
            {
                if self.0.len() == LIMIT {
                    self.0.pop_front();
                }
                self.0.push_back(Record {
                    run,
                    at: at.clone(),
                    key: key.clone(),
                    generation,
                });
            }
        }
    }

    pub fn for_turn(&self, turn: &LiveTurn) -> ImageProofs {
        let mut result = ImageProofs::default();
        for record in self.0.iter().filter(|r| r.run == turn.run()) {
            if let Appearance::Item(data) = &record.at
                && !turn.data().any(|v| std::ptr::eq(v, data.as_ptr()))
            {
                continue;
            }
            if CACHE
                .lock()
                .is_ok_and(|cache| cache.hot(&record.generation).is_some())
            {
                result
                    .0
                    .insert(record.key.clone(), Proof::Hot(record.generation.clone()));
            }
        }
        result
    }
}

enum Payload {
    Complete(cache::Offer),
    Scaled(Arc<Source>),
    Hot(Weak<()>),
}

struct Offer {
    payload: Payload,
    _permit: SemaphorePermit<'static>,
}

impl Proof {
    fn offer(self) -> Option<Offer> {
        static OFFERS: Semaphore = Semaphore::const_new(cache::MAX_OFFERS);
        let permit = OFFERS.try_acquire().ok()?;
        let payload = match self {
            Self::Complete(entry) => Payload::Complete(CACHE.lock().ok()?.offer(&entry)?),
            Self::Scaled(id, _) => Payload::Scaled(pin_source(&id)?),
            Self::Hot(id) => {
                CACHE.lock().ok()?.hot(&id)?;
                Payload::Hot(id)
            }
        };
        Some(Offer {
            payload,
            _permit: permit,
        })
    }
}

pub struct ImageOffers(std::collections::BTreeMap<String, Offer>);

impl ImageOffers {
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn retain(&mut self, keys: &[String]) {
        self.0.retain(|key, _| keys.contains(key));
    }

    pub async fn image(&self, key: &str) -> std::io::Result<Option<ImageTransfer>> {
        let Some(offer) = self.0.get(key) else {
            return Ok(None);
        };
        Ok(match &offer.payload {
            Payload::Complete(pin) => transfer_preview(&pin.entry, None),
            Payload::Hot(id) => {
                let entry = CACHE.lock().ok().and_then(|cache| cache.hot(id));
                entry.and_then(|entry| transfer_preview(&entry, source(key)))
            }
            Payload::Scaled(original) => {
                let hot = CACHE.lock().ok().and_then(|cache| {
                    cache
                        .peek(key)
                        .filter(|e| e.local)
                        .and_then(|e| transfer_preview(e, Some(Arc::clone(&original.bytes))))
                });
                if hot.is_some() {
                    return Ok(hot);
                }
                regenerate(key, original).await?
            }
        })
    }

    pub fn release(&mut self, key: &str) {
        self.0.remove(key);
    }
}

fn transfer_preview(entry: &Entry, source: Option<Arc<[u8]>>) -> Option<ImageTransfer> {
    Some(transfer(entry, entry.graphic.as_ref()?, source))
}

async fn regenerate(key: &str, original: &Arc<Source>) -> std::io::Result<Option<ImageTransfer>> {
    static WORKER: Semaphore = Semaphore::const_new(1);
    let permit = WORKER.acquire().await.map_err(std::io::Error::other)?;
    let original = Arc::clone(original);
    let key = key.to_owned();
    let (send, receive) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if !send.is_closed() {
            let image = decode_preview(key, &original.bytes)
                .and_then(|e| transfer_preview(&e, Some(Arc::clone(&original.bytes))));
            drop(original);
            let _ = send.send(image);
        }
    });
    receive.await.map_err(std::io::Error::other)
}

#[cfg(test)]
impl Proof {
    fn full(&self) -> &Weak<Entry> {
        let Self::Complete(image) = self else {
            panic!()
        };
        image
    }
    fn pin(self) -> Option<cache::Offer> {
        CACHE.lock().ok()?.offer(self.full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(lua: &Lua, width: u32) -> Result<Table> {
        let bytes = encode(&DynamicImage::new_rgb8(width, 13)).unwrap();
        let source = lua.create_table()?;
        source.set("base64", bytes.png.as_ref())?;
        Ok(source)
    }

    #[test]
    fn interleaved_callbacks_require_the_creating_operation_and_the_original_table() -> Result<()> {
        let lua = Lua::new();
        let a = Operation::new(&lua)?;
        let b = Operation::new(&lua)?;
        let source = input(&lua, 157)?;
        let (first, finish_b): (Table, Function) = lua
            .load(
                r#"
            local create_a, create_b, source = ...
            local function start(create)
                return function() return assert(create(source)) end
            end
            local later_a, later_b = start(create_a), start(create_b)
            return later_a(), later_b
        "#,
            )
            .call((&a.thumbnail, &b.thumbnail, &source))?;
        assert!(b.claim(&first).is_none());
        let json = lua.from_value::<serde_json::Value>(Value::Table(first.clone()))?;
        let Value::Table(copy) = lua.to_value(&json)? else {
            panic!()
        };
        assert!(a.claim(&copy).is_none());
        let second = finish_b.call::<Table>(())?;
        assert!(b.claim(&first).is_none());
        assert!(a.claim(&second).is_none());
        let from_a = a.claim(&first).unwrap();
        let repeated = a.claim(&first).unwrap();
        assert!(Weak::ptr_eq(from_a.full(), repeated.full()));
        first.set("width", 12)?;
        assert!(a.claim(&first).is_none());
        first.set("width", 157)?;
        let from_b = b.claim(&second).unwrap();
        assert!(Weak::ptr_eq(from_a.full(), from_b.full()));
        a.close();
        let offer = from_a.pin().unwrap();
        let other = from_b.pin().unwrap();
        let png = Arc::downgrade(&offer.entry.graphic.as_ref().unwrap().png);
        drop(offer);
        assert!(Arc::ptr_eq(
            &png.upgrade().unwrap(),
            &other.entry.graphic.as_ref().unwrap().png,
        ));
        assert!(a.claim(&first).is_none());
        let later = Operation::new(&lua)?;
        assert!(later.claim(&first).is_none());
        assert!(later.claim(&thumbnail(&lua, source)?.unwrap()).is_none());
        Ok(())
    }

    #[test]
    fn fabricated_or_mutated_thumbnails_cannot_claim_pixels() -> Result<()> {
        let lua = Lua::new();
        let operation = Operation::new(&lua)?;
        let create = &operation.thumbnail;
        for name in [
            "width", "height", "columns", "rows", "rgba", "graphic", "extra",
        ] {
            let table = create.call::<Table>(input(&lua, 256)?)?;
            table.set(name, "invalid")?;
            assert!(operation.claim(&table).is_none());
        }
        let item = create.call::<Table>(input(&lua, 257)?)?;
        let meta = lua.create_table()?;
        meta.set("__eq", lua.create_function(|_, ()| Ok(true))?)?;
        item.set_metatable(Some(meta))?;
        assert!(operation.claim(&item).is_none());
        let scaled = create.call::<Table>(input(&lua, 1600)?)?;
        assert!(matches!(operation.claim(&scaled), Some(Proof::Scaled(..))));
        let only_key = lua.create_table()?;
        only_key.set("graphic", item.get::<String>("graphic")?)?;
        assert!(create.call::<Option<Table>>(only_key)?.is_none());
        Ok(())
    }

    #[test]
    fn previously_sent_images_do_not_take_the_last_offer_on_adoption() -> Result<()> {
        let lua = Lua::new();
        let operation = Operation::new(&lua)?;
        let mut second = ImageProofs::default();
        for i in 0..=cache::MAX_OFFERS {
            let table = operation
                .thumbnail
                .call::<Table>(input(&lua, 700 + i as u32)?)?;
            let key = table.get::<String>("graphic")?;
            let proof = operation.claim(&table).unwrap();
            let entry = proof.full().upgrade().unwrap();
            let hot = CACHE.lock().unwrap().generation(&entry).unwrap();
            second.0.insert(key, Proof::Hot(hot));
        }
        let mut keys: Vec<_> = second.0.keys().cloned().collect();
        let remaining = keys.split_off(cache::MAX_OFFERS - 1);
        assert_eq!(keys.len() + second.0.len(), LIMIT);
        let mut first = ImageProofs::default();
        for key in &keys {
            first.0.insert(key.clone(), second.0[key].clone());
        }
        assert_eq!(first.offers(&keys).0.len(), keys.len());
        let offers = second.offers(&remaining);
        assert_eq!(offers.0.len(), 2);
        assert!(remaining.iter().all(|key| offers.contains(key)));
        Ok(())
    }

    #[tokio::test]
    async fn only_a_miss_can_rebuild_a_reduced_preview_from_a_live_source() -> Result<()> {
        let lua = Lua::new();
        Legacy::install(&lua)?;
        let operation = Operation::new(&lua)?;
        let table = operation.thumbnail.call::<Table>(input(&lua, 1627)?)?;
        let key = table.get::<String>("graphic")?;
        let png = graphic(&key).unwrap().png;
        let claim = || -> Result<ImageProofs> {
            let mut proofs = ImageProofs::default();
            proofs.data(&lua, &operation, Value::Table(table.clone()))?;
            Ok(proofs)
        };
        let source_id = match operation.claim(&table).unwrap() {
            Proof::Scaled(id, _) => id,
            _ => panic!(),
        };
        let mut hit = claim()?.offers(std::slice::from_ref(&key));
        assert!(hit.contains(&key));
        CACHE.lock().unwrap().evict(&key);
        hit.retain(&[]);
        assert!(hit.image(&key).await?.is_none());
        assert_eq!(source_id.strong_count(), 1);
        let cancelled = claim()?.offers(std::slice::from_ref(&key));
        assert_eq!(source_id.strong_count(), 2);
        drop(cancelled);
        assert_eq!(source_id.strong_count(), 1);
        let mut miss = claim()?.offers(std::slice::from_ref(&key));
        let transfer = miss.image(&key).await?.unwrap();
        assert_eq!(transfer.png, png);
        assert_eq!(transfer.source, source(&key));
        assert!(graphic(&key).is_none());
        miss.release(&key);
        assert_eq!(source_id.strong_count(), 1);
        SOURCES.lock().unwrap().retain(|(id, _)| id != &key);
        assert!(!claim()?.offers(std::slice::from_ref(&key)).contains(&key));
        Ok(())
    }

    #[test]
    fn saved_functions_neither_extend_grants_nor_keep_entries_alive() -> Result<()> {
        let lua = Lua::new();
        for (index, close) in [true, false].into_iter().enumerate() {
            let operation = Operation::new(&lua)?;
            let create = operation.thumbnail.clone();
            let source = input(&lua, 232 + index as u32)?;
            let item = create.call::<Table>(&source)?;
            let key = item.get::<String>("graphic")?;
            let png = Arc::downgrade(&graphic(&key).unwrap().png);
            if close {
                operation.close();
                assert!(operation.claim(&item).is_none());
                assert!(create.call::<Option<Table>>(&source)?.is_none());
            }
            drop(operation);
            CACHE.lock().unwrap().evict(&key);
            assert!(png.upgrade().is_none());
            assert!(create.call::<Option<Table>>(&source)?.is_none());
            assert!(graphic(&key).is_none());
        }
        Ok(())
    }

    #[test]
    fn a_received_key_cannot_substitute_pixels_for_a_verified_input() -> Result<()> {
        let lua = Lua::new();
        let operation = Operation::new(&lua)?;
        let source = input(&lua, 369)?;
        let picture = thumbnail(&lua, source.clone())?.unwrap();
        let key = picture.get::<String>("graphic")?;
        let original = export_image(&key).unwrap();
        let other = encode(&DynamicImage::new_rgb8(370, 13)).unwrap();
        original.header.install(other.png.as_bytes(), &[])?;
        assert_eq!(graphic(&key).unwrap().png, other.png);
        assert!(operation.claim(&picture).is_none());
        let verified = operation.thumbnail.call::<Table>(source)?;
        let offer = operation.claim(&verified).unwrap().pin().unwrap();
        assert_eq!(offer.entry.graphic.as_ref().unwrap().png, original.png);
        Ok(())
    }

    #[test]
    fn unconsumed_table_proofs_are_bounded_and_expire_on_eviction() -> Result<()> {
        let lua = Lua::new();
        let operation = Operation::new(&lua)?;
        let create = &operation.thumbnail;
        let source = input(&lua, 167)?;
        let first = create.call::<Table>(&source)?;
        for _ in 1..LIMIT {
            create.call::<Table>(&source)?;
        }
        let last = create.call::<Table>(&source)?;
        assert!(operation.claim(&first).is_none());
        let proof = operation.claim(&last).unwrap();
        let key = last.get::<String>("graphic")?;
        CACHE.lock().unwrap().evict(&key);
        let fresh = create.call::<Table>(source)?;
        assert!(proof.pin().is_none());
        assert!(operation.claim(&fresh).unwrap().pin().is_some());
        Ok(())
    }
}

#[cfg(test)]
mod pressure {
    use super::*;
    use image::{
        ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };

    fn input(seed: &mut u32, width: u32) -> Vec<u8> {
        let mut pixels = vec![0; width as usize * 1024 * 4];
        for byte in &mut pixels {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (*seed >> 24) as u8;
        }
        let mut png = Vec::new();
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, width, 1024, image::ExtendedColorType::Rgba8)
            .unwrap();
        png
    }

    #[test]
    fn retaining_a_page_does_not_displace_scaled_originals() -> Result<()> {
        if std::env::var_os("NAIVE_TEST_IMAGE_PRESSURE").is_none() {
            let output = std::process::Command::new(std::env::current_exe()?)
                .env("NAIVE_TEST_IMAGE_PRESSURE","1")
                .args(["--exact", "thumbnail::proof::pressure::retaining_a_page_does_not_displace_scaled_originals", "--nocapture"])
                .output()?;
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed")
            );
            return Ok(());
        }
        let lua = Lua::new();
        let operation = Operation::new(&lua)?;
        let create = &operation.thumbnail;
        let mut seed = 888;
        let other = Operation::new(&lua)?;
        let other_create = &other.thumbnail;
        let mut next_source = |width| -> Result<Table> {
            let data = lua.create_table()?;
            data.set("bytes", lua.create_string(input(&mut seed, width))?)?;
            Ok(data)
        };
        let mut keys = Vec::new();
        let mut scaled_proofs = ImageProofs::default();
        for _ in 0..9 {
            let scaled = create.call::<Table>(next_source(1600)?)?;
            assert!(matches!(operation.claim(&scaled), Some(Proof::Scaled(..))));
            let key = scaled.get::<String>("graphic")?;
            scaled_proofs
                .0
                .insert(key.clone(), operation.claim(&scaled).unwrap());
            keys.push(key);
        }
        let sources = || {
            SOURCES
                .lock()
                .unwrap()
                .iter()
                .map(|(_, src)| src.bytes.len())
                .sum::<usize>()
        };
        let before = sources();
        assert!(before > 56 << 20);
        let pins = scaled_proofs.offers(&keys);
        assert_eq!(pins.0.len(), 7);
        let held = || {
            SOURCES
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, s)| Arc::strong_count(s) > 1)
                .map(|(_, s)| s.bytes.len())
                .sum::<usize>()
        };
        let pinned = held();
        assert!(pinned <= SOURCE_BYTES - MAX_BYTES as usize);
        let first_source = next_source(1280)?;
        let mut page = vec![create.call::<Table>(&first_source)?];
        let second = other_create.call::<Table>(first_source)?;
        for _ in 1..5 {
            page.push(create.call(next_source(1280)?)?);
        }
        let first = page[0].get::<String>("graphic")?;
        assert!(graphic(&first).is_none());
        assert!(export_image(&first).is_none());
        let mut offers: Vec<_> = page
            .iter()
            .map(|t| operation.claim(t).unwrap().pin().unwrap())
            .collect();
        let sibling = other.claim(&second).unwrap().pin().unwrap();
        assert!(Arc::ptr_eq(&offers[0].entry, &sibling.entry));
        assert!(export_image(&first).is_none());
        offers[0] = sibling;
        for _ in 0..8 {
            let next = create.call::<Table>(next_source(1280)?)?;
            assert!(graphic(&next.get::<String>("graphic")?).is_some());
        }
        assert_eq!(sources(), before);
        for key in &keys {
            let (_, full) = original(key).unwrap();
            assert_eq!((full.width, full.height), (1600, 1024));
        }
        for (offer, table) in offers.iter().zip(&page) {
            assert_eq!(offer.entry.key, table.get::<String>("graphic")?);
            assert!(offer.entry.complete());
        }
        let extra = create.call::<Table>(next_source(1600)?)?;
        assert!(source(&extra.get::<String>("graphic")?).is_some());
        assert_eq!(held(), pinned);
        assert!(sources() <= SOURCE_BYTES);
        drop(pins);
        assert_eq!(held(), 0);
        eprintln!(
            "{pinned} source bytes pinned then released, {} offers survived, {} originals retained, {} source bytes",
            offers.len(),
            keys.len(),
            before
        );
        Ok(())
    }
}
