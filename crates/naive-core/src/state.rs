//! Durable session metadata, anchors, and lock traits shared across core, client, protocol, and store.
use std::{
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

use crate::{ContextWindow, ConversationRef, Segment, Settings, Summary, Uuid};

/// Shared session metadata projected across persistence, client commands, and wire summaries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Absent when the session runs in the project itself.
    #[serde(default, with = "crate::path::option")]
    pub project: Option<PathBuf>,
    #[serde(default)]
    pub title: Option<String>,
    /// Where the session is in the user's workflow. Lua chooses the names and
    /// what they mean.
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    /// Selected provider for the next submission, including a pending switch.
    #[serde(default)]
    pub backend: Option<String>,
    /// Choices made for this session. The rest follow the defaults.
    #[serde(default)]
    pub options: Settings,
    #[serde(default)]
    pub conversation: Option<ConversationRef>,
}

/// A position in an append-only turn. Item zero is the prompt. Offset zero
/// marks the heading, followed by one-based byte offsets in the item's text.
/// Rows without text, such as gaps and images, use `Anchor::before`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub turn: usize,
    pub item: usize,
    /// The same number on every system, whatever the size of its pointers.
    pub offset: u64,
}

impl Anchor {
    const DISPLAY: usize = 1 << (usize::BITS - 2);

    pub fn is_display(self) -> bool {
        self.item & Self::DISPLAY != 0
    }

    /// SQLite stores a 45-bit byte position and a 16-bit row index below this flag.
    const FILLER: u64 = 1 << 61;
    const FILLER_ROWS: u32 = 16;

    /// The offset after everything in an item, and the last one SQLite can keep.
    pub const END: u64 = i64::MAX as u64;

    /// The offset of a row without text. It comes before this byte and after
    /// all the earlier ones, so it never takes the place of any text. Values
    /// that do not fit stop at the last one.
    pub fn before(byte: usize, row: usize) -> u64 {
        let byte = (byte as u64).min((Self::FILLER - 1) >> Self::FILLER_ROWS);
        let row = (row as u64).min((1 << Self::FILLER_ROWS) - 1);
        Self::FILLER | byte << Self::FILLER_ROWS | row
    }

    /// Whether this is the position of a row without text.
    pub fn is_filler(self) -> bool {
        self.offset & !(Self::FILLER - 1) == Self::FILLER
    }

    /// Whether this is the heading or a byte of the text.
    pub fn is_text(self) -> bool {
        self.offset < Self::FILLER
    }

    /// Reading order.
    fn key(self) -> (usize, usize, u64, bool, u64) {
        let (byte, row) = if self.is_filler() {
            let place = self.offset & (Self::FILLER - 1);
            let rows = (1 << Self::FILLER_ROWS) - 1;
            (place >> Self::FILLER_ROWS, place & rows)
        } else {
            (self.offset, 0)
        };
        (self.turn, self.item, byte, !self.is_filler(), row)
    }
}

impl Ord for Anchor {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Anchor {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct SavedState {
    /// Deleted sessions leave an empty slot. The index is local to this client.
    /// The store maps it to a durable ID.
    pub sessions: Vec<SavedSession>,
    pub active: Option<usize>,
    pub previous: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SavedSession {
    pub uuid: Uuid,
    pub parent_uuid: Option<Uuid>,
    pub directory: PathBuf,
    pub meta: SessionMeta,
    /// The directory is not ready. Until then it names the project.
    pub pending: bool,
    pub draft: String,
    pub previous_conversations: Vec<Segment>,
    pub provider_options: BTreeMap<String, Settings>,
    pub anchor: Option<Anchor>,
    pub anchor_item_id: Option<String>,
    /// Finished turns across every client.
    pub activity: usize,
    pub summary: Summary,
    pub anchor_window: Option<usize>,
    pub updated_at: i64,
    pub context: Option<ContextWindow>,
    pub deleted: bool,
}

impl Deref for SavedSession {
    type Target = SessionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl DerefMut for SavedSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

/// Sessions whose turns are still held by an agent process from a previous
/// workspace stay read-only until that turn ends or this workspace adopts it.
pub trait SessionLocks {
    /// A host still has a turn for this session, even between workspaces.
    fn reserved(&self, uuid: Uuid) -> bool;
    /// This workspace adopted the surviving turn for this session.
    fn adopt(&self, uuid: Uuid);
    /// Whether any session still has an un-adopted turn reservation.
    fn has_reserved(&self) -> bool;
    /// Re-check all tracked reservations and clear any that have ended.
    fn refresh_reserved(&self);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_without_text_sort_between_the_bytes_around_them() {
        let at = |item, offset| Anchor {
            turn: 0,
            item,
            offset,
        };
        let last_byte = ((Anchor::FILLER - 1) >> Anchor::FILLER_ROWS).min(usize::MAX as u64);
        let sorted = [
            at(1, 0),
            at(1, Anchor::before(1, 0)),
            at(1, Anchor::before(1, 999)),
            at(1, 1),
            at(1, 34),
            at(1, Anchor::before(35, 0)),
            at(1, 35),
            at(1, last_byte - 1),
            at(1, Anchor::before(usize::MAX, 0)),
            at(1, Anchor::before(usize::MAX, usize::MAX)),
            at(1, last_byte),
            at(1, Anchor::FILLER - 1),
            at(1, Anchor::FILLER << 1),
            at(1, Anchor::END - 1),
            at(1, Anchor::END),
            at(2, 0),
            at(2, Anchor::END),
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(a.cmp(b), i.cmp(&j), "{a:?} {b:?}");
                assert_eq!(a.cmp(b).is_eq(), a == b);
            }
        }
        let fillers = sorted.iter().filter(|at| at.is_filler());
        assert_eq!(fillers.count(), 5);
        assert!(at(1, 0).is_text() && at(1, last_byte).is_text());
        assert!(!at(1, Anchor::END).is_text() && !at(1, Anchor::END).is_filler());
    }

    /// These numbers are in the database of the user, on any system.
    #[test]
    fn rows_without_text_keep_their_order_and_number_in_a_long_text() {
        assert_eq!(Anchor::before(1, 7), 0x2000_0000_0001_0007);
        assert_eq!(Anchor::before(8193, 0), 0x2000_0000_2001_0000);
        assert_eq!(Anchor::before((1 << 20) + 1, 999), 0x2000_0010_0001_03e7);
        assert_eq!(Anchor::END, 0x7fff_ffff_ffff_ffff);
        let at = |offset| Anchor {
            turn: 0,
            item: 1,
            offset,
        };
        for start in [8 << 10, 1 << 20, (1 << 31) + 1] {
            let places: Vec<_> = (start..start + 4)
                .flat_map(|byte| {
                    let gap = [0, 1, 999].map(|row| at(Anchor::before(byte, row)));
                    gap.into_iter().chain([at(byte as u64)])
                })
                .collect();
            assert!(places.is_sorted_by(|a, b| a < b), "{places:x?}");
            for (i, place) in places.iter().enumerate() {
                assert_eq!(places.partition_point(|row| row <= place), i + 1);
            }
        }
    }
}
