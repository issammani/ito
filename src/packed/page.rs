//! Packed page initialization and access.

use crate::block::Block;

use super::table::{CONTINUATION, FREE};
use super::{MAGIC, PackedError, UNIT_COUNT, UNIT_SIZE};

/// A physical block containing multiple encoded payloads.
///
/// Allocation metadata and payloads are persisted together
/// within a single physical block.
pub struct PackedPage<'a> {
    pub(super) block: &'a mut Block,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::packed::PAYLOAD_CAPACITY;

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
}
