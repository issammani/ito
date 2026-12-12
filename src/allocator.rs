//! Persistent physical block allocation.

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};

/// Number of physical blocks tracked by one bitmap block.
const BITS_PER_BLOCK: u64 = BLOCK_SIZE as u64 * 8;

/// Location of the first bitmap block.
const BITMAP_START: BlockId = 1;

/// Error returned by the block allocator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocatorError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The device cannot accommodate allocation metadata.
    DeviceTooSmall,
    /// No free blocks remain.
    OutOfSpace,
    /// The requested block is outside the device.
    OutOfBounds,
    /// The requested block is reserved for metadata.
    ReservedBlock,
    /// The requested block is already free.
    AlreadyFree,
}

/// Persistent bitmap-based block allocator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocator {
    block_count: u64,
    data_start: BlockId,
}

impl Allocator {
    pub fn format<D: BlockDevice>(device: &mut D) -> Result<Self, AllocatorError<D::Error>> {
        let allocator = Self::open(device)?;

        for id in BITMAP_START..allocator.data_start {
            let mut bitmap = [0; BLOCK_SIZE];
            let base = (id - BITMAP_START) * BITS_PER_BLOCK;

            for bit in 0..BITS_PER_BLOCK {
                let block_id = base + bit;

                if block_id < allocator.data_start || block_id >= allocator.block_count {
                    Self::set_bit(&mut bitmap, bit, true);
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
        let bitmap_count = block_count.div_ceil(BITS_PER_BLOCK);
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

    /// Allocates the first available data block.
    pub fn allocate<D: BlockDevice>(
        &self,
        device: &mut D,
    ) -> Result<BlockId, AllocatorError<D::Error>> {
        let mut bitmap = [0; BLOCK_SIZE];

        for id in BITMAP_START..self.data_start {
            device
                .read_block(id, &mut bitmap)
                .map_err(AllocatorError::Device)?;

            let base = (id - BITMAP_START) * BITS_PER_BLOCK;

            for (index, byte) in bitmap.iter_mut().enumerate() {
                if *byte == u8::MAX {
                    continue;
                }

                let bit = byte.trailing_ones();
                let block_id = base + index as u64 * 8 + u64::from(bit);

                if block_id < self.data_start || block_id >= self.block_count {
                    continue;
                }

                *byte |= 1 << bit;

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

        let (bitmap_id, bit) = Self::position(id);
        let mut bitmap = [0; BLOCK_SIZE];

        device
            .read_block(bitmap_id, &mut bitmap)
            .map_err(AllocatorError::Device)?;

        if !Self::get_bit(&bitmap, bit) {
            return Err(AllocatorError::AlreadyFree);
        }

        Self::set_bit(&mut bitmap, bit, false);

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
        self.validate::<D::Error>(id)?;

        let (bitmap_id, bit) = Self::position(id);
        let mut bitmap = [0; BLOCK_SIZE];

        device
            .read_block(bitmap_id, &mut bitmap)
            .map_err(AllocatorError::Device)?;

        Ok(Self::get_bit(&bitmap, bit))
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

    /// Returns the bitmap block and bit corresponding to a block.
    fn position(id: BlockId) -> (BlockId, u64) {
        (BITMAP_START + id / BITS_PER_BLOCK, id % BITS_PER_BLOCK)
    }

    /// Reads an allocation bit.
    fn get_bit(bitmap: &Block, bit: u64) -> bool {
        let index = (bit / 8) as usize;
        let mask = 1 << (bit % 8);

        bitmap[index] & mask != 0
    }

    /// Updates an allocation bit.
    fn set_bit(bitmap: &mut Block, bit: u64, allocated: bool) {
        let index = (bit / 8) as usize;
        let mask = 1 << (bit % 8);

        if allocated {
            bitmap[index] |= mask;
        } else {
            bitmap[index] &= !mask;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDevice;

    #[test]
    fn rejects_small_device() {
        let mut blocks = [[0; BLOCK_SIZE]; 2];
        let mut device = MemoryDevice::new(&mut blocks);

        assert_eq!(
            Allocator::format(&mut device),
            Err(AllocatorError::DeviceTooSmall)
        );
    }

    #[test]
    fn reserves_metadata_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        assert_eq!(allocator.data_start(), 2);
        assert_eq!(allocator.allocate(&mut device).unwrap(), 2);
    }

    #[test]
    fn allocates_distinct_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        assert_eq!(allocator.allocate(&mut device).unwrap(), 2);
        assert_eq!(allocator.allocate(&mut device).unwrap(), 3);
    }

    #[test]
    fn reports_out_of_space() {
        let mut blocks = [[0; BLOCK_SIZE]; 3];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        allocator.allocate(&mut device).unwrap();

        assert_eq!(
            allocator.allocate(&mut device),
            Err(AllocatorError::OutOfSpace)
        );
    }

    #[test]
    fn reuses_freed_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        let id = allocator.allocate(&mut device).unwrap();

        allocator.free(&mut device, id).unwrap();

        assert_eq!(allocator.allocate(&mut device).unwrap(), id);
    }

    #[test]
    fn tracks_allocation_state() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        assert!(!allocator.is_allocated(&mut device, 2).unwrap());

        let id = allocator.allocate(&mut device).unwrap();

        assert!(allocator.is_allocated(&mut device, id).unwrap());

        allocator.free(&mut device, id).unwrap();

        assert!(!allocator.is_allocated(&mut device, id).unwrap());
    }

    #[test]
    fn rejects_double_free() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        let id = allocator.allocate(&mut device).unwrap();

        allocator.free(&mut device, id).unwrap();

        assert_eq!(
            allocator.free(&mut device, id),
            Err(AllocatorError::AlreadyFree)
        );
    }

    #[test]
    fn rejects_reserved_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        for id in 0..allocator.data_start() {
            assert_eq!(
                allocator.free(&mut device, id),
                Err(AllocatorError::ReservedBlock)
            );
        }
    }

    #[test]
    fn rejects_out_of_bounds() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        assert_eq!(
            allocator.free(&mut device, 4),
            Err(AllocatorError::OutOfBounds)
        );

        assert_eq!(
            allocator.is_allocated(&mut device, u64::MAX),
            Err(AllocatorError::OutOfBounds)
        );
    }

    #[test]
    fn allocation_persists_after_reopening() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];

        {
            let mut device = MemoryDevice::new(&mut blocks);
            let allocator = Allocator::format(&mut device).unwrap();

            allocator.allocate(&mut device).unwrap();
            device.flush().unwrap();
        }

        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::open(&device).unwrap();

        assert!(allocator.is_allocated(&mut device, 2).unwrap());
        assert_eq!(allocator.allocate(&mut device).unwrap(), 3);
    }

    #[test]
    fn format_preserves_data_blocks() {
        let mut blocks = [[42; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);

        Allocator::format(&mut device).unwrap();

        assert_eq!(blocks[0], [42; BLOCK_SIZE]);
        assert_eq!(blocks[2..], [[42; BLOCK_SIZE]; 2]);
    }

    #[test]
    fn format_resets_allocations() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        allocator.allocate(&mut device).unwrap();

        let allocator = Allocator::format(&mut device).unwrap();

        assert!(!allocator.is_allocated(&mut device, 2).unwrap());
    }

    #[test]
    fn bitmap_representation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut device = MemoryDevice::new(&mut blocks);
        let allocator = Allocator::format(&mut device).unwrap();

        allocator.allocate(&mut device).unwrap();

        assert_eq!(blocks[1][0], 0b0000_0111);
        assert!(blocks[1][1..].iter().all(|&byte| byte == u8::MAX));
    }

    #[test]
    fn bitmap_positions() {
        assert_eq!(Allocator::position(0), (1, 0));
        assert_eq!(
            Allocator::position(BITS_PER_BLOCK - 1),
            (1, BITS_PER_BLOCK - 1)
        );
        assert_eq!(Allocator::position(BITS_PER_BLOCK), (2, 0));
        assert_eq!(Allocator::position(BITS_PER_BLOCK + 1), (2, 1));
    }
}
