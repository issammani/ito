//! Representation of logical block relationships.

use crate::inode::InodeId;
use crate::tracking::BlockKey;

/// An unordered pair of distinct logical blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockPair {
    first: BlockKey,
    second: BlockKey,
}

impl BlockPair {
    /// Creates a canonical pair of distinct logical blocks.
    pub fn new(first: BlockKey, second: BlockKey) -> Option<Self> {
        if first == second {
            return None;
        }

        let first_key = (first.inode(), first.index());
        let second_key = (second.inode(), second.index());

        if first_key < second_key {
            Some(Self { first, second })
        } else {
            Some(Self {
                first: second,
                second: first,
            })
        }
    }

    /// Returns the first block in canonical order.
    pub const fn first(&self) -> BlockKey {
        self.first
    }

    /// Returns the second block in canonical order.
    pub const fn second(&self) -> BlockKey {
        self.second
    }

    /// Returns whether either block belongs to the given inode.
    pub fn contains_inode(&self, inode: InodeId) -> bool {
        self.first.inode() == inode || self.second.inode() == inode
    }
}

/// A tracked relationship between two logical blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalityEntry {
    pair: Option<BlockPair>,
    count: u64,
    last_access: u64,
}

impl LocalityEntry {
    /// Creates an empty relationship entry.
    pub const fn new() -> Self {
        Self {
            pair: None,
            count: 0,
            last_access: 0,
        }
    }

    /// Returns the tracked block pair.
    pub const fn pair(&self) -> Option<BlockPair> {
        self.pair
    }

    /// Returns the number of observed transitions.
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// Returns the logical time of the latest observation.
    pub const fn last_access(&self) -> Option<u64> {
        if self.pair.is_some() {
            Some(self.last_access)
        } else {
            None
        }
    }

    /// Returns whether the entry is empty.
    pub const fn is_empty(&self) -> bool {
        self.pair.is_none()
    }

    pub(super) fn record(&mut self, pair: BlockPair, tick: u64) {
        if self.pair != Some(pair) {
            self.pair = Some(pair);
            self.count = 0;
        }

        self.count = self.count.saturating_add(1);
        self.last_access = tick;
    }
}

impl Default for LocalityEntry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_identical_blocks() {
        let key = BlockKey::new(3, 0);

        assert!(BlockPair::new(key, key).is_none());
    }

    #[test]
    fn canonicalizes_block_order() {
        let a = BlockKey::new(3, 0);
        let b = BlockKey::new(3, 1);

        assert_eq!(BlockPair::new(a, b), BlockPair::new(b, a));

        let pair = BlockPair::new(b, a).unwrap();

        assert_eq!(pair.first(), a);
        assert_eq!(pair.second(), b);
    }

    #[test]
    fn supports_relationships_between_inodes() {
        let a = BlockKey::new(3, 10);
        let b = BlockKey::new(4, 0);
        let pair = BlockPair::new(a, b).unwrap();

        assert!(pair.contains_inode(3));
        assert!(pair.contains_inode(4));
        assert!(!pair.contains_inode(5));
    }

    #[test]
    fn initializes_empty_entry() {
        let entry = LocalityEntry::new();

        assert!(entry.is_empty());
        assert_eq!(entry.pair(), None);
        assert_eq!(entry.count(), 0);
        assert_eq!(entry.last_access(), None);
    }

    #[test]
    fn accumulates_observations() {
        let pair = BlockPair::new(BlockKey::new(3, 0), BlockKey::new(3, 1)).unwrap();

        let mut entry = LocalityEntry::new();

        entry.record(pair, 1);
        entry.record(pair, 4);

        assert_eq!(entry.pair(), Some(pair));
        assert_eq!(entry.count(), 2);
        assert_eq!(entry.last_access(), Some(4));
    }

    #[test]
    fn replacing_pair_resets_count() {
        let a = BlockKey::new(3, 0);
        let b = BlockKey::new(3, 1);
        let c = BlockKey::new(3, 2);

        let first = BlockPair::new(a, b).unwrap();
        let second = BlockPair::new(b, c).unwrap();

        let mut entry = LocalityEntry::new();

        entry.record(first, 1);
        entry.record(first, 2);
        entry.record(second, 3);

        assert_eq!(entry.pair(), Some(second));
        assert_eq!(entry.count(), 1);
        assert_eq!(entry.last_access(), Some(3));
    }

    #[test]
    fn observation_count_saturates() {
        let pair = BlockPair::new(BlockKey::new(3, 0), BlockKey::new(3, 1)).unwrap();

        let mut entry = LocalityEntry {
            pair: Some(pair),
            count: u64::MAX,
            last_access: 1,
        };

        entry.record(pair, 2);

        assert_eq!(entry.count(), u64::MAX);
        assert_eq!(entry.last_access(), Some(2));
    }
}
