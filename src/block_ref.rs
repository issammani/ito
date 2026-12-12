//! Physical representations of logical blocks.

use crate::block::{BLOCK_SIZE, BlockId};
use crate::encoding::Encoding;

/// Serialized size of a physical block reference.
pub const BLOCK_REF_SIZE: usize = 16;

/// Describes the physical representation of a logical block.
///
/// A zero block has no physical storage. Raw blocks occupy
/// an entire physical block. Compressed blocks may occupy
/// a region within a physical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRef {
    address: BlockId,
    offset: u16,
    length: u16,
    encoding: Encoding,
}

impl BlockRef {
    /// Creates a reference to a zero-filled logical block.
    pub const fn zero() -> Self {
        Self {
            address: 0,
            offset: 0,
            length: 0,
            encoding: Encoding::Zero,
        }
    }

    /// Creates a reference to an uncompressed physical block.
    pub fn raw(address: BlockId) -> Option<Self> {
        Self::new(address, 0, BLOCK_SIZE as u16, Encoding::Raw)
    }

    /// Creates and validates a physical block reference.
    ///
    /// Device bounds and allocation ownership must be
    /// validated separately by the storage layer.
    pub fn new(address: BlockId, offset: u16, length: u16, encoding: Encoding) -> Option<Self> {
        let valid = match encoding {
            Encoding::Zero => address == 0 && offset == 0 && length == 0,
            Encoding::Raw => address != 0 && offset == 0 && usize::from(length) == BLOCK_SIZE,
            Encoding::Rle => {
                address != 0
                    && length != 0
                    && length.is_multiple_of(2)
                    && usize::from(length) < BLOCK_SIZE
                    && usize::from(offset) + usize::from(length) <= BLOCK_SIZE
            }
        };

        if !valid {
            return None;
        }

        Some(Self {
            address,
            offset,
            length,
            encoding,
        })
    }

    /// Returns the physical block address, if one is required.
    pub const fn address(&self) -> Option<BlockId> {
        if self.address == 0 {
            None
        } else {
            Some(self.address)
        }
    }

    /// Returns the payload offset within the physical block.
    pub const fn offset(&self) -> usize {
        self.offset as usize
    }

    /// Returns the encoded payload length.
    pub const fn length(&self) -> usize {
        self.length as usize
    }

    /// Returns the end of the payload within the physical block.
    pub const fn end(&self) -> usize {
        self.offset() + self.length()
    }

    /// Returns the encoding of the logical block.
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Returns whether the logical block requires physical storage.
    pub const fn is_zero(&self) -> bool {
        matches!(self.encoding, Encoding::Zero)
    }

    /// Returns whether two references occupy overlapping storage.
    pub fn overlaps(&self, other: &Self) -> bool {
        if self.is_zero() || other.is_zero() || self.address != other.address {
            return false;
        }

        self.offset() < other.end() && other.offset() < self.end()
    }

    /// Serializes the reference into its on-disk representation.
    pub fn encode(&self) -> [u8; BLOCK_REF_SIZE] {
        let mut bytes = [0; BLOCK_REF_SIZE];

        bytes[..8].copy_from_slice(&self.address.to_le_bytes());
        bytes[8..10].copy_from_slice(&self.offset.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.length.to_le_bytes());
        bytes[12] = self.encoding.id();

        bytes
    }

    /// Decodes and validates a serialized block reference.
    ///
    /// Reserved bytes must be zero.
    pub fn decode(bytes: &[u8; BLOCK_REF_SIZE]) -> Option<Self> {
        if bytes[13..].iter().any(|&byte| byte != 0) {
            return None;
        }

        let address = BlockId::from_le_bytes(bytes[..8].try_into().ok()?);

        let offset = u16::from_le_bytes(bytes[8..10].try_into().ok()?);

        let length = u16::from_le_bytes(bytes[10..12].try_into().ok()?);

        let encoding = Encoding::from_id(bytes[12])?;

        Self::new(address, offset, length, encoding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_zero_reference() {
        let reference = BlockRef::zero();

        assert_eq!(reference.address(), None);
        assert_eq!(reference.offset(), 0);
        assert_eq!(reference.length(), 0);
        assert_eq!(reference.encoding(), Encoding::Zero);
        assert!(reference.is_zero());
    }

    #[test]
    fn creates_raw_reference() {
        let reference = BlockRef::raw(42).unwrap();

        assert_eq!(reference.address(), Some(42));
        assert_eq!(reference.offset(), 0);
        assert_eq!(reference.length(), BLOCK_SIZE);
        assert_eq!(reference.end(), BLOCK_SIZE);
        assert_eq!(reference.encoding(), Encoding::Raw);
        assert!(!reference.is_zero());
    }

    #[test]
    fn creates_compressed_reference() {
        let reference = BlockRef::new(42, 128, 32, Encoding::Rle).unwrap();

        assert_eq!(reference.address(), Some(42));
        assert_eq!(reference.offset(), 128);
        assert_eq!(reference.length(), 32);
        assert_eq!(reference.end(), 160);
        assert_eq!(reference.encoding(), Encoding::Rle);
    }

    #[test]
    fn rejects_invalid_zero_references() {
        assert_eq!(BlockRef::new(1, 0, 0, Encoding::Zero), None);

        assert_eq!(BlockRef::new(0, 1, 0, Encoding::Zero), None);

        assert_eq!(BlockRef::new(0, 0, 1, Encoding::Zero), None);
    }

    #[test]
    fn rejects_invalid_raw_references() {
        assert_eq!(BlockRef::raw(0), None);

        assert_eq!(BlockRef::new(42, 1, BLOCK_SIZE as u16, Encoding::Raw), None);

        assert_eq!(BlockRef::new(42, 0, 32, Encoding::Raw), None);
    }

    #[test]
    fn rejects_invalid_compressed_references() {
        for (address, offset, length) in [
            (0, 0, 32),
            (42, 0, 0),
            (42, 0, 31),
            (42, 0, BLOCK_SIZE as u16),
            (42, BLOCK_SIZE as u16, 32),
            (42, u16::MAX, u16::MAX),
        ] {
            assert_eq!(BlockRef::new(address, offset, length, Encoding::Rle), None);
        }
    }

    #[test]
    fn supports_payload_at_block_boundary() {
        let reference = BlockRef::new(42, (BLOCK_SIZE - 32) as u16, 32, Encoding::Rle).unwrap();

        assert_eq!(reference.end(), BLOCK_SIZE);
    }

    #[test]
    fn detects_overlapping_references() {
        let first = BlockRef::new(42, 0, 64, Encoding::Rle).unwrap();

        let second = BlockRef::new(42, 32, 64, Encoding::Rle).unwrap();

        assert!(first.overlaps(&second));
        assert!(second.overlaps(&first));
        assert!(first.overlaps(&first));
    }

    #[test]
    fn supports_adjacent_references() {
        let first = BlockRef::new(42, 0, 64, Encoding::Rle).unwrap();

        let second = BlockRef::new(42, 64, 32, Encoding::Rle).unwrap();

        assert!(!first.overlaps(&second));
        assert!(!second.overlaps(&first));
    }

    #[test]
    fn detects_raw_and_compressed_overlap() {
        let raw = BlockRef::raw(42).unwrap();

        let compressed = BlockRef::new(42, 128, 32, Encoding::Rle).unwrap();

        assert!(raw.overlaps(&compressed));
        assert!(compressed.overlaps(&raw));
    }

    #[test]
    fn ignores_references_to_different_blocks() {
        let first = BlockRef::raw(42).unwrap();
        let second = BlockRef::raw(43).unwrap();

        assert!(!first.overlaps(&second));
    }

    #[test]
    fn zero_references_never_overlap() {
        let zero = BlockRef::zero();
        let raw = BlockRef::raw(42).unwrap();

        assert!(!zero.overlaps(&zero));
        assert!(!zero.overlaps(&raw));
        assert!(!raw.overlaps(&zero));
    }

    #[test]
    fn round_trips_references() {
        let references = [
            BlockRef::zero(),
            BlockRef::raw(42).unwrap(),
            BlockRef::new(43, 128, 32, Encoding::Rle).unwrap(),
        ];

        for reference in references {
            assert_eq!(BlockRef::decode(&reference.encode()), Some(reference));
        }
    }

    #[test]
    fn preserves_on_disk_representation() {
        let reference = BlockRef::new(0x0807_0605_0403_0201, 128, 32, Encoding::Rle).unwrap();

        assert_eq!(
            reference.encode(),
            [1, 2, 3, 4, 5, 6, 7, 8, 128, 0, 32, 0, 2, 0, 0, 0,]
        );
    }

    #[test]
    fn rejects_unknown_encoding() {
        let mut bytes = BlockRef::raw(42).unwrap().encode();

        bytes[12] = u8::MAX;

        assert_eq!(BlockRef::decode(&bytes), None);
    }

    #[test]
    fn rejects_nonzero_reserved_bytes() {
        let original = BlockRef::raw(42).unwrap().encode();

        for index in 13..BLOCK_REF_SIZE {
            let mut bytes = original;

            bytes[index] = 1;

            assert_eq!(BlockRef::decode(&bytes), None);
        }
    }

    #[test]
    fn rejects_malformed_serialized_reference() {
        let mut bytes = BlockRef::raw(42).unwrap().encode();

        bytes[8] = 1;

        assert_eq!(BlockRef::decode(&bytes), None);
    }
}
