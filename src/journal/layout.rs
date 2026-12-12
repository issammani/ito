//! Physical journal layout and address validation.

use core::fmt;

use crate::block::{BLOCK_SIZE, BlockId};

/// Size of a journal entry descriptor in bytes.
const DESCRIPTOR_SIZE: usize = 16;

/// Number of blocks preceding the journal payload.
const HEADER_BLOCKS: u64 = 2;

/// Maximum number of entries in a transaction.
pub const MAX_ENTRIES: usize = BLOCK_SIZE / DESCRIPTOR_SIZE;

/// Errors encountered when constructing a journal layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    InvalidCapacity,
    DeviceTooSmall,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCapacity => {
                write!(f, "invalid journal capacity")
            }
            Self::DeviceTooSmall => {
                write!(f, "device too small for journal")
            }
        }
    }
}

impl core::error::Error for LayoutError {}

/// A contiguous journal region at the end of a block device.
///
/// The region consists of a control block, a descriptor block
/// and one payload block per transaction entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalLayout {
    start: BlockId,
    capacity: usize,
}

impl JournalLayout {
    /// Constructs a journal layout for the given device.
    ///
    /// At least two blocks must remain outside the journal.
    pub fn new(block_count: u64, capacity: usize) -> Result<Self, LayoutError> {
        if capacity == 0 || capacity > MAX_ENTRIES {
            return Err(LayoutError::InvalidCapacity);
        }

        let reserved = HEADER_BLOCKS + capacity as u64;

        let start = block_count
            .checked_sub(reserved)
            .filter(|&start| start >= 2)
            .ok_or(LayoutError::DeviceTooSmall)?;

        Ok(Self { start, capacity })
    }

    /// First physical block occupied by the journal.
    pub const fn start(&self) -> BlockId {
        self.start
    }

    /// Exclusive end of the journal region.
    pub const fn end(&self) -> BlockId {
        self.start + self.block_count()
    }

    /// Total number of reserved journal blocks.
    pub const fn block_count(&self) -> u64 {
        HEADER_BLOCKS + self.capacity as u64
    }

    /// Maximum number of staged physical blocks.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Address of the journal control block.
    pub const fn control(&self) -> BlockId {
        self.start
    }

    /// Address of the journal descriptor block.
    pub const fn descriptors(&self) -> BlockId {
        self.start + 1
    }

    /// Address of a journal payload block.
    pub const fn payload(&self, index: usize) -> Option<BlockId> {
        if index >= self.capacity {
            return None;
        }

        Some(self.start + HEADER_BLOCKS + index as u64)
    }

    /// Returns whether an address belongs to the journal.
    pub const fn contains(&self, id: BlockId) -> bool {
        id >= self.start && id < self.end()
    }

    /// Returns whether an address can be a transaction destination.
    ///
    /// The immutable superblock and journal region cannot be
    /// modified through ordinary transactions.
    pub const fn allows_target(&self, id: BlockId) -> bool {
        id > 0 && id < self.start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_at_end_of_device() {
        let layout = JournalLayout::new(128, 16).unwrap();

        assert_eq!(layout.start(), 110);
        assert_eq!(layout.end(), 128);
        assert_eq!(layout.block_count(), 18);
        assert_eq!(layout.capacity(), 16);
    }

    #[test]
    fn control_and_descriptors_are_distinct() {
        let layout = JournalLayout::new(128, 16).unwrap();

        assert_eq!(layout.control(), 110);
        assert_eq!(layout.descriptors(), 111);
    }

    #[test]
    fn payload_addresses_are_contiguous() {
        let layout = JournalLayout::new(128, 16).unwrap();

        for index in 0..16 {
            assert_eq!(layout.payload(index), Some(112 + index as u64));
        }
    }

    #[test]
    fn rejects_invalid_payload_index() {
        let layout = JournalLayout::new(128, 16).unwrap();

        assert_eq!(layout.payload(16), None);
        assert_eq!(layout.payload(usize::MAX), None);
    }

    #[test]
    fn detects_journal_addresses() {
        let layout = JournalLayout::new(128, 16).unwrap();

        assert!(!layout.contains(109));
        assert!(layout.contains(110));
        assert!(layout.contains(127));
        assert!(!layout.contains(128));
    }

    #[test]
    fn validates_transaction_targets() {
        let layout = JournalLayout::new(128, 16).unwrap();

        assert!(!layout.allows_target(0));
        assert!(layout.allows_target(1));
        assert!(layout.allows_target(109));
        assert!(!layout.allows_target(110));
        assert!(!layout.allows_target(128));
        assert!(!layout.allows_target(u64::MAX));
    }

    #[test]
    fn rejects_zero_capacity() {
        assert_eq!(
            JournalLayout::new(128, 0),
            Err(LayoutError::InvalidCapacity)
        );
    }

    #[test]
    fn rejects_excessive_capacity() {
        assert_eq!(
            JournalLayout::new(1024, MAX_ENTRIES + 1),
            Err(LayoutError::InvalidCapacity)
        );
    }

    #[test]
    fn accepts_maximum_capacity() {
        let layout = JournalLayout::new(1024, MAX_ENTRIES).unwrap();

        assert_eq!(layout.capacity(), 256);
        assert_eq!(layout.block_count(), 258);
        assert_eq!(layout.payload(255), Some(1023));
    }

    #[test]
    fn rejects_small_devices() {
        for block_count in 0..5 {
            assert_eq!(
                JournalLayout::new(block_count, 1),
                Err(LayoutError::DeviceTooSmall)
            );
        }
    }

    #[test]
    fn accepts_minimum_device_size() {
        let layout = JournalLayout::new(5, 1).unwrap();

        assert_eq!(layout.start(), 2);
        assert_eq!(layout.end(), 5);
        assert_eq!(layout.payload(0), Some(4));
    }

    #[test]
    fn handles_maximum_device_size() {
        let layout = JournalLayout::new(u64::MAX, 1).unwrap();

        assert_eq!(layout.end(), u64::MAX);
        assert_eq!(layout.payload(0), Some(u64::MAX - 1));
    }
}
