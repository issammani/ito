//! Fixed-capacity tracking of logical block relationships.

use crate::access::AccessClock;
use crate::inode::InodeId;
use crate::tracking::BlockKey;

use super::{BlockPair, LocalityEntry};

/// Tracks consecutive accesses to distinct logical blocks.
///
/// Storage is provided by the caller. When capacity is exhausted,
/// the least recently observed relationship is replaced.
pub struct LocalityTracker<'a> {
    entries: &'a mut [LocalityEntry],
    previous: Option<BlockKey>,
    clock: AccessClock,
}

impl<'a> LocalityTracker<'a> {
    /// Initializes a tracker with empty relationship history.
    pub fn new(entries: &'a mut [LocalityEntry]) -> Self {
        entries.fill(LocalityEntry::new());

        Self {
            entries,
            previous: None,
            clock: AccessClock::new(),
        }
    }

    /// Returns the maximum number of tracked relationships.
    pub fn capacity(&self) -> usize {
        self.entries.len()
    }

    /// Returns the number of tracked relationships.
    pub fn len(&self) -> usize {
        self.entries().count()
    }

    /// Returns whether no relationships are tracked.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the logical access clock.
    pub const fn clock(&self) -> &AccessClock {
        &self.clock
    }

    /// Returns an iterator over tracked relationships.
    pub fn entries(&self) -> impl Iterator<Item = &LocalityEntry> {
        self.entries.iter().filter(|entry| !entry.is_empty())
    }

    /// Returns the history associated with a block pair.
    pub fn get(&self, pair: BlockPair) -> Option<&LocalityEntry> {
        self.entries().find(|entry| entry.pair() == Some(pair))
    }

    /// Records a logical block access.
    pub fn record(&mut self, key: BlockKey) {
        self.clock.advance();

        let Some(previous) = self.previous.replace(key) else {
            return;
        };

        let Some(pair) = BlockPair::new(previous, key) else {
            return;
        };

        let tick = self.clock.now();

        if let Some(index) = self.find_slot(pair) {
            self.entries[index].record(pair, tick);
        }
    }

    /// Ends the current access sequence without clearing history.
    pub fn reset_sequence(&mut self) {
        self.previous = None;
    }

    /// Removes relationships involving the given inode.
    pub fn remove_inode(&mut self, inode: InodeId) -> usize {
        if self.previous.is_some_and(|key| key.inode() == inode) {
            self.reset_sequence();
        }

        let mut removed = 0;

        for entry in self.entries.iter_mut() {
            if entry.pair().is_some_and(|pair| pair.contains_inode(inode)) {
                *entry = LocalityEntry::new();
                removed += 1;
            }
        }

        removed
    }

    /// Clears all relationships and resets the logical clock.
    pub fn clear(&mut self) {
        self.entries.fill(LocalityEntry::new());
        self.previous = None;
        self.clock = AccessClock::new();
    }

    fn find_slot(&self, pair: BlockPair) -> Option<usize> {
        let mut empty = None;
        let mut oldest = None;

        for (index, entry) in self.entries.iter().enumerate() {
            if entry.pair() == Some(pair) {
                return Some(index);
            }

            if entry.is_empty() {
                if empty.is_none() {
                    empty = Some(index);
                }

                continue;
            }

            let tick = entry.last_access().unwrap_or(0);

            if oldest.is_none_or(|(_, oldest_tick)| tick < oldest_tick) {
                oldest = Some((index, tick));
            }
        }

        empty.or_else(|| oldest.map(|(index, _)| index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: BlockKey = BlockKey::new(3, 0);
    const B: BlockKey = BlockKey::new(3, 1);
    const C: BlockKey = BlockKey::new(4, 0);

    fn pair(a: BlockKey, b: BlockKey) -> BlockPair {
        BlockPair::new(a, b).unwrap()
    }

    #[test]
    fn tracks_consecutive_accesses() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.record(B);
        tracker.record(A);

        assert_eq!(tracker.len(), 1);
        assert_eq!(tracker.get(pair(A, B)).unwrap().count(), 2);
    }

    #[test]
    fn ignores_repeated_accesses_to_same_block() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.record(A);
        tracker.record(A);

        assert!(tracker.is_empty());
        assert_eq!(tracker.clock().now(), 3);
    }

    #[test]
    fn tracks_distinct_relationships() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        for key in [A, B, C, A] {
            tracker.record(key);
        }

        assert_eq!(tracker.len(), 3);
        assert_eq!(tracker.get(pair(A, B)).unwrap().count(), 1);
        assert_eq!(tracker.get(pair(B, C)).unwrap().count(), 1);
        assert_eq!(tracker.get(pair(A, C)).unwrap().count(), 1);
    }

    #[test]
    fn evicts_oldest_relationship() {
        let mut entries = [LocalityEntry::new(); 2];
        let mut tracker = LocalityTracker::new(&mut entries);

        for key in [A, B, C, A] {
            tracker.record(key);
        }

        assert_eq!(tracker.len(), 2);
        assert!(tracker.get(pair(A, B)).is_none());
        assert!(tracker.get(pair(B, C)).is_some());
        assert!(tracker.get(pair(A, C)).is_some());
    }

    #[test]
    fn supports_zero_capacity() {
        let mut entries = [];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.record(B);

        assert!(tracker.is_empty());
        assert_eq!(tracker.capacity(), 0);
        assert_eq!(tracker.clock().now(), 2);
    }

    #[test]
    fn removes_relationships_by_inode() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        for key in [A, B, C, A] {
            tracker.record(key);
        }

        assert_eq!(tracker.remove_inode(4), 2);
        assert_eq!(tracker.len(), 1);
        assert!(tracker.get(pair(A, B)).is_some());
    }

    #[test]
    fn removes_previous_block_when_inode_is_deleted() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.remove_inode(A.inode());
        tracker.record(C);

        assert!(tracker.is_empty());
    }

    #[test]
    fn resets_sequence_without_losing_history() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.record(B);
        tracker.reset_sequence();
        tracker.record(C);

        assert_eq!(tracker.len(), 1);
        assert!(tracker.get(pair(B, C)).is_none());
    }

    #[test]
    fn clears_all_history() {
        let mut entries = [LocalityEntry::new(); 4];
        let mut tracker = LocalityTracker::new(&mut entries);

        tracker.record(A);
        tracker.record(B);
        tracker.clear();

        assert!(tracker.is_empty());
        assert_eq!(tracker.clock().now(), 0);

        tracker.record(C);

        assert!(tracker.is_empty());
    }
}
