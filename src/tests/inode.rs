use super::*;
use crate::memory::MemoryDevice;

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
