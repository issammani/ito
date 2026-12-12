//! Journal entries and persistent descriptors.

use crate::block::{Block, BlockId};
use crate::journal::checksum;

const ADDRESS_SIZE: usize = 8;
const CHECKSUM_SIZE: usize = 4;
const RESERVED_SIZE: usize = 4;

const CHECKSUM_END: usize = ADDRESS_SIZE + CHECKSUM_SIZE;

pub(super) const DESCRIPTOR_SIZE: usize = CHECKSUM_END + RESERVED_SIZE;

/// A physical block replacement belonging to a transaction.
#[derive(Debug, Clone, Copy)]
pub struct JournalEntry<'a> {
    target: BlockId,
    block: &'a Block,
}

impl<'a> JournalEntry<'a> {
    /// Constructs a physical block replacement.
    pub const fn new(target: BlockId, block: &'a Block) -> Self {
        Self { target, block }
    }

    /// Destination physical block address.
    pub const fn target(&self) -> BlockId {
        self.target
    }

    /// Replacement physical block contents.
    pub const fn block(&self) -> &'a Block {
        self.block
    }

    pub(super) fn descriptor(&self) -> Descriptor {
        Descriptor {
            target: self.target,
            checksum: checksum(self.block),
        }
    }
}

/// Persistent description of a journal payload block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Descriptor {
    target: BlockId,
    checksum: u32,
}

impl Descriptor {
    pub(super) const fn target(&self) -> BlockId {
        self.target
    }

    pub(super) fn matches(&self, block: &Block) -> bool {
        self.checksum == checksum(block)
    }

    pub(super) fn encode(&self) -> [u8; DESCRIPTOR_SIZE] {
        let mut bytes = [0; DESCRIPTOR_SIZE];

        bytes[..ADDRESS_SIZE].copy_from_slice(&self.target.to_le_bytes());

        bytes[ADDRESS_SIZE..CHECKSUM_END].copy_from_slice(&self.checksum.to_le_bytes());

        bytes
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != DESCRIPTOR_SIZE {
            return None;
        }

        if bytes[CHECKSUM_END..].iter().any(|&byte| byte != 0) {
            return None;
        }

        let target = u64::from_le_bytes(bytes[..ADDRESS_SIZE].try_into().ok()?);

        let checksum = u32::from_le_bytes(bytes[ADDRESS_SIZE..CHECKSUM_END].try_into().ok()?);

        Some(Self { target, checksum })
    }

    pub(super) fn read(block: &Block, index: usize) -> Option<Self> {
        let start = index.checked_mul(DESCRIPTOR_SIZE)?;
        let end = start.checked_add(DESCRIPTOR_SIZE)?;

        Self::decode(block.get(start..end)?)
    }

    pub(super) fn write(&self, block: &mut Block, index: usize) {
        let start = index * DESCRIPTOR_SIZE;

        block[start..start + DESCRIPTOR_SIZE].copy_from_slice(&self.encode());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;

    #[test]
    fn entry_preserves_target_and_contents() {
        let block = [42; BLOCK_SIZE];
        let entry = JournalEntry::new(17, &block);

        assert_eq!(entry.target(), 17);
        assert_eq!(entry.block(), &block);
    }

    #[test]
    fn descriptor_round_trip() {
        let block = [42; BLOCK_SIZE];
        let descriptor = JournalEntry::new(17, &block).descriptor();

        assert_eq!(Descriptor::decode(&descriptor.encode()), Some(descriptor));
    }

    #[test]
    fn descriptor_validates_payload() {
        let block = [42; BLOCK_SIZE];
        let descriptor = JournalEntry::new(17, &block).descriptor();

        assert!(descriptor.matches(&block));
        assert!(!descriptor.matches(&[43; BLOCK_SIZE]));
    }

    #[test]
    fn descriptor_uses_little_endian_addresses() {
        let block = [0; BLOCK_SIZE];
        let descriptor = JournalEntry::new(0x1234, &block).descriptor();
        let bytes = descriptor.encode();

        assert_eq!(bytes[0], 0x34);
        assert_eq!(bytes[1], 0x12);
    }

    #[test]
    fn rejects_invalid_descriptor_size() {
        assert_eq!(Descriptor::decode(&[0; DESCRIPTOR_SIZE - 1]), None);
    }

    #[test]
    fn rejects_nonzero_reserved_bytes() {
        let block = [0; BLOCK_SIZE];
        let mut bytes = JournalEntry::new(17, &block).descriptor().encode();

        bytes[DESCRIPTOR_SIZE - 1] = 1;

        assert_eq!(Descriptor::decode(&bytes), None);
    }

    #[test]
    fn descriptors_share_a_block() {
        let block = [42; BLOCK_SIZE];
        let first = JournalEntry::new(17, &block).descriptor();
        let second = JournalEntry::new(18, &block).descriptor();

        let mut descriptors = [0; BLOCK_SIZE];

        first.write(&mut descriptors, 0);
        second.write(&mut descriptors, 1);

        assert_eq!(Descriptor::read(&descriptors, 0), Some(first));
        assert_eq!(Descriptor::read(&descriptors, 1), Some(second));
    }

    #[test]
    fn rejects_out_of_bounds_descriptor() {
        let block = [0; BLOCK_SIZE];

        assert_eq!(Descriptor::read(&block, BLOCK_SIZE / DESCRIPTOR_SIZE), None);

        assert_eq!(Descriptor::read(&block, usize::MAX), None);
    }
}
