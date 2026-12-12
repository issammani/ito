//! Persistent physical block allocation.

pub use crate::error::AllocatorError;

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};
use crate::mapping::MAX_BLOCK_ADDRESS;

/// Number of physical blocks tracked by one allocation table block.
const ENTRIES_PER_BLOCK: u64 = BLOCK_SIZE as u64 * 4;

/// Location of the first bitmap block.
const BITMAP_START: BlockId = 1;

/// Persistent type of an allocated physical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BlockKind {
    /// Dedicated uncompressed data.
    Raw = 1,
    /// Filesystem object metadata.
    Inode = 2,
    /// Shared compressed payload storage.
    Packed = 3,
}

/// Persistent two-bit physical block allocator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocator {
    block_count: u64,
    data_start: BlockId,
}

impl Allocator {
    /// Initializes the allocation table.
    pub fn format<D: BlockDevice>(device: &mut D) -> Result<Self, AllocatorError<D::Error>> {
        let allocator = Self::open(device)?;

        for id in BITMAP_START..allocator.data_start {
            let mut bitmap = [0; BLOCK_SIZE];
            let base = (id - BITMAP_START) * ENTRIES_PER_BLOCK;

            for entry in 0..ENTRIES_PER_BLOCK {
                let block_id = base + entry;

                if block_id < allocator.data_start || block_id >= allocator.block_count {
                    Self::set_entry(&mut bitmap, entry, BlockKind::Packed as u8);
                }
            }

            device
                .write_block(id, &bitmap)
                .map_err(AllocatorError::Device)?;
        }

        device.flush().map_err(AllocatorError::Device)?;

        Ok(allocator)
    }

    /// Opens an existing allocation bitmap.
    ///
    /// Assumes the device has already been formatted.
    pub fn open<D: BlockDevice>(device: &D) -> Result<Self, AllocatorError<D::Error>> {
        let block_count = device.block_count();

        if block_count > MAX_BLOCK_ADDRESS + 1 {
            return Err(AllocatorError::OutOfBounds);
        }

        let bitmap_count = block_count.div_ceil(ENTRIES_PER_BLOCK);
        let data_start = BITMAP_START + bitmap_count;

        if data_start >= block_count {
            return Err(AllocatorError::DeviceTooSmall);
        }

        Ok(Self {
            block_count,
            data_start,
        })
    }

    /// Returns the first block available for data storage.
    pub fn data_start(&self) -> BlockId {
        self.data_start
    }

    /// Allocates the first available raw data block.
    pub fn allocate<D: BlockDevice>(
        &self,
        device: &mut D,
    ) -> Result<BlockId, AllocatorError<D::Error>> {
        self.allocate_kind(device, BlockKind::Raw)
    }

    /// Allocates a physical block of the requested type.
    pub fn allocate_kind<D: BlockDevice>(
        &self,
        device: &mut D,
        kind: BlockKind,
    ) -> Result<BlockId, AllocatorError<D::Error>> {
        let mut bitmap = [0; BLOCK_SIZE];

        for id in BITMAP_START..self.data_start {
            device
                .read_block(id, &mut bitmap)
                .map_err(AllocatorError::Device)?;

            let base = (id - BITMAP_START) * ENTRIES_PER_BLOCK;

            for entry in 0..ENTRIES_PER_BLOCK {
                let block_id = base + entry;

                if block_id < self.data_start || block_id >= self.block_count {
                    continue;
                }

                if Self::get_entry(&bitmap, entry) != 0 {
                    continue;
                }

                Self::set_entry(&mut bitmap, entry, kind as u8);

                device
                    .write_block(id, &bitmap)
                    .map_err(AllocatorError::Device)?;

                return Ok(block_id);
            }
        }

        Err(AllocatorError::OutOfSpace)
    }

    /// Releases an allocated data block.
    pub fn free<D: BlockDevice>(
        &self,
        device: &mut D,
        id: BlockId,
    ) -> Result<(), AllocatorError<D::Error>> {
        self.validate::<D::Error>(id)?;

        let (bitmap_id, entry) = Self::position(id);
        let mut bitmap = [0; BLOCK_SIZE];

        device
            .read_block(bitmap_id, &mut bitmap)
            .map_err(AllocatorError::Device)?;

        if Self::get_entry(&bitmap, entry) == 0 {
            return Err(AllocatorError::AlreadyFree);
        }

        Self::set_entry(&mut bitmap, entry, 0);

        device
            .write_block(bitmap_id, &bitmap)
            .map_err(AllocatorError::Device)
    }

    /// Returns whether a data block is allocated.
    pub fn is_allocated<D: BlockDevice>(
        &self,
        device: &mut D,
        id: BlockId,
    ) -> Result<bool, AllocatorError<D::Error>> {
        Ok(self.kind(device, id)?.is_some())
    }

    /// Returns the persistent type of a physical block, or None if free.
    pub fn kind<D: BlockDevice>(
        &self,
        device: &mut D,
        id: BlockId,
    ) -> Result<Option<BlockKind>, AllocatorError<D::Error>> {
        self.validate::<D::Error>(id)?;

        let (bitmap_id, entry) = Self::position(id);
        let mut bitmap = [0; BLOCK_SIZE];

        device
            .read_block(bitmap_id, &mut bitmap)
            .map_err(AllocatorError::Device)?;

        Ok(match Self::get_entry(&bitmap, entry) {
            1 => Some(BlockKind::Raw),
            2 => Some(BlockKind::Inode),
            3 => Some(BlockKind::Packed),
            _ => None,
        })
    }

    /// Validates a data block address.
    fn validate<E>(&self, id: BlockId) -> Result<(), AllocatorError<E>> {
        if id >= self.block_count {
            return Err(AllocatorError::OutOfBounds);
        }

        if id < self.data_start {
            return Err(AllocatorError::ReservedBlock);
        }

        Ok(())
    }

    /// Returns the bitmap block and entry corresponding to a block.
    fn position(id: BlockId) -> (BlockId, u64) {
        (
            BITMAP_START + id / ENTRIES_PER_BLOCK,
            id % ENTRIES_PER_BLOCK,
        )
    }

    /// Reads a two-bit allocation entry.
    fn get_entry(bitmap: &Block, entry: u64) -> u8 {
        let index = (entry / 4) as usize;
        let shift = (entry % 4) * 2;

        (bitmap[index] >> shift) & 3
    }

    /// Updates a two-bit allocation entry.
    fn set_entry(bitmap: &mut Block, entry: u64, value: u8) {
        let index = (entry / 4) as usize;
        let shift = (entry % 4) * 2;

        bitmap[index] = (bitmap[index] & !(3 << shift)) | (value << shift);
    }
}

#[cfg(test)]
#[path = "tests/allocator.rs"]
mod tests;
