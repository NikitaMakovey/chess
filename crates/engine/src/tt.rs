//! Transposition table.
//!
//! A fixed-size, power-of-two array of single-entry buckets indexed by the
//! low bits of the Zobrist key; the full key is stored to verify a hit.
//! An entry is 16 bytes (key, move, score, depth, bound, age).
//!
//! Replacement: a slot is overwritten when it is empty, holds the same
//! position, was written by an older search (age), or the new entry was
//! searched at least as deep (replace-by-depth-or-age).
//!
//! Mate scores are stored relative to the node (distance from the node to
//! the mate) instead of the root, so they stay correct when the position is
//! reached at a different ply: see [`score_to_tt`] / [`score_from_tt`].

use chess_core::Move;

use crate::search::{Bound, MATE_BOUND};

/// One table slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Full Zobrist key (0 = empty slot).
    pub key: u64,
    /// Best (or refutation) move, `Move::NULL` if none.
    pub mv: Move,
    /// Score, node-relative for mates.
    pub score: i16,
    /// Remaining depth the score was searched to.
    pub depth: u8,
    /// Kind of bound the score is.
    pub bound: Bound,
    /// Search generation that wrote the entry.
    pub age: u8,
}

/// Default table size in megabytes.
pub const DEFAULT_TT_MB: usize = 16;

/// The transposition table.
#[derive(Clone, Debug)]
pub(crate) struct TranspositionTable {
    entries: Vec<Entry>,
    mask: usize,
    age: u8,
}

impl TranspositionTable {
    /// A table of at most `mb` megabytes (rounded down to a power-of-two
    /// number of entries; at least one entry).
    pub fn new(mb: usize) -> TranspositionTable {
        let bytes = mb.saturating_mul(1024 * 1024);
        let wanted = (bytes / size_of::<Entry>()).max(1);
        // Largest power of two <= wanted.
        let len = 1usize << (usize::BITS - 1 - wanted.leading_zeros());
        TranspositionTable {
            entries: vec![Entry::default(); len],
            mask: len - 1,
            age: 0,
        }
    }

    /// Empties the table.
    pub fn clear(&mut self) {
        self.entries.fill(Entry::default());
        self.age = 0;
    }

    /// Starts a new search generation (older entries become replaceable).
    pub fn new_search(&mut self) {
        self.age = self.age.wrapping_add(1);
    }

    #[inline]
    fn index(&self, key: u64) -> usize {
        // Truncation is intended: only the low bits select the slot.
        (key as usize) & self.mask
    }

    /// The entry for `key`, if present.
    #[inline]
    pub fn probe(&self, key: u64) -> Option<Entry> {
        self.entries
            .get(self.index(key))
            .copied()
            .filter(|e| e.key == key && e.bound != Bound::None)
    }

    /// Stores a search result. `score` must already be converted with
    /// [`score_to_tt`].
    #[inline]
    pub fn store(&mut self, key: u64, mv: Move, score: i32, depth: i32, bound: Bound) {
        let age = self.age;
        let i = self.index(key);
        let Some(slot) = self.entries.get_mut(i) else {
            return;
        };
        let depth = depth.clamp(0, i32::from(u8::MAX)) as u8;
        let replace =
            slot.bound == Bound::None || slot.key == key || slot.age != age || depth >= slot.depth;
        if !replace {
            return;
        }
        // Keep the old move if this result has none for the same position.
        let mv = if mv.is_null() && slot.key == key {
            slot.mv
        } else {
            mv
        };
        *slot = Entry {
            key,
            mv,
            score: score.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            depth,
            bound,
            age,
        };
    }
}

/// Converts a root-relative score at `ply` into a node-relative one.
#[inline]
pub(crate) fn score_to_tt(score: i32, ply: usize) -> i32 {
    let ply = ply as i32;
    if score >= MATE_BOUND {
        score + ply
    } else if score <= -MATE_BOUND {
        score - ply
    } else {
        score
    }
}

/// Converts a node-relative score read at `ply` back to root-relative.
#[inline]
pub(crate) fn score_from_tt(score: i32, ply: usize) -> i32 {
    let ply = ply as i32;
    if score >= MATE_BOUND {
        score - ply
    } else if score <= -MATE_BOUND {
        score + ply
    } else {
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::MATE;

    #[test]
    fn entry_is_16_bytes_and_size_is_power_of_two() {
        assert_eq!(size_of::<Entry>(), 16);
        let tt = TranspositionTable::new(1);
        assert_eq!(tt.entries.len(), 1 << 16);
        assert_eq!(TranspositionTable::new(0).entries.len(), 1);
    }

    #[test]
    fn mate_scores_round_trip() {
        let s = MATE - 7;
        assert_eq!(score_from_tt(score_to_tt(s, 3), 3), s);
        // Stored at ply 3 (mate 4 plies below the node), read at ply 5.
        assert_eq!(score_from_tt(score_to_tt(s, 3), 5), MATE - 9);
        assert_eq!(score_from_tt(score_to_tt(-s, 2), 2), -s);
        assert_eq!(score_to_tt(150, 9), 150);
    }

    #[test]
    fn replace_by_depth_or_age() {
        let mut tt = TranspositionTable::new(0);
        tt.store(1, Move::NULL, 10, 5, Bound::Exact);
        tt.store(2, Move::NULL, 20, 3, Bound::Exact);
        assert_eq!(tt.probe(1).map(|e| e.score), Some(10), "shallower kept out");
        tt.new_search();
        tt.store(2, Move::NULL, 20, 3, Bound::Exact);
        assert_eq!(
            tt.probe(2).map(|e| e.score),
            Some(20),
            "older entry replaced"
        );
        assert!(tt.probe(1).is_none());
    }
}
