use super::{Arc, CACHE_BYTES, Entry, VecDeque};
use std::sync::Weak;

const RETAINED_BYTES: usize = 16 << 20;
const MAX_ENTRIES: usize = 128;
pub(super) const MAX_OFFERS: usize = 64;
const ADMISSION_BYTES: usize = 9 << 20;

struct Slot {
    public: bool,
    entry: Arc<Entry>,
    offer: Weak<()>,
    generation: Arc<()>,
}

impl Slot {
    fn held(&self) -> bool {
        self.offer.strong_count() != 0
    }
}

#[derive(Default)]
pub(super) struct Cache {
    hot: VecDeque<Slot>,
    retained: VecDeque<Slot>,
}

pub(super) struct Offer {
    pub(super) entry: Arc<Entry>,
    _hold: Arc<()>,
}

impl Cache {
    pub(super) fn peek(&self, key: &str) -> Option<&Entry> {
        self.hot
            .iter()
            .find(|s| s.entry.key == key)
            .map(|s| s.entry.as_ref())
    }

    pub(super) fn touch(&mut self, key: &str) -> Option<Arc<Entry>> {
        let index = self.hot.iter().position(|s| s.entry.key == key)?;
        let slot = self.hot.remove(index)?;
        let entry = Arc::clone(&slot.entry);
        self.hot.push_back(slot);
        Some(entry)
    }

    pub(super) fn exportable(&self, key: &str) -> bool {
        self.hot
            .iter()
            .any(|slot| slot.public && slot.entry.key == key && slot.entry.graphic.is_some())
    }

    pub(super) fn generation(&self, entry: &Arc<Entry>) -> Option<Weak<()>> {
        self.hot
            .iter()
            .find(|s| Arc::ptr_eq(entry, &s.entry))
            .map(|s| Arc::downgrade(&s.generation))
    }

    pub(super) fn hot(&self, generation: &Weak<()>) -> Option<Arc<Entry>> {
        let id = generation.upgrade()?;
        self.hot
            .iter()
            .find(|s| Arc::ptr_eq(&s.generation, &id))
            .map(|s| Arc::clone(&s.entry))
    }

    pub(super) fn acquire(&mut self, key: &str, scoped: bool) -> Option<Arc<Entry>> {
        if let Some(index) = self
            .hot
            .iter()
            .position(|s| s.entry.key == key && (!scoped || s.entry.local))
        {
            let slot = self.hot.remove(index)?;
            let entry = Arc::clone(&slot.entry);
            self.hot.push_back(slot);
            return Some(entry);
        }
        let index = self
            .retained
            .iter()
            .position(|s| s.entry.key == key && s.entry.local)?;
        let entry = Arc::clone(&self.retained[index].entry);
        let needed = entry.bytes()
            + if self.retained[index].held() {
                ADMISSION_BYTES
            } else {
                0
            };
        if self.hot_has_room(needed) {
            let mut slot = self.retained.remove(index)?;
            slot.generation = Arc::new(());
            self.push_hot(slot);
        }
        Some(entry)
    }

    pub(super) fn admit(&mut self, entry: Arc<Entry>, scoped: bool) -> Arc<Entry> {
        if let Some(hit) = self.acquire(&entry.key, scoped) {
            return hit;
        }
        self.insert(Arc::clone(&entry), scoped);
        entry
    }

    fn bytes(slots: &VecDeque<Slot>) -> usize {
        slots.iter().map(|s| s.entry.bytes()).sum()
    }

    fn hot_has_room(&self, needed: usize) -> bool {
        let held: usize = self
            .hot
            .iter()
            .filter(|s| s.held())
            .map(|s| s.entry.bytes())
            .sum();
        held + needed <= CACHE_BYTES
    }

    fn spill(&mut self, slot: Slot) {
        if !slot.entry.local || !slot.entry.complete() || Arc::weak_count(&slot.entry) == 0 {
            return;
        }
        if self.reserve(slot.entry.bytes()) {
            self.retained.push_back(slot);
        }
    }

    fn prune_retained(&mut self) {
        self.retained
            .retain(|s| s.held() || Arc::weak_count(&s.entry) > 0);
    }

    fn reserve(&mut self, cost: usize) -> bool {
        self.prune_retained();
        let mut bytes = Self::bytes(&self.retained) + cost;
        let held: usize = self
            .retained
            .iter()
            .filter(|s| s.held())
            .map(|s| s.entry.bytes())
            .sum();
        if held + cost > RETAINED_BYTES {
            return false;
        }
        while bytes > RETAINED_BYTES || self.retained.len() >= MAX_ENTRIES {
            let Some(index) = self.retained.iter().position(|s| !s.held()) else {
                return false;
            };
            bytes -= self.retained.remove(index).unwrap().entry.bytes();
        }
        true
    }

    pub(super) fn insert(&mut self, entry: Arc<Entry>, scoped: bool) {
        if self
            .hot
            .iter()
            .chain(&self.retained)
            .any(|s| s.entry.key == entry.key && s.held())
        {
            return;
        }
        self.hot.retain(|s| s.entry.key != entry.key);
        self.retained.retain(|s| s.entry.key != entry.key);
        self.push_hot(Slot {
            public: !scoped,
            entry,
            offer: Weak::new(),
            generation: Arc::new(()),
        });
    }

    fn push_hot(&mut self, incoming: Slot) {
        let mut bytes = Self::bytes(&self.hot) + incoming.entry.bytes();
        while bytes > CACHE_BYTES || self.hot.len() >= MAX_ENTRIES {
            let Some(index) = self.hot.iter().position(|s| !s.held()) else {
                return;
            };
            let slot = self.hot.remove(index).unwrap();
            bytes -= slot.entry.bytes();
            self.spill(slot);
        }
        self.hot.push_back(incoming);
    }

    pub(super) fn offer(&mut self, proof: &Weak<Entry>) -> Option<Offer> {
        let entry = proof.upgrade()?;
        self.prune_retained();
        let same = |s: &Slot| Arc::ptr_eq(&s.entry, &entry);
        if self
            .hot
            .iter()
            .chain(&self.retained)
            .map(|s| s.offer.strong_count())
            .sum::<usize>()
            >= MAX_OFFERS
        {
            return None;
        }
        let slot = if let Some(index) = self.hot.iter().position(same) {
            if self.hot[index].held() || self.hot_has_room(entry.bytes() + ADMISSION_BYTES) {
                &mut self.hot[index]
            } else {
                if !self.reserve(entry.bytes()) {
                    return None;
                }
                self.retained.push_back(self.hot.remove(index)?);
                self.retained.back_mut()?
            }
        } else {
            self.retained.iter_mut().find(|s| same(s))?
        };
        let hold = slot.offer.upgrade().unwrap_or_else(|| {
            let hold = Arc::new(());
            slot.offer = Arc::downgrade(&hold);
            hold
        });
        Some(Offer { entry, _hold: hold })
    }

    #[cfg(test)]
    pub(super) fn evict(&mut self, key: &str) {
        self.hot.retain(|s| s.entry.key != key);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Graphic;
    use super::*;
    use std::collections::HashSet;

    fn insert(cache: &mut Cache, id: usize, bytes: usize) -> Weak<Entry> {
        let entry = Arc::new(Entry {
            local: true,
            key: id.to_string(),
            original: (1440, 1080),
            size: (1, 1),
            rgba: String::new(),
            graphic: Some(Graphic {
                width: 1440,
                height: 1080,
                png: "x".repeat(bytes).into(),
            }),
        });
        let proof = Arc::downgrade(&entry);
        cache.insert(entry, true);
        assert!(cache.peek(&id.to_string()).is_some());
        assert!(Cache::bytes(&cache.hot) <= CACHE_BYTES);
        assert!(Cache::bytes(&cache.retained) <= RETAINED_BYTES);
        assert!(cache.hot.len() <= MAX_ENTRIES);
        assert!(cache.retained.len() <= MAX_ENTRIES);
        let mut unique = HashSet::new();
        for slot in cache.hot.iter().chain(&cache.retained) {
            assert!(unique.insert(slot.entry.key.as_str()));
        }
        proof
    }

    #[test]
    fn a_global_hit_on_held_bytes_is_hot_and_keeps_the_original_offer() {
        let mut cache = Cache::default();
        let proof = insert(&mut cache, 0, 7 << 20);
        for i in 1..5 {
            insert(&mut cache, i, 7 << 20);
        }
        let pinned = cache.offer(&proof).unwrap();
        let same = cache.acquire("0", false).unwrap();
        assert!(Arc::ptr_eq(&pinned.entry, &same));
        assert!(cache.peek("0").is_some());
        assert!(!cache.exportable("0"));
        for i in 5..15 {
            insert(&mut cache, i, ADMISSION_BYTES);
        }
        assert!(cache.peek("0").is_some());
        drop(pinned);
    }

    #[test]
    fn a_retained_offer_waits_for_pin_capacity_and_keeps_both_guards() {
        let mut cache = Cache::default();
        let proofs: Vec<_> = (0..5).map(|i| insert(&mut cache, i, 7 << 20)).collect();
        let pinned = cache.offer(&proofs[0]).unwrap();
        let mut blockers: Vec<_> = proofs[1..4]
            .iter()
            .map(|p| cache.offer(p).unwrap())
            .collect();
        let hit = cache.acquire("0", false).unwrap();
        assert!(Arc::ptr_eq(&pinned.entry, &hit));
        assert!(cache.peek("0").is_none());
        assert_eq!(Cache::bytes(&cache.retained), 7 << 20);
        let sibling = cache.offer(&proofs[0]).unwrap();
        assert!(Arc::ptr_eq(&pinned._hold, &sibling._hold));
        insert(&mut cache, 5, ADMISSION_BYTES);
        assert!(cache.peek("0").is_none());
        assert!(
            cache
                .retained
                .iter()
                .any(|s| Arc::ptr_eq(&s.entry, &hit) && s.held())
        );

        blockers.pop();
        let promoted = cache.acquire("0", false).unwrap();
        assert!(Arc::ptr_eq(&promoted, &hit));
        assert!(cache.peek("0").is_some());
        assert!(!cache.exportable("0"));
        assert!(!cache.retained.iter().any(|s| Arc::ptr_eq(&s.entry, &hit)));
        let slot = cache
            .hot
            .iter()
            .find(|s| Arc::ptr_eq(&s.entry, &hit))
            .unwrap();
        assert_eq!(slot.offer.strong_count(), 2);
        assert!(Arc::ptr_eq(&slot.offer.upgrade().unwrap(), &pinned._hold));
        drop(pinned);
        insert(&mut cache, 6, ADMISSION_BYTES);
        assert!(cache.peek("0").is_some());
        drop(sibling);
        assert!(
            !cache
                .hot
                .iter()
                .find(|s| Arc::ptr_eq(&s.entry, &hit))
                .unwrap()
                .held()
        );
    }

    #[test]
    fn hits_preserve_the_original_visibility_in_both_tiers() {
        let mut cache = Cache::default();
        let private = insert(&mut cache, 0, 7 << 20);
        for _ in 0..2 {
            cache.acquire("0", false).unwrap();
            assert!(!cache.exportable("0"));
        }
        let public = insert(&mut cache, 1, 7 << 20);
        cache.insert(public.upgrade().unwrap(), false);
        for i in 2..6 {
            insert(&mut cache, i, 7 << 20);
        }
        assert!(cache.peek("0").is_none() && cache.peek("1").is_none());
        assert!(Arc::ptr_eq(
            &private.upgrade().unwrap(),
            &cache.acquire("0", false).unwrap()
        ));
        assert!(!cache.exportable("0"));
        assert!(Arc::ptr_eq(
            &public.upgrade().unwrap(),
            &cache.acquire("1", true).unwrap()
        ));
        assert!(cache.exportable("1"));
    }

    #[test]
    fn repeated_hits_keep_the_offer_alive_without_making_it_exportable() {
        fn keys(slots: &VecDeque<Slot>) -> Vec<&str> {
            slots.iter().map(|s| s.entry.key.as_str()).collect()
        }

        let mut cache = Cache::default();
        let proof = insert(&mut cache, 0, 7 << 20);
        let mut pressure: Vec<_> = (1..5).map(|i| insert(&mut cache, i, 7 << 20)).collect();
        let pinned = cache.offer(&proof).unwrap();
        for i in 5..15 {
            let hit = cache.acquire("0", false).unwrap();
            assert!(Arc::ptr_eq(&hit, &pinned.entry));
            assert!(!cache.exportable("0"));
            pressure.push(insert(&mut cache, i, ADMISSION_BYTES));
        }
        assert_eq!(keys(&cache.hot), ["13", "0", "14"]);
        let slot = &cache.hot[1];
        assert!(Arc::ptr_eq(&slot.entry, &pinned.entry));
        assert_eq!(slot.offer.strong_count(), 1);
        drop(pinned);
        assert_eq!(slot.offer.strong_count(), 0);

        pressure.push(insert(&mut cache, 15, ADMISSION_BYTES));
        assert_eq!(keys(&cache.hot), ["0", "14", "15"]);
        assert_eq!(keys(&cache.retained), ["13"]);
        assert!(!cache.exportable("0"));

        pressure.push(insert(&mut cache, 16, ADMISSION_BYTES));
        assert_eq!(keys(&cache.hot), ["14", "15", "16"]);
        assert_eq!(keys(&cache.retained), ["13", "0"]);
        assert_eq!(Cache::bytes(&cache.retained), RETAINED_BYTES);
        assert!(Weak::ptr_eq(
            &proof,
            &Arc::downgrade(&cache.retained[1].entry)
        ));

        pressure.push(insert(&mut cache, 17, ADMISSION_BYTES));
        assert_eq!(keys(&cache.hot), ["15", "16", "17"]);
        assert_eq!(keys(&cache.retained), ["0", "14"]);
        assert_eq!(Cache::bytes(&cache.retained), RETAINED_BYTES);
        assert!(proof.upgrade().is_some());

        pressure.push(insert(&mut cache, 18, ADMISSION_BYTES));
        assert_eq!(keys(&cache.hot), ["16", "17", "18"]);
        assert_eq!(keys(&cache.retained), ["15"]);
        assert!(proof.upgrade().is_none());
    }

    #[test]
    fn dead_references_leave_before_the_oldest_valid_entry() {
        let mut cache = Cache::default();
        let mut proofs: Vec<_> = (0..6).map(|i| insert(&mut cache, i, 7 << 20)).collect();
        assert_eq!(cache.retained.len(), 2);
        proofs[1] = Weak::new();
        insert(&mut cache, 6, 7 << 20);
        assert_eq!(Cache::bytes(&cache.retained), 14 << 20);
        assert!(cache.offer(&proofs[0]).is_some());
        assert!(cache.offer(&proofs[2]).is_some());
    }

    #[test]
    fn entry_pressure_preserves_pins_without_weak_references_until_release() {
        let mut cache = Cache::default();
        let mut proofs: Vec<_> = (0..2 * MAX_ENTRIES)
            .map(|i| insert(&mut cache, i, 400))
            .collect();
        let pinned = cache.offer(&proofs[0]).unwrap();
        proofs[0] = Weak::new();
        proofs[MAX_ENTRIES - 1] = Weak::new();

        insert(&mut cache, 2 * MAX_ENTRIES, 400);
        assert_eq!(cache.retained.len(), MAX_ENTRIES);
        assert_eq!(Cache::bytes(&cache.retained), MAX_ENTRIES * 400);
        assert!(Arc::ptr_eq(&cache.retained[0].entry, &pinned.entry));
        assert!(cache.offer(&proofs[1]).is_some());
        assert!(cache.offer(&proofs[MAX_ENTRIES]).is_some());

        drop(pinned);
        insert(&mut cache, 2 * MAX_ENTRIES + 1, 400);
        assert_eq!(cache.retained.len(), MAX_ENTRIES);
        assert!(cache.retained.iter().all(|s| s.entry.key != "0"));
        assert!(cache.offer(&proofs[1]).is_some());
        assert!(cache.offer(&proofs[MAX_ENTRIES + 1]).is_some());
    }

    #[test]
    fn pending_offers_keep_their_pixels_without_blocking_new_admissions() {
        let mut cache = Cache::default();
        let page: Vec<_> = (0..5).map(|i| insert(&mut cache, i, 7_035_164)).collect();
        assert!(cache.peek("0").is_none());
        let mut offers: Vec<_> = page
            .iter()
            .map(|proof| cache.offer(proof).unwrap())
            .collect();
        assert!(cache.peek("0").is_none());
        let sibling = cache.offer(&page[0]).unwrap();
        assert!(Arc::ptr_eq(&sibling.entry, &offers[0].entry));
        drop(offers.remove(0));
        offers.insert(0, sibling);
        for i in 5..37 {
            insert(&mut cache, i, ADMISSION_BYTES);
        }
        for (offer, proof) in offers.iter().zip(&page) {
            assert!(Arc::ptr_eq(&offer.entry, &proof.upgrade().unwrap()));
        }
        offers.clear();
        let pressure: Vec<_> = (37..48).map(|i| insert(&mut cache, i, 7_035_164)).collect();
        assert!(cache.offer(pressure.last().unwrap()).is_some());
        for proof in page {
            assert!(cache.offer(&proof).is_none());
        }
    }

    #[test]
    fn shared_offers_count_individually_but_charge_a_single_retained_payload() {
        let mut cache = Cache::default();
        let proof = insert(&mut cache, 0, 7 << 20);
        for i in 1..5 {
            insert(&mut cache, i, 7 << 20);
        }
        assert!(cache.peek("0").is_none());
        let mut guards = vec![cache.offer(&proof).unwrap()];
        let second = cache.offer(&proof).expect("a second authorized offer");
        assert!(Arc::ptr_eq(&guards[0].entry, &second.entry));
        guards.push(second);
        for _ in 2..MAX_OFFERS {
            guards.push(cache.offer(&proof).unwrap());
        }
        assert!(cache.offer(&proof).is_none());
        assert_eq!(Cache::bytes(&cache.retained), 7 << 20);
        let last = guards.pop().unwrap();
        drop(guards);
        let pressure: Vec<_> = (6..16).map(|i| insert(&mut cache, i, 7 << 20)).collect();
        assert!(Arc::ptr_eq(
            &last.entry,
            &cache.offer(&proof).unwrap().entry
        ));
        drop(last);
        for i in 16..20 {
            insert(&mut cache, i, 7 << 20);
        }
        assert!(pressure[0].upgrade().is_none());
        assert!(cache.offer(&proof).is_none());
    }

    #[test]
    fn stale_proofs_cannot_pin_replacements_or_grow_the_queue() {
        let mut cache = Cache::default();
        let old = insert(&mut cache, 0, 400);
        let handle = old.upgrade().unwrap();
        let proofs: Vec<_> = (1..=512).map(|i| insert(&mut cache, i, 400)).collect();
        assert_eq!(cache.retained.len(), MAX_ENTRIES);
        assert_eq!(cache.hot.len(), MAX_ENTRIES);
        let new = insert(&mut cache, 0, 400);
        assert!(cache.offer(&old).is_none());
        assert_ne!(Arc::as_ptr(&handle), new.as_ptr());
        let mut pins: Vec<_> = proofs.iter().rev().filter_map(|p| cache.offer(p)).collect();
        assert_eq!(pins.len(), MAX_OFFERS);
        assert!(cache.offer(&new).is_none());
        pins.pop();
        assert!(cache.offer(&new).is_some());
        for i in 600..900 {
            insert(&mut cache, i, 400);
        }
    }
}
