//! Bounded tracking of logical block accesses.

use crate::access::{AccessClock, AccessKind, AccessStats};
use crate::inode::InodeId;

/// Identifies a logical block independently of its physical location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockKey {
    inode: InodeId,
    index: usize,
}

impl BlockKey {
    /// Creates a logical block identifier.
    pub const fn new(inode: InodeId, index: usize) -> Self {
        Self { inode, index }
    }

    /// Returns the owning inode.
    pub const fn inode(&self) -> InodeId {
        self.inode
    }

    /// Returns the logical block index within the inode.
    pub const fn index(&self) -> usize {
        self.index
    }
}

/// A tracked logical block and its access history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessEntry {
    key: Option<BlockKey>,
    stats: AccessStats,
}

impl AccessEntry {
    /// Creates an empty tracking entry.
    pub const fn new() -> Self {
        Self {
            key: None,
            stats: AccessStats::new(),
        }
    }

    /// Returns the tracked logical block.
    pub const fn key(&self) -> Option<BlockKey> {
        self.key
    }

    /// Returns the access statistics.
    pub const fn stats(&self) -> &AccessStats {
        &self.stats
    }

    /// Returns whether the entry is empty.
    pub const fn is_empty(&self) -> bool {
        self.key.is_none()
    }

    /// Clears the entry and its access history.
    fn clear(&mut self) {
        *self = Self::new();
    }

    /// Assigns the entry to a logical block.
    fn assign(&mut self, key: BlockKey) {
        self.key = Some(key);
        self.stats.reset();
    }
}

impl Default for AccessEntry {
    fn default() -> Self {
        Self::new()
    }
}

/// Fixed-capacity logical block access tracker.
///
/// Storage is provided by the caller. When capacity is exhausted,
/// the least recently accessed entry is replaced.
pub struct AccessTracker<'a> {
    entries: &'a mut [AccessEntry],
    clock: AccessClock,
}

impl<'a> AccessTracker<'a> {
    /// Initializes a tracker with empty access history.
    pub fn new(entries: &'a mut [AccessEntry]) -> Self {
        entries.fill(AccessEntry::new());

        Self {
            entries,
            clock: AccessClock::new(),
        }
    }

    /// Returns the maximum number of tracked blocks.
    pub fn capacity(&self) -> usize {
        self.entries.len()
    }

    /// Returns the number of currently tracked blocks.
    pub fn len(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| !entry.is_empty())
            .count()
    }

    /// Returns whether no blocks are currently tracked.
    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(AccessEntry::is_empty)
    }

    /// Returns the current logical access clock.
    pub const fn clock(&self) -> &AccessClock {
        &self.clock
    }

    /// Returns the statistics for a tracked logical block.
    pub fn get(&self, key: BlockKey) -> Option<&AccessStats> {
        self.entries
            .iter()
            .find(|entry| entry.key() == Some(key))
            .map(AccessEntry::stats)
    }

    /// Iterates over occupied tracking entries.
    pub fn entries(&self) -> impl Iterator<Item = &AccessEntry> {
        self.entries.iter().filter(|entry| !entry.is_empty())
    }

    /// Records an access to a logical block.
    ///
    /// Returns the evicted block, if an existing entry was replaced.
    /// A tracker with zero capacity only advances its logical clock.
    pub fn record(&mut self, key: BlockKey, kind: AccessKind) -> Option<BlockKey> {
        let Some(index) = self.find_slot(key) else {
            self.clock.advance();
            return None;
        };

        let entry = &mut self.entries[index];

        let evicted = if entry.key() != Some(key) {
            let previous = entry.key();
            entry.assign(key);
            previous
        } else {
            None
        };

        entry.stats.record(kind, &mut self.clock);

        evicted
    }

    /// Removes the access history of a logical block.
    pub fn remove(&mut self, key: BlockKey) -> bool {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.key() == Some(key))
        else {
            return false;
        };

        entry.clear();

        true
    }

    /// Removes all access history associated with an inode.
    ///
    /// Returns the number of removed entries.
    pub fn remove_inode(&mut self, inode: InodeId) -> usize {
        let mut removed = 0;

        for entry in self.entries.iter_mut() {
            if entry.key().is_some_and(|key| key.inode() == inode) {
                entry.clear();
                removed += 1;
            }
        }

        removed
    }

    /// Clears all tracked entries and resets the logical clock.
    pub fn clear(&mut self) {
        self.entries.fill(AccessEntry::new());
        self.clock = AccessClock::new();
    }

    /// Finds an existing, empty or least recently accessed slot.
    fn find_slot(&self, key: BlockKey) -> Option<usize> {
        let mut empty = None;
        let mut oldest = None;
        let mut oldest_tick = u64::MAX;

        for (index, entry) in self.entries.iter().enumerate() {
            if entry.key() == Some(key) {
                return Some(index);
            }

            if entry.is_empty() {
                if empty.is_none() {
                    empty = Some(index);
                }

                continue;
            }

            let tick = entry.stats().last_access().unwrap_or(0);

            if oldest.is_none() || tick < oldest_tick {
                oldest = Some(index);
                oldest_tick = tick;
            }
        }

        empty.or(oldest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_key_identifies_logical_block() {
        let key = BlockKey::new(3, 7);

        assert_eq!(key.inode(), 3);
        assert_eq!(key.index(), 7);
    }

    #[test]
    fn entry_starts_empty() {
        let entry = AccessEntry::new();

        assert!(entry.is_empty());
        assert_eq!(entry.key(), None);
        assert_eq!(entry.stats(), &AccessStats::new());
    }

    #[test]
    fn default_entry_matches_new() {
        assert_eq!(AccessEntry::default(), AccessEntry::new());
    }

    #[test]
    fn tracker_starts_empty() {
        let mut entries = [AccessEntry::new(); 4];
        let tracker = AccessTracker::new(&mut entries);

        assert_eq!(tracker.capacity(), 4);
        assert_eq!(tracker.len(), 0);
        assert!(tracker.is_empty());
        assert_eq!(tracker.clock().now(), 0);
    }

    #[test]
    fn records_new_block() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        assert_eq!(tracker.record(key, AccessKind::Read), None);

        let stats = tracker.get(key).unwrap();

        assert_eq!(stats.reads(), 1);
        assert_eq!(stats.writes(), 0);
        assert_eq!(tracker.len(), 1);
        assert!(!tracker.is_empty());
    }

    #[test]
    fn updates_existing_block() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        tracker.record(key, AccessKind::Read);
        tracker.record(key, AccessKind::Read);
        tracker.record(key, AccessKind::Write);

        let stats = tracker.get(key).unwrap();

        assert_eq!(stats.reads(), 2);
        assert_eq!(stats.writes(), 1);
        assert_eq!(stats.last_read(), Some(2));
        assert_eq!(stats.last_write(), Some(3));
        assert_eq!(tracker.len(), 1);
    }

    #[test]
    fn distinguishes_blocks_within_inode() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Write);

        assert_eq!(tracker.get(first).unwrap().reads(), 1);
        assert_eq!(tracker.get(second).unwrap().writes(), 1);
        assert_eq!(tracker.len(), 2);
    }

    #[test]
    fn distinguishes_blocks_across_inodes() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(4, 0);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Write);

        assert_eq!(tracker.get(first).unwrap().reads(), 1);
        assert_eq!(tracker.get(second).unwrap().writes(), 1);
        assert_eq!(tracker.len(), 2);
    }

    #[test]
    fn returns_none_for_untracked_block() {
        let mut entries = [AccessEntry::new(); 4];
        let tracker = AccessTracker::new(&mut entries);

        assert_eq!(tracker.get(BlockKey::new(3, 0)), None);
    }

    #[test]
    fn uses_empty_slots_before_eviction() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);

        assert_eq!(tracker.record(first, AccessKind::Read), None);
        assert_eq!(tracker.record(second, AccessKind::Read), None);

        assert_eq!(tracker.len(), 2);
        assert!(tracker.get(first).is_some());
        assert!(tracker.get(second).is_some());
    }

    #[test]
    fn evicts_least_recently_accessed_block() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);
        let third = BlockKey::new(3, 2);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Read);

        assert_eq!(tracker.record(third, AccessKind::Read), Some(first));

        assert!(tracker.get(first).is_none());
        assert!(tracker.get(second).is_some());
        assert!(tracker.get(third).is_some());
        assert_eq!(tracker.len(), 2);
    }

    #[test]
    fn recent_access_prevents_eviction() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);
        let third = BlockKey::new(3, 2);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Read);
        tracker.record(first, AccessKind::Write);

        assert_eq!(tracker.record(third, AccessKind::Read), Some(second));

        assert!(tracker.get(first).is_some());
        assert!(tracker.get(second).is_none());
    }

    #[test]
    fn eviction_resets_statistics() {
        let mut entries = [AccessEntry::new(); 1];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);

        tracker.record(first, AccessKind::Read);
        tracker.record(first, AccessKind::Read);
        tracker.record(first, AccessKind::Write);

        tracker.record(second, AccessKind::Write);

        let stats = tracker.get(second).unwrap();

        assert_eq!(stats.reads(), 0);
        assert_eq!(stats.writes(), 1);
        assert_eq!(stats.last_read(), None);
        assert_eq!(stats.last_write(), Some(4));
    }

    #[test]
    fn removes_tracked_block() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        tracker.record(key, AccessKind::Read);

        assert!(tracker.remove(key));
        assert!(tracker.get(key).is_none());
        assert!(tracker.is_empty());
        assert!(!tracker.remove(key));
    }

    #[test]
    fn reuses_removed_slot() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);
        let third = BlockKey::new(3, 2);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Read);
        tracker.remove(first);

        assert_eq!(tracker.record(third, AccessKind::Write), None);

        assert!(tracker.get(second).is_some());
        assert!(tracker.get(third).is_some());
    }

    #[test]
    fn finds_existing_block_after_empty_slot() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);

        let first = BlockKey::new(3, 0);
        let second = BlockKey::new(3, 1);

        tracker.record(first, AccessKind::Read);
        tracker.record(second, AccessKind::Read);
        tracker.remove(first);

        tracker.record(second, AccessKind::Read);

        assert_eq!(tracker.len(), 1);
        assert_eq!(tracker.get(second).unwrap().reads(), 2);
    }

    #[test]
    fn removes_all_blocks_of_inode() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);

        tracker.record(BlockKey::new(3, 0), AccessKind::Read);
        tracker.record(BlockKey::new(3, 1), AccessKind::Write);
        tracker.record(BlockKey::new(4, 0), AccessKind::Read);

        assert_eq!(tracker.remove_inode(3), 2);
        assert_eq!(tracker.len(), 1);
        assert!(tracker.get(BlockKey::new(3, 0)).is_none());
        assert!(tracker.get(BlockKey::new(3, 1)).is_none());
        assert!(tracker.get(BlockKey::new(4, 0)).is_some());
    }

    #[test]
    fn reused_inode_does_not_inherit_history() {
        let mut entries = [AccessEntry::new(); 2];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        tracker.record(key, AccessKind::Read);
        tracker.record(key, AccessKind::Read);
        tracker.remove_inode(3);

        tracker.record(key, AccessKind::Write);

        let stats = tracker.get(key).unwrap();

        assert_eq!(stats.reads(), 0);
        assert_eq!(stats.writes(), 1);
    }

    #[test]
    fn iterates_only_occupied_entries() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);

        tracker.record(BlockKey::new(3, 0), AccessKind::Read);
        tracker.record(BlockKey::new(3, 1), AccessKind::Write);

        assert_eq!(tracker.entries().count(), 2);

        for entry in tracker.entries() {
            assert!(!entry.is_empty());
            assert!(entry.stats().is_accessed());
        }
    }

    #[test]
    fn clears_tracking_history() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);

        tracker.record(BlockKey::new(3, 0), AccessKind::Read);
        tracker.record(BlockKey::new(3, 1), AccessKind::Write);

        tracker.clear();

        assert!(tracker.is_empty());
        assert_eq!(tracker.clock().now(), 0);
        assert_eq!(tracker.capacity(), 4);
    }

    #[test]
    fn supports_zero_capacity() {
        let mut entries = [];
        let mut tracker = AccessTracker::new(&mut entries);

        let key = BlockKey::new(3, 0);

        assert_eq!(tracker.record(key, AccessKind::Read), None);
        assert_eq!(tracker.capacity(), 0);
        assert_eq!(tracker.clock().now(), 1);
        assert!(tracker.is_empty());
        assert!(tracker.get(key).is_none());
    }

    #[test]
    fn initialization_clears_previous_entries() {
        let mut entries = [AccessEntry::new(); 2];

        {
            let mut tracker = AccessTracker::new(&mut entries);

            tracker.record(BlockKey::new(3, 0), AccessKind::Read);
        }

        let tracker = AccessTracker::new(&mut entries);

        assert!(tracker.is_empty());
        assert_eq!(tracker.clock().now(), 0);
    }
}
