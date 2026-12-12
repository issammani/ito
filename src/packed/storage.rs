//! Packed page payload storage.

use super::table::{CONTINUATION, FREE};
use super::{Allocation, PAYLOAD_CAPACITY, PackedError, PackedPage, UNIT_SIZE};

impl PackedPage<'_> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::packed::HEADER_SIZE;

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
