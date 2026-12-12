//! Bounded transaction staging storage.

use crate::block::{BLOCK_SIZE, Block, BlockId};
use crate::journal::JournalEntry;

/// Storage for one staged physical block.
pub struct StagedBlock {
    target: BlockId,
    block: Block,
}

impl StagedBlock {
    /// Constructs an empty staging slot.
    pub const fn new() -> Self {
        Self {
            target: 0,
            block: [0; BLOCK_SIZE],
        }
    }
}

impl Default for StagedBlock {
    fn default() -> Self {
        Self::new()
    }
}

/// Caller-provided storage for pending physical block replacements.
pub(super) struct Staging<'a> {
    slots: &'a mut [StagedBlock],
    len: usize,
}

impl<'a> Staging<'a> {
    pub(super) fn new(slots: &'a mut [StagedBlock]) -> Self {
        Self { slots, len: 0 }
    }

    pub(super) const fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub(super) const fn len(&self) -> usize {
        self.len
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
    }

    pub(super) fn get(&self, target: BlockId) -> Option<&Block> {
        self.slots[..self.len]
            .iter()
            .find(|slot| slot.target == target)
            .map(|slot| &slot.block)
    }

    /// Stages a replacement, reusing an existing slot when possible.
    ///
    /// Returns false if no additional slot is available.
    pub(super) fn write(&mut self, target: BlockId, block: &Block) -> bool {
        if let Some(slot) = self.slots[..self.len]
            .iter_mut()
            .find(|slot| slot.target == target)
        {
            slot.block.copy_from_slice(block);
            return true;
        }

        let Some(slot) = self.slots.get_mut(self.len) else {
            return false;
        };

        slot.target = target;
        slot.block.copy_from_slice(block);

        self.len += 1;

        true
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = JournalEntry<'_>> {
        self.slots[..self.len]
            .iter()
            .map(|slot| JournalEntry::new(slot.target, &slot.block))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_empty() {
        let mut slots = [const { StagedBlock::new() }; 4];
        let staging = Staging::new(&mut slots);

        assert_eq!(staging.len(), 0);
        assert_eq!(staging.capacity(), 4);
        assert!(staging.get(1).is_none());
    }

    #[test]
    fn stages_block_contents() {
        let mut slots = [const { StagedBlock::new() }; 4];
        let mut staging = Staging::new(&mut slots);
        let block = [42; BLOCK_SIZE];

        assert!(staging.write(1, &block));

        assert_eq!(staging.len(), 1);
        assert_eq!(staging.get(1), Some(&block));
    }

    #[test]
    fn stages_distinct_blocks() {
        let mut slots = [const { StagedBlock::new() }; 4];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));
        assert!(staging.write(2, &[84; BLOCK_SIZE]));

        assert_eq!(staging.len(), 2);
        assert_eq!(staging.get(1), Some(&[42; BLOCK_SIZE]));
        assert_eq!(staging.get(2), Some(&[84; BLOCK_SIZE]));
    }

    #[test]
    fn repeated_write_reuses_slot() {
        let mut slots = [const { StagedBlock::new() }; 1];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));
        assert!(staging.write(1, &[84; BLOCK_SIZE]));

        assert_eq!(staging.len(), 1);
        assert_eq!(staging.get(1), Some(&[84; BLOCK_SIZE]));
    }

    #[test]
    fn rejects_capacity_overflow() {
        let mut slots = [const { StagedBlock::new() }; 1];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));
        assert!(!staging.write(2, &[84; BLOCK_SIZE]));

        assert_eq!(staging.len(), 1);
        assert_eq!(staging.get(1), Some(&[42; BLOCK_SIZE]));
        assert!(staging.get(2).is_none());
    }

    #[test]
    fn clearing_discards_staged_entries() {
        let mut slots = [const { StagedBlock::new() }; 2];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));

        staging.clear();

        assert_eq!(staging.len(), 0);
        assert!(staging.get(1).is_none());
        assert_eq!(staging.entries().count(), 0);
    }

    #[test]
    fn cleared_slots_can_be_reused() {
        let mut slots = [const { StagedBlock::new() }; 1];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));

        staging.clear();

        assert!(staging.write(2, &[84; BLOCK_SIZE]));

        assert!(staging.get(1).is_none());
        assert_eq!(staging.get(2), Some(&[84; BLOCK_SIZE]));
    }

    #[test]
    fn exposes_journal_entries() {
        let mut slots = [const { StagedBlock::new() }; 2];
        let mut staging = Staging::new(&mut slots);

        assert!(staging.write(1, &[42; BLOCK_SIZE]));
        assert!(staging.write(2, &[84; BLOCK_SIZE]));

        let mut entries = staging.entries();

        let first = entries.next().unwrap();
        assert_eq!(first.target(), 1);
        assert_eq!(first.block(), &[42; BLOCK_SIZE]);

        let second = entries.next().unwrap();
        assert_eq!(second.target(), 2);
        assert_eq!(second.block(), &[84; BLOCK_SIZE]);

        assert!(entries.next().is_none());
    }
}
