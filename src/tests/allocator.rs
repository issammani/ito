use super::*;
use crate::memory::MemoryDevice;

/// A device used to validate capacity without performing physical I/O.
struct CapacityDevice {
    count: u64,
}

impl BlockDevice for CapacityDevice {
    type Error = core::convert::Infallible;

    fn block_count(&self) -> u64 {
        self.count
    }

    fn read_block(&mut self, _id: BlockId, _block: &mut Block) -> Result<(), Self::Error> {
        panic!("Capacity validation must not read blocks");
    }

    fn write_block(&mut self, _id: BlockId, _block: &Block) -> Result<(), Self::Error> {
        panic!("Capacity validation must not write blocks");
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        panic!("Capacity validation must not flush blocks");
    }
}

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

    assert_eq!(blocks[1][0], 0b0001_1111);
    assert_eq!(blocks[1][1], 0);
    assert!(blocks[1][2..].iter().all(|&byte| byte == u8::MAX));
}

#[test]
fn bitmap_positions() {
    assert_eq!(Allocator::position(0), (1, 0));

    assert_eq!(
        Allocator::position(ENTRIES_PER_BLOCK - 1),
        (1, ENTRIES_PER_BLOCK - 1)
    );

    assert_eq!(Allocator::position(ENTRIES_PER_BLOCK), (2, 0));

    assert_eq!(Allocator::position(ENTRIES_PER_BLOCK + 1), (2, 1));
}

#[test]
fn persists_block_kinds() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut device = MemoryDevice::new(&mut blocks);
    let allocator = Allocator::format(&mut device).unwrap();

    let inode = allocator
        .allocate_kind(&mut device, BlockKind::Inode)
        .unwrap();

    let raw = allocator.allocate(&mut device).unwrap();

    let packed = allocator
        .allocate_kind(&mut device, BlockKind::Packed)
        .unwrap();

    let allocator = Allocator::open(&device).unwrap();

    assert_eq!(
        allocator.kind(&mut device, inode).unwrap(),
        Some(BlockKind::Inode)
    );

    assert_eq!(
        allocator.kind(&mut device, raw).unwrap(),
        Some(BlockKind::Raw)
    );

    assert_eq!(
        allocator.kind(&mut device, packed).unwrap(),
        Some(BlockKind::Packed)
    );

    allocator.free(&mut device, packed).unwrap();

    assert_eq!(allocator.kind(&mut device, packed).unwrap(), None);

    assert_eq!(allocator.allocate(&mut device).unwrap(), packed);

    assert_eq!(
        allocator.kind(&mut device, packed).unwrap(),
        Some(BlockKind::Raw)
    );
}

#[test]
fn supports_maximum_device_capacity() {
    let device = CapacityDevice {
        count: MAX_BLOCK_ADDRESS + 1,
    };

    let allocator = Allocator::open(&device).unwrap();

    assert_eq!(
        allocator.data_start(),
        BITMAP_START + device.count.div_ceil(ENTRIES_PER_BLOCK)
    );
}

#[test]
fn rejects_unrepresentable_device_capacity() {
    let device = CapacityDevice {
        count: MAX_BLOCK_ADDRESS + 2,
    };

    assert_eq!(Allocator::open(&device), Err(AllocatorError::OutOfBounds));
}

#[test]
fn rejects_oversized_device_before_formatting() {
    let mut device = CapacityDevice { count: u64::MAX };

    assert_eq!(
        Allocator::format(&mut device),
        Err(AllocatorError::OutOfBounds)
    );
}
