//! Packed physical storage for encoded logical blocks.

use core::fmt;

use crate::block::{BLOCK_SIZE, Block};

/// Signature identifying a packed physical page.
const MAGIC: [u8; 4] = *b"ITOP";

/// Size of a packed page allocation unit.
pub const UNIT_SIZE: usize = 64;

/// Size of the packed page metadata.
pub const HEADER_SIZE: usize = 128;

/// Number of bytes available for encoded payloads.
pub const PAYLOAD_CAPACITY: usize = BLOCK_SIZE - HEADER_SIZE;

/// Number of allocation units within a packed page.
pub const UNIT_COUNT: usize = PAYLOAD_CAPACITY / UNIT_SIZE;

/// Size of an allocation table entry.
const ENTRY_SIZE: usize = size_of::<u16>();

/// Marks an unused allocation unit.
const FREE: u16 = 0;

/// Marks a continuation of an existing allocation.
const CONTINUATION: u16 = u16::MAX;

/// Error returned by a packed storage operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedError {
    /// The packed page contains invalid metadata.
    InvalidPage,
    /// The supplied payload has an invalid size.
    InvalidSize,
    /// No sufficiently large contiguous region is available.
    OutOfSpace,
    /// The supplied reference does not identify an allocation.
    InvalidReference,
}

impl fmt::Display for PackedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPage => f.write_str("Invalid packed page"),
            Self::InvalidSize => f.write_str("Invalid payload size"),
            Self::OutOfSpace => f.write_str("Packed page is full"),
            Self::InvalidReference => f.write_str("Invalid packed allocation reference"),
        }
    }
}

impl core::error::Error for PackedError {}

/// Identifies an allocated payload within a packed page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    offset: u16,
    length: u16,
}

impl Allocation {
    /// Returns the payload offset within the physical block.
    pub const fn offset(&self) -> u16 {
        self.offset
    }

    /// Returns the exact payload length.
    pub const fn length(&self) -> u16 {
        self.length
    }

    /// Returns the number of bytes occupied by the allocation.
    pub const fn allocated_size(&self) -> usize {
        (self.length as usize).div_ceil(UNIT_SIZE) * UNIT_SIZE
    }
}

/// A physical block containing multiple encoded payloads.
///
/// Allocation metadata and payloads are persisted together
/// within a single physical block.
pub struct PackedPage<'a> {
    block: &'a mut Block,
}

impl<'a> PackedPage<'a> {
    /// Initializes an empty packed page.
    ///
    /// Existing block contents are overwritten.
    pub fn format(block: &'a mut Block) -> Self {
        block.fill(0);
        block[..MAGIC.len()].copy_from_slice(&MAGIC);

        Self { block }
    }

    /// Opens and validates an existing packed page.
    pub fn open(block: &'a mut Block) -> Result<Self, PackedError> {
        let page = Self { block };

        page.validate()?;

        Ok(page)
    }

    /// Returns the underlying physical block.
    pub fn as_block(&self) -> &Block {
        self.block
    }

    /// Returns whether the page contains no allocations.
    pub fn is_empty(&self) -> bool {
        (0..UNIT_COUNT).all(|index| self.entry(index) == FREE)
    }

    /// Returns the number of allocated payloads.
    pub fn allocation_count(&self) -> usize {
        (0..UNIT_COUNT)
            .filter(|&index| {
                let entry = self.entry(index);

                entry != FREE && entry != CONTINUATION
            })
            .count()
    }

    /// Returns the total number of unallocated payload bytes.
    ///
    /// Free space may be fragmented.
    pub fn free_bytes(&self) -> usize {
        (0..UNIT_COUNT)
            .filter(|&index| self.entry(index) == FREE)
            .count()
            * UNIT_SIZE
    }

    /// Returns the size of the largest contiguous free region.
    pub fn largest_free_region(&self) -> usize {
        let mut current = 0;
        let mut largest = 0;

        for index in 0..UNIT_COUNT {
            if self.entry(index) == FREE {
                current += 1;
                largest = largest.max(current);
            } else {
                current = 0;
            }
        }

        largest * UNIT_SIZE
    }

    /// Allocates storage and copies an encoded payload into it.
    ///
    /// Uses first-fit allocation over contiguous free units.
    pub fn insert(&mut self, payload: &[u8]) -> Result<Allocation, PackedError> {
        if payload.is_empty() || payload.len() > PAYLOAD_CAPACITY {
            return Err(PackedError::InvalidSize);
        }

        let units = payload.len().div_ceil(UNIT_SIZE);

        let index = self
            .find_free_region(units)
            .ok_or(PackedError::OutOfSpace)?;

        let offset = Self::unit_offset(index);
        let end = offset + units * UNIT_SIZE;

        // Clear allocation padding before storing the payload.
        self.block[offset..end].fill(0);
        self.block[offset..offset + payload.len()].copy_from_slice(payload);

        self.set_entry(index, payload.len() as u16);

        for index in index + 1..index + units {
            self.set_entry(index, CONTINUATION);
        }

        Ok(Allocation {
            offset: offset as u16,
            length: payload.len() as u16,
        })
    }

    /// Returns the payload identified by an exact allocation reference.
    pub fn read(&self, offset: u16, length: u16) -> Result<&[u8], PackedError> {
        self.allocation_index(offset, length)?;

        let start = usize::from(offset);
        let end = start + usize::from(length);

        Ok(&self.block[start..end])
    }

    /// Releases an allocation and clears its physical contents.
    pub fn remove(&mut self, offset: u16, length: u16) -> Result<(), PackedError> {
        let index = self.allocation_index(offset, length)?;
        let units = usize::from(length).div_ceil(UNIT_SIZE);

        let start = Self::unit_offset(index);
        let end = start + units * UNIT_SIZE;

        self.block[start..end].fill(0);

        for index in index..index + units {
            self.set_entry(index, FREE);
        }

        Ok(())
    }

    /// Validates the page signature and allocation table.
    fn validate(&self) -> Result<(), PackedError> {
        if self.block[..MAGIC.len()] != MAGIC {
            return Err(PackedError::InvalidPage);
        }

        let mut index = 0;

        while index < UNIT_COUNT {
            let entry = self.entry(index);

            if entry == FREE {
                index += 1;
                continue;
            }

            if entry == CONTINUATION || usize::from(entry) > PAYLOAD_CAPACITY {
                return Err(PackedError::InvalidPage);
            }

            let units = usize::from(entry).div_ceil(UNIT_SIZE);
            let end = index + units;

            if end > UNIT_COUNT {
                return Err(PackedError::InvalidPage);
            }

            for continuation in index + 1..end {
                if self.entry(continuation) != CONTINUATION {
                    return Err(PackedError::InvalidPage);
                }
            }

            index = end;
        }

        Ok(())
    }

    /// Validates an exact payload reference.
    fn allocation_index(&self, offset: u16, length: u16) -> Result<usize, PackedError> {
        let offset = usize::from(offset);

        if !(HEADER_SIZE..BLOCK_SIZE).contains(&offset)
            || !(offset - HEADER_SIZE).is_multiple_of(UNIT_SIZE)
            || length == FREE
            || length == CONTINUATION
        {
            return Err(PackedError::InvalidReference);
        }

        let index = (offset - HEADER_SIZE) / UNIT_SIZE;

        if self.entry(index) != length {
            return Err(PackedError::InvalidReference);
        }

        Ok(index)
    }

    /// Finds the first contiguous region of free allocation units.
    fn find_free_region(&self, units: usize) -> Option<usize> {
        let mut available = 0;

        for index in 0..UNIT_COUNT {
            if self.entry(index) == FREE {
                available += 1;

                if available == units {
                    return Some(index + 1 - units);
                }
            } else {
                available = 0;
            }
        }

        None
    }

    /// Returns the byte offset of an allocation unit.
    const fn unit_offset(index: usize) -> usize {
        HEADER_SIZE + index * UNIT_SIZE
    }

    /// Returns the byte offset of an allocation table entry.
    const fn entry_offset(index: usize) -> usize {
        MAGIC.len() + index * ENTRY_SIZE
    }

    /// Reads an allocation table entry.
    fn entry(&self, index: usize) -> u16 {
        let offset = Self::entry_offset(index);

        u16::from_le_bytes([self.block[offset], self.block[offset + 1]])
    }

    /// Writes an allocation table entry.
    fn set_entry(&mut self, index: usize, value: u16) {
        let offset = Self::entry_offset(index);

        self.block[offset..offset + ENTRY_SIZE].copy_from_slice(&value.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_fits_header() {
        assert_eq!(MAGIC.len() + UNIT_COUNT * ENTRY_SIZE, HEADER_SIZE);

        assert_eq!(HEADER_SIZE + UNIT_COUNT * UNIT_SIZE, BLOCK_SIZE);
    }

    #[test]
    fn formats_empty_page() {
        let mut block = [42; BLOCK_SIZE];
        let page = PackedPage::format(&mut block);

        assert!(page.is_empty());
        assert_eq!(page.allocation_count(), 0);
        assert_eq!(page.free_bytes(), PAYLOAD_CAPACITY);
        assert_eq!(page.largest_free_region(), PAYLOAD_CAPACITY);
        assert_eq!(&page.as_block()[..MAGIC.len()], &MAGIC);
    }

    #[test]
    fn inserts_and_reads_payload() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(b"ito").unwrap();

        assert_eq!(allocation.offset(), HEADER_SIZE as u16);
        assert_eq!(allocation.length(), 3);
        assert_eq!(allocation.allocated_size(), UNIT_SIZE);

        assert_eq!(
            page.read(allocation.offset(), allocation.length()),
            Ok(&b"ito"[..])
        );
    }

    #[test]
    fn stores_multiple_payloads() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let first = page.insert(&[42; 32]).unwrap();
        let second = page.insert(&[17; 128]).unwrap();
        let third = page.insert(&[255; 64]).unwrap();

        assert_eq!(page.allocation_count(), 3);

        assert_eq!(page.read(first.offset(), first.length()), Ok(&[42; 32][..]));

        assert_eq!(
            page.read(second.offset(), second.length()),
            Ok(&[17; 128][..])
        );

        assert_eq!(
            page.read(third.offset(), third.length()),
            Ok(&[255; 64][..])
        );

        assert_eq!(page.free_bytes(), PAYLOAD_CAPACITY - 4 * UNIT_SIZE);
    }

    #[test]
    fn allocates_multiple_units() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; UNIT_SIZE + 1]).unwrap();

        assert_eq!(allocation.allocated_size(), 2 * UNIT_SIZE);
        assert_eq!(page.entry(0), (UNIT_SIZE + 1) as u16);
        assert_eq!(page.entry(1), CONTINUATION);
        assert_eq!(page.entry(2), FREE);
    }

    #[test]
    fn clears_allocation_padding() {
        let mut block = [42; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[17; 3]).unwrap();
        let start = usize::from(allocation.offset());

        assert!(
            page.as_block()[start + 3..start + UNIT_SIZE]
                .iter()
                .all(|&byte| byte == 0)
        );
    }

    #[test]
    fn fills_entire_page() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; PAYLOAD_CAPACITY]).unwrap();

        assert_eq!(allocation.allocated_size(), PAYLOAD_CAPACITY);
        assert_eq!(page.free_bytes(), 0);
        assert_eq!(page.largest_free_region(), 0);
        assert_eq!(page.allocation_count(), 1);

        assert_eq!(page.insert(&[1]), Err(PackedError::OutOfSpace));
    }

    #[test]
    fn rejects_invalid_payload_sizes() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        assert_eq!(page.insert(&[]), Err(PackedError::InvalidSize));

        assert_eq!(
            page.insert(&[0; PAYLOAD_CAPACITY + 1]),
            Err(PackedError::InvalidSize)
        );

        assert!(page.is_empty());
    }

    #[test]
    fn removes_payload() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; 128]).unwrap();

        page.remove(allocation.offset(), allocation.length())
            .unwrap();

        assert!(page.is_empty());
        assert_eq!(page.free_bytes(), PAYLOAD_CAPACITY);

        assert_eq!(
            page.read(allocation.offset(), allocation.length()),
            Err(PackedError::InvalidReference)
        );
    }

    #[test]
    fn clears_released_storage() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; 128]).unwrap();

        page.remove(allocation.offset(), allocation.length())
            .unwrap();

        assert!(page.as_block()[HEADER_SIZE..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn reuses_released_storage() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let first = page.insert(&[42; 64]).unwrap();
        let second = page.insert(&[17; 64]).unwrap();

        page.remove(first.offset(), first.length()).unwrap();

        let replacement = page.insert(&[255; 32]).unwrap();

        assert_eq!(replacement.offset(), first.offset());

        assert_eq!(
            page.read(second.offset(), second.length()),
            Ok(&[17; 64][..])
        );
    }

    #[test]
    fn preserves_neighboring_allocations() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let first = page.insert(&[42; 64]).unwrap();
        let middle = page.insert(&[17; 128]).unwrap();
        let last = page.insert(&[255; 64]).unwrap();

        page.remove(middle.offset(), middle.length()).unwrap();

        assert_eq!(page.read(first.offset(), first.length()), Ok(&[42; 64][..]));

        assert_eq!(page.read(last.offset(), last.length()), Ok(&[255; 64][..]));
    }

    #[test]
    fn measures_fragmentation() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let mut allocations = [None; UNIT_COUNT];

        for allocation in &mut allocations {
            *allocation = Some(page.insert(&[42; UNIT_SIZE]).unwrap());
        }

        for allocation in allocations.iter().step_by(2).flatten() {
            page.remove(allocation.offset(), allocation.length())
                .unwrap();
        }

        assert_eq!(page.free_bytes(), PAYLOAD_CAPACITY / 2);
        assert_eq!(page.largest_free_region(), UNIT_SIZE);

        assert_eq!(
            page.insert(&[17; UNIT_SIZE + 1]),
            Err(PackedError::OutOfSpace)
        );
    }

    #[test]
    fn rejects_inexact_references() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; 128]).unwrap();

        for (offset, length) in [
            (0, 128),
            (allocation.offset() + 1, 128),
            (allocation.offset() + UNIT_SIZE as u16, 64),
            (allocation.offset(), 127),
            (allocation.offset(), 129),
            (allocation.offset(), 0),
            (allocation.offset(), CONTINUATION),
            (BLOCK_SIZE as u16, 128),
            (u16::MAX, u16::MAX),
        ] {
            assert_eq!(
                page.read(offset, length),
                Err(PackedError::InvalidReference)
            );

            assert_eq!(
                page.remove(offset, length),
                Err(PackedError::InvalidReference)
            );
        }

        assert_eq!(
            page.read(allocation.offset(), allocation.length()),
            Ok(&[42; 128][..])
        );
    }

    #[test]
    fn rejects_double_removal() {
        let mut block = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut block);

        let allocation = page.insert(&[42; 32]).unwrap();

        page.remove(allocation.offset(), allocation.length())
            .unwrap();

        assert_eq!(
            page.remove(allocation.offset(), allocation.length()),
            Err(PackedError::InvalidReference)
        );
    }

    #[test]
    fn reopens_persisted_page() {
        let mut block = [0; BLOCK_SIZE];

        let (first, second) = {
            let mut page = PackedPage::format(&mut block);

            (
                page.insert(&[42; 32]).unwrap(),
                page.insert(&[17; 128]).unwrap(),
            )
        };

        let page = PackedPage::open(&mut block).unwrap();

        assert_eq!(page.allocation_count(), 2);

        assert_eq!(page.read(first.offset(), first.length()), Ok(&[42; 32][..]));

        assert_eq!(
            page.read(second.offset(), second.length()),
            Ok(&[17; 128][..])
        );
    }

    #[test]
    fn rejects_invalid_signature() {
        let mut block = [0; BLOCK_SIZE];

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn rejects_orphaned_continuation() {
        let mut block = [0; BLOCK_SIZE];

        {
            let mut page = PackedPage::format(&mut block);

            page.set_entry(0, CONTINUATION);
        }

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn rejects_missing_continuation() {
        let mut block = [0; BLOCK_SIZE];

        {
            let mut page = PackedPage::format(&mut block);

            page.set_entry(0, (UNIT_SIZE + 1) as u16);
        }

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn rejects_overlapping_allocations() {
        let mut block = [0; BLOCK_SIZE];

        {
            let mut page = PackedPage::format(&mut block);

            page.set_entry(0, 128);
            page.set_entry(1, 64);
        }

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn rejects_allocation_beyond_page_boundary() {
        let mut block = [0; BLOCK_SIZE];

        {
            let mut page = PackedPage::format(&mut block);

            page.set_entry(UNIT_COUNT - 1, 128);
        }

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn rejects_oversized_allocation_metadata() {
        let mut block = [0; BLOCK_SIZE];

        {
            let mut page = PackedPage::format(&mut block);

            page.set_entry(0, (PAYLOAD_CAPACITY + 1) as u16);
        }

        assert!(matches!(
            PackedPage::open(&mut block),
            Err(PackedError::InvalidPage)
        ));
    }

    #[test]
    fn stores_encoded_logical_blocks() {
        use crate::encoding::{Adaptive, Encoding};

        let mut physical = [0; BLOCK_SIZE];
        let mut page = PackedPage::format(&mut physical);

        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let first = [42; BLOCK_SIZE];
        let second = [17; BLOCK_SIZE];

        let representation = Adaptive::encode(&first, &mut encoded).unwrap();

        assert_eq!(representation.encoding(), Encoding::Rle);

        let first_allocation = page.insert(&encoded[..representation.size()]).unwrap();

        let representation = Adaptive::encode(&second, &mut encoded).unwrap();

        let second_allocation = page.insert(&encoded[..representation.size()]).unwrap();

        for (allocation, original) in [(first_allocation, first), (second_allocation, second)] {
            let payload = page.read(allocation.offset(), allocation.length()).unwrap();

            Adaptive::decode(Encoding::Rle, payload, &mut decoded).unwrap();

            assert_eq!(decoded, original);
        }

        assert_eq!(page.allocation_count(), 2);
        assert_eq!(page.free_bytes(), PAYLOAD_CAPACITY - 128);
    }
}
