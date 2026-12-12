//! Packed page allocation table.

use crate::block::BLOCK_SIZE;

use super::{HEADER_SIZE, MAGIC, PAYLOAD_CAPACITY, PackedError, PackedPage, UNIT_COUNT, UNIT_SIZE};

/// Size of an allocation table entry.
const ENTRY_SIZE: usize = size_of::<u16>();

/// Marks an unused allocation unit.
pub(super) const FREE: u16 = 0;

/// Marks a continuation of an existing allocation.
pub(super) const CONTINUATION: u16 = u16::MAX;

impl PackedPage<'_> {
    /// Validates the page signature and allocation table.
    pub(super) fn validate(&self) -> Result<(), PackedError> {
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
    pub(super) fn allocation_index(&self, offset: u16, length: u16) -> Result<usize, PackedError> {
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
    pub(super) fn find_free_region(&self, units: usize) -> Option<usize> {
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
    pub(super) const fn unit_offset(index: usize) -> usize {
        HEADER_SIZE + index * UNIT_SIZE
    }

    /// Returns the byte offset of an allocation table entry.
    const fn entry_offset(index: usize) -> usize {
        MAGIC.len() + index * ENTRY_SIZE
    }

    /// Reads an allocation table entry.
    pub(super) fn entry(&self, index: usize) -> u16 {
        let offset = Self::entry_offset(index);

        u16::from_le_bytes([self.block[offset], self.block[offset + 1]])
    }

    /// Writes an allocation table entry.
    pub(super) fn set_entry(&mut self, index: usize, value: u16) {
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
}
