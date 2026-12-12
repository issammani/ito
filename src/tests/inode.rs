use super::*;
use crate::encoding::Encoding;
use crate::mapping::MAX_BLOCK_ADDRESS;
use crate::memory::MemoryDevice;
use crate::packed::HEADER_SIZE as PACKED_HEADER_SIZE;

#[test]
fn creates_empty_file() {
    let inode = Inode::new(InodeKind::File);

    assert_eq!(inode.kind(), InodeKind::File);
    assert_eq!(inode.size(), 0);
    assert_eq!(inode.block(0), None);
}

#[test]
fn creates_empty_directory() {
    let inode = Inode::new(InodeKind::Directory);

    assert_eq!(inode.kind(), InodeKind::Directory);
    assert_eq!(inode.size(), 0);
}

#[test]
fn updates_size() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_size(MAX_FILE_SIZE).unwrap();

    assert_eq!(inode.size(), MAX_FILE_SIZE);
}

#[test]
fn rejects_oversized_file() {
    let mut inode = Inode::new(InodeKind::File);

    assert_eq!(
        inode.set_size(MAX_FILE_SIZE + 1),
        Err(InodeError::InvalidSize)
    );

    assert_eq!(inode.size(), 0);
}

#[test]
fn updates_block_reference() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_block(0, Some(4)).unwrap();

    assert_eq!(inode.block(0), Some(4));
}

#[test]
fn clears_block_reference() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_block(0, Some(4)).unwrap();
    inode.set_block(0, None).unwrap();

    assert_eq!(inode.block(0), None);
}

#[test]
fn supports_last_direct_block() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_block(MAX_BLOCKS - 1, Some(4)).unwrap();

    assert_eq!(inode.block(MAX_BLOCKS - 1), Some(4));
}

#[test]
fn rejects_out_of_bounds_reference() {
    let mut inode = Inode::new(InodeKind::File);

    assert_eq!(
        inode.set_block(MAX_BLOCKS, Some(4)),
        Err(InodeError::OutOfBounds)
    );

    assert_eq!(inode.block(MAX_BLOCKS), None);
}

#[test]
fn rejects_zero_block_reference() {
    let mut inode = Inode::new(InodeKind::File);

    assert_eq!(inode.set_block(0, Some(0)), Err(InodeError::InvalidBlock));
}

#[test]
fn persists_inode() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut inode = Inode::new(InodeKind::File);

    inode.set_size(8192).unwrap();
    inode.set_block(0, Some(5)).unwrap();
    inode.set_block(1, Some(3)).unwrap();

    inode.write(&mut device, 2).unwrap();

    let opened = Inode::read(&mut device, 2).unwrap();

    assert_eq!(inode, opened);
}

#[test]
fn rejects_invalid_kind() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(Inode::read(&mut device, 2), Err(InodeError::InvalidKind));
}

#[test]
fn rejects_invalid_stored_size() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    blocks[2][0] = InodeKind::File as u8;
    blocks[2][8..16].copy_from_slice(&(MAX_FILE_SIZE + 1).to_le_bytes());

    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(Inode::read(&mut device, 2), Err(InodeError::InvalidSize));
}

#[test]
fn rejects_invalid_stored_reference() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    blocks[2][0] = InodeKind::File as u8;
    blocks[2][16..24].copy_from_slice(&4u64.to_le_bytes());

    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(Inode::read(&mut device, 2), Err(InodeError::InvalidBlock));
}

#[test]
fn rejects_invalid_reference_on_write() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut inode = Inode::new(InodeKind::File);

    inode.set_block(0, Some(4)).unwrap();

    assert_eq!(inode.write(&mut device, 2), Err(InodeError::InvalidBlock));
}

#[test]
fn rejects_invalid_inode_address() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);
    let inode = Inode::new(InodeKind::File);

    assert_eq!(inode.write(&mut device, 0), Err(InodeError::InvalidBlock));

    assert_eq!(Inode::read(&mut device, 4), Err(InodeError::InvalidBlock));
}

#[test]
fn on_disk_representation() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_size(42).unwrap();
    inode.set_block(0, Some(3)).unwrap();

    let block = inode.encode();

    assert_eq!(block[0], 1);
    assert_eq!(&block[1..8], &[0; 7]);
    assert_eq!(&block[8..16], &42u64.to_le_bytes());
    assert_eq!(&block[16..24], &3u64.to_le_bytes());
    assert!(block[24..].iter().all(|&byte| byte == 0));
}

#[test]
fn preserves_inode_capacity() {
    assert_eq!(MAX_BLOCKS, 510);
    assert_eq!(MAX_FILE_SIZE, 2_088_960);
    assert_eq!(size_of::<BlockMapping>(), 8);
}

#[test]
fn initializes_zero_references() {
    let inode = Inode::new(InodeKind::File);

    for index in 0..MAX_BLOCKS {
        assert_eq!(inode.reference(index), Some(BlockRef::zero()));
    }

    assert_eq!(inode.reference(MAX_BLOCKS), None);
}

#[test]
fn stores_raw_reference() {
    let mut inode = Inode::new(InodeKind::File);
    let reference = BlockRef::raw(4).unwrap();

    inode.set_reference(0, reference).unwrap();

    assert_eq!(inode.reference(0), Some(reference));
    assert_eq!(inode.block(0), Some(4));
}

#[test]
fn stores_compressed_reference() {
    let mut inode = Inode::new(InodeKind::File);

    let reference = BlockRef::new(4, PACKED_HEADER_SIZE as u16, 32, Encoding::Rle).unwrap();

    inode.set_reference(0, reference).unwrap();

    assert_eq!(inode.reference(0), Some(reference));
    assert_eq!(inode.block(0), Some(4));
}

#[test]
fn clears_compressed_reference() {
    let mut inode = Inode::new(InodeKind::File);

    let reference = BlockRef::new(4, PACKED_HEADER_SIZE as u16, 32, Encoding::Rle).unwrap();

    inode.set_reference(0, reference).unwrap();
    inode.set_reference(0, BlockRef::zero()).unwrap();

    assert_eq!(inode.reference(0), Some(BlockRef::zero()));
    assert_eq!(inode.block(0), None);
}

#[test]
fn rejects_unrepresentable_reference() {
    let mut inode = Inode::new(InodeKind::File);
    let original = BlockRef::raw(4).unwrap();
    let invalid = BlockRef::raw(MAX_BLOCK_ADDRESS + 1).unwrap();

    inode.set_reference(0, original).unwrap();

    assert_eq!(
        inode.set_reference(0, invalid),
        Err(InodeError::InvalidBlock)
    );

    assert_eq!(inode.reference(0), Some(original));
}

#[test]
fn rejects_out_of_bounds_mapping() {
    let mut inode = Inode::new(InodeKind::File);

    assert_eq!(
        inode.set_reference(MAX_BLOCKS, BlockRef::zero()),
        Err(InodeError::OutOfBounds)
    );
}

#[test]
fn persists_mixed_references() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut inode = Inode::new(InodeKind::File);

    let references = [
        BlockRef::raw(3).unwrap(),
        BlockRef::zero(),
        BlockRef::new(4, 128, 32, Encoding::Rle).unwrap(),
        BlockRef::new(4, 192, 64, Encoding::Rle).unwrap(),
    ];

    inode.set_size(MAX_FILE_SIZE).unwrap();

    for (index, reference) in references.iter().copied().enumerate() {
        inode.set_reference(index, reference).unwrap();
    }

    inode.set_reference(MAX_BLOCKS - 1, references[2]).unwrap();

    inode.write(&mut device, 2).unwrap();

    let opened = Inode::read(&mut device, 2).unwrap();

    assert_eq!(opened, inode);

    for (index, reference) in references.iter().copied().enumerate() {
        assert_eq!(opened.reference(index), Some(reference));
    }

    assert_eq!(opened.reference(MAX_BLOCKS - 1), Some(references[2]));
}

#[test]
fn rejects_malformed_stored_mapping() {
    let mut inode = Inode::new(InodeKind::File);

    inode.set_block(0, Some(3)).unwrap();

    let mut block = inode.encode();

    block[23] = u8::MAX;

    assert_eq!(
        Inode::decode::<core::convert::Infallible>(&block, 8),
        Err(InodeError::InvalidBlock)
    );
}

#[test]
fn rejects_compressed_reference_outside_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut inode = Inode::new(InodeKind::File);

    let reference = BlockRef::new(4, PACKED_HEADER_SIZE as u16, 32, Encoding::Rle).unwrap();

    inode.set_reference(0, reference).unwrap();

    assert_eq!(inode.write(&mut device, 2), Err(InodeError::InvalidBlock));

    assert_eq!(
        Inode::decode::<core::convert::Infallible>(&inode.encode(), 4),
        Err(InodeError::InvalidBlock)
    );
}
