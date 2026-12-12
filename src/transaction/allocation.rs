//! Transactional allocation and reclamation invariants.

use crate::allocator::{Allocator, AllocatorError, BlockKind};
use crate::block::{BLOCK_SIZE, Block, BlockDevice};
use crate::journal::{Journal, JournalLayout};
use crate::memory::MemoryDevice;

use super::{StagedBlock, TransactionDevice, TransactionError};

const DEVICE_BLOCKS: usize = 32;
const JOURNAL_CAPACITY: usize = 4;

fn setup<'a>(
    blocks: &'a mut [Block],
    slots: &'a mut [StagedBlock],
) -> (TransactionDevice<'a, MemoryDevice<'a>>, Allocator) {
    let mut underlying = MemoryDevice::new(blocks);

    let layout = JournalLayout::new(underlying.block_count(), JOURNAL_CAPACITY).unwrap();

    let journal = Journal::new(layout);

    journal.initialize(&mut underlying).unwrap();

    let mut device = TransactionDevice::open(underlying, journal, slots).unwrap();

    device.begin().unwrap();

    let allocator = Allocator::format(&mut device).unwrap();

    device.commit().unwrap();

    (device, allocator)
}

#[test]
fn allocation_excludes_journal_region() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    let start = allocator.data_start();
    let end = device.journal().layout().start();

    device.begin().unwrap();

    for expected in start..end {
        let id = allocator.allocate(&mut device).unwrap();

        assert_eq!(id, expected);
        assert!(id < end);
    }

    assert_eq!(
        allocator.allocate(&mut device),
        Err(AllocatorError::OutOfSpace)
    );

    device.commit().unwrap();
}

#[test]
fn allocation_is_visible_inside_transaction() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();

    let id = allocator
        .allocate_kind(&mut device, BlockKind::Inode)
        .unwrap();

    assert_eq!(
        allocator.kind(&mut device, id).unwrap(),
        Some(BlockKind::Inode)
    );

    device.abort().unwrap();
}

#[test]
fn aborted_allocation_releases_block() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();

    let id = allocator.allocate(&mut device).unwrap();

    device.abort().unwrap();

    assert!(!allocator.is_allocated(&mut device, id).unwrap());

    device.begin().unwrap();

    assert_eq!(allocator.allocate(&mut device).unwrap(), id);

    device.commit().unwrap();
}

#[test]
fn committed_allocation_survives_reopen() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let id = {
        let (mut device, allocator) = setup(&mut blocks, &mut slots);

        device.begin().unwrap();

        let id = allocator
            .allocate_kind(&mut device, BlockKind::Packed)
            .unwrap();

        device.commit().unwrap();

        id
    };

    let journal = Journal::new(JournalLayout::new(DEVICE_BLOCKS as u64, JOURNAL_CAPACITY).unwrap());

    let mut device =
        TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

    let allocator = Allocator::open(&device).unwrap();

    assert_eq!(
        allocator.kind(&mut device, id).unwrap(),
        Some(BlockKind::Packed)
    );
}

#[test]
fn aborted_reclamation_preserves_allocation() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();
    let id = allocator.allocate(&mut device).unwrap();
    device.commit().unwrap();

    device.begin().unwrap();
    allocator.free(&mut device, id).unwrap();

    assert!(!allocator.is_allocated(&mut device, id).unwrap());

    device.abort().unwrap();

    assert!(allocator.is_allocated(&mut device, id).unwrap());
}

#[test]
fn committed_reclamation_allows_reuse() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();
    let id = allocator.allocate(&mut device).unwrap();
    device.commit().unwrap();

    device.begin().unwrap();
    allocator.free(&mut device, id).unwrap();
    device.commit().unwrap();

    assert!(!allocator.is_allocated(&mut device, id).unwrap());

    device.begin().unwrap();
    assert_eq!(allocator.allocate(&mut device).unwrap(), id);
    device.commit().unwrap();
}

#[test]
fn allocation_and_data_commit_together() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    let data = [42; BLOCK_SIZE];

    device.begin().unwrap();

    let id = allocator.allocate(&mut device).unwrap();

    device.write_block(id, &data).unwrap();

    assert_eq!(device.staged_count(), 2);

    device.commit().unwrap();

    let mut output = [0; BLOCK_SIZE];

    device.read_block(id, &mut output).unwrap();

    assert_eq!(output, data);
    assert!(allocator.is_allocated(&mut device, id).unwrap());
}

#[test]
fn allocation_and_data_abort_together() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();

    let id = allocator.allocate(&mut device).unwrap();

    device.write_block(id, &[42; BLOCK_SIZE]).unwrap();

    device.abort().unwrap();

    let mut output = [0; BLOCK_SIZE];

    device.read_block(id, &mut output).unwrap();

    assert_eq!(output, [0; BLOCK_SIZE]);
    assert!(!allocator.is_allocated(&mut device, id).unwrap());
}

#[test]
fn bitmap_updates_share_staging_slot() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();

    for _ in 0..8 {
        allocator.allocate(&mut device).unwrap();
    }

    assert_eq!(device.staged_count(), 1);

    device.commit().unwrap();
}

#[test]
fn capacity_failure_does_not_leak_allocation() {
    let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [StagedBlock::new()];

    let (mut device, allocator) = setup(&mut blocks, &mut slots);

    device.begin().unwrap();

    let id = allocator.allocate(&mut device).unwrap();

    assert_eq!(
        device.write_block(id, &[42; BLOCK_SIZE]),
        Err(TransactionError::CapacityExceeded)
    );

    assert_eq!(device.commit(), Err(TransactionError::Aborted));

    device.abort().unwrap();

    assert!(!allocator.is_allocated(&mut device, id).unwrap());
}
