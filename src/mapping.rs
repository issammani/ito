//! Compact persistent logical block mappings.

use crate::block::BlockId;
use crate::block_ref::BlockRef;
use crate::encoding::Encoding;
use crate::packed::{HEADER_SIZE, UNIT_SIZE};

/// Serialized size of a block mapping.
pub const MAPPING_SIZE: usize = size_of::<u64>();

const ADDRESS_BITS: u32 = 44;
const OFFSET_BITS: u32 = 6;
const LENGTH_BITS: u32 = 12;

const OFFSET_SHIFT: u32 = ADDRESS_BITS;
const LENGTH_SHIFT: u32 = OFFSET_SHIFT + OFFSET_BITS;
const ENCODING_SHIFT: u32 = LENGTH_SHIFT + LENGTH_BITS;

const ADDRESS_MASK: u64 = (1 << ADDRESS_BITS) - 1;
const OFFSET_MASK: u64 = (1 << OFFSET_BITS) - 1;
const LENGTH_MASK: u64 = (1 << LENGTH_BITS) - 1;

/// Largest physical block address representable by a mapping.
pub const MAX_BLOCK_ADDRESS: BlockId = ADDRESS_MASK;

/// Compact representation of a logical block reference.
///
/// Zero represents an unallocated logical block.
/// Raw mappings contain only a physical address.
/// Compressed mappings additionally contain a payload offset,
/// length and encoding identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockMapping(u64);

impl BlockMapping {
    /// Creates an unallocated logical block mapping.
    pub const fn zero() -> Self {
        Self(0)
    }

    /// Creates a compact mapping from a physical block reference.
    pub fn new(reference: BlockRef) -> Option<Self> {
        let Some(address) = reference.address() else {
            return Some(Self::zero());
        };

        if address > MAX_BLOCK_ADDRESS {
            return None;
        }

        match reference.encoding() {
            Encoding::Zero => None,
            Encoding::Raw => Some(Self(address)),
            Encoding::Rle => {
                let offset = reference.offset();
                let length = reference.length();

                if offset < HEADER_SIZE
                    || !offset.is_multiple_of(UNIT_SIZE)
                    || length as u64 > LENGTH_MASK
                {
                    return None;
                }

                let units = (offset / UNIT_SIZE) as u64;

                if units > OFFSET_MASK {
                    return None;
                }

                Some(Self(
                    address
                        | (units << OFFSET_SHIFT)
                        | ((length as u64) << LENGTH_SHIFT)
                        | (u64::from(Encoding::Rle.id()) << ENCODING_SHIFT),
                ))
            }
        }
    }

    /// Returns whether the logical block has no physical storage.
    pub const fn is_zero(&self) -> bool {
        self.0 == 0
    }

    /// Reconstructs the physical block reference.
    pub fn reference(&self) -> Option<BlockRef> {
        if self.is_zero() {
            return Some(BlockRef::zero());
        }

        let address = self.0 & ADDRESS_MASK;

        let offset = ((self.0 >> OFFSET_SHIFT) & OFFSET_MASK) as usize * UNIT_SIZE;

        let length = ((self.0 >> LENGTH_SHIFT) & LENGTH_MASK) as u16;

        let encoding = Encoding::from_id((self.0 >> ENCODING_SHIFT) as u8)?;

        match encoding {
            Encoding::Zero => None,
            Encoding::Raw => {
                if offset != 0 || length != 0 {
                    return None;
                }

                BlockRef::raw(address)
            }
            Encoding::Rle => {
                if offset < HEADER_SIZE {
                    return None;
                }

                BlockRef::new(address, offset as u16, length, encoding)
            }
        }
    }

    /// Serializes the mapping into its on-disk representation.
    pub const fn encode(&self) -> [u8; MAPPING_SIZE] {
        self.0.to_le_bytes()
    }

    /// Decodes and validates a persistent block mapping.
    pub fn decode(bytes: &[u8; MAPPING_SIZE]) -> Option<Self> {
        let mapping = Self(u64::from_le_bytes(*bytes));

        mapping.reference()?;

        Some(mapping)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;

    #[test]
    fn mapping_layout_fits_u64() {
        assert_eq!(ENCODING_SHIFT + 2, u64::BITS);
        assert_eq!(MAPPING_SIZE, 8);

        assert_eq!((OFFSET_MASK + 1) as usize * UNIT_SIZE, BLOCK_SIZE);
    }

    #[test]
    fn creates_zero_mapping() {
        let mapping = BlockMapping::zero();

        assert!(mapping.is_zero());
        assert_eq!(mapping.encode(), [0; MAPPING_SIZE]);
        assert_eq!(mapping.reference(), Some(BlockRef::zero()));
    }

    #[test]
    fn preserves_raw_address_representation() {
        let reference = BlockRef::raw(42).unwrap();
        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.encode(), 42u64.to_le_bytes());
        assert_eq!(mapping.reference(), Some(reference));
        assert!(!mapping.is_zero());
    }

    #[test]
    fn creates_compressed_mapping() {
        let reference = BlockRef::new(42, HEADER_SIZE as u16, 32, Encoding::Rle).unwrap();

        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.reference(), Some(reference));
        assert!(!mapping.is_zero());
    }

    #[test]
    fn supports_maximum_address() {
        let reference = BlockRef::raw(MAX_BLOCK_ADDRESS).unwrap();
        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.reference(), Some(reference));
    }

    #[test]
    fn rejects_unrepresentable_address() {
        let reference = BlockRef::raw(MAX_BLOCK_ADDRESS + 1).unwrap();

        assert_eq!(BlockMapping::new(reference), None);
    }

    #[test]
    fn rejects_unaligned_payload_offset() {
        let reference = BlockRef::new(42, (HEADER_SIZE + 1) as u16, 32, Encoding::Rle).unwrap();

        assert_eq!(BlockMapping::new(reference), None);
    }

    #[test]
    fn rejects_payload_inside_page_header() {
        let reference = BlockRef::new(42, 0, 32, Encoding::Rle).unwrap();

        assert_eq!(BlockMapping::new(reference), None);
    }

    #[test]
    fn supports_payload_at_page_boundary() {
        let reference = BlockRef::new(
            42,
            (BLOCK_SIZE - UNIT_SIZE) as u16,
            UNIT_SIZE as u16,
            Encoding::Rle,
        )
        .unwrap();

        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.reference(), Some(reference));
    }

    #[test]
    fn supports_maximum_packed_payload() {
        let reference = BlockRef::new(
            MAX_BLOCK_ADDRESS,
            HEADER_SIZE as u16,
            (BLOCK_SIZE - HEADER_SIZE) as u16,
            Encoding::Rle,
        )
        .unwrap();

        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.reference(), Some(reference));
    }

    #[test]
    fn round_trips_serialized_mappings() {
        let references = [
            BlockRef::zero(),
            BlockRef::raw(42).unwrap(),
            BlockRef::new(43, 128, 32, Encoding::Rle).unwrap(),
            BlockRef::new(43, 192, 128, Encoding::Rle).unwrap(),
        ];

        for reference in references {
            let mapping = BlockMapping::new(reference).unwrap();
            let decoded = BlockMapping::decode(&mapping.encode());

            assert_eq!(decoded, Some(mapping));
            assert_eq!(decoded.unwrap().reference(), Some(reference));
        }
    }

    #[test]
    fn preserves_compressed_mapping_layout() {
        let reference = BlockRef::new(42, 128, 32, Encoding::Rle).unwrap();

        let mapping = BlockMapping::new(reference).unwrap();

        assert_eq!(mapping.encode(), [42, 0, 0, 0, 0, 32, 128, 128]);
    }

    #[test]
    fn rejects_unknown_encoding() {
        let value = 42 | (3u64 << ENCODING_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_noncanonical_zero_mapping() {
        let value = 42 | (u64::from(Encoding::Zero.id()) << ENCODING_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_raw_mapping_with_offset() {
        let value = 42 | (2u64 << OFFSET_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_raw_mapping_with_length() {
        let value = 42 | (32u64 << LENGTH_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_compressed_mapping_without_address() {
        let value = (2u64 << OFFSET_SHIFT)
            | (32u64 << LENGTH_SHIFT)
            | (u64::from(Encoding::Rle.id()) << ENCODING_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_compressed_mapping_without_payload() {
        let value = 42 | (2u64 << OFFSET_SHIFT) | (u64::from(Encoding::Rle.id()) << ENCODING_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }

    #[test]
    fn rejects_payload_extending_beyond_page() {
        let value = 42
            | (63u64 << OFFSET_SHIFT)
            | (128u64 << LENGTH_SHIFT)
            | (u64::from(Encoding::Rle.id()) << ENCODING_SHIFT);

        assert_eq!(BlockMapping::decode(&value.to_le_bytes()), None);
    }
}
