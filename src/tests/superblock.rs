use super::*;
use crate::memory::MemoryDevice;

#[test]
fn format_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);

    let superblock = Superblock::format(&mut device).unwrap();

    assert_eq!(superblock.block_count(), 4);
}

#[test]
fn open_formatted_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);

    let formatted = Superblock::format(&mut device).unwrap();
    let opened = Superblock::open(&mut device).unwrap();

    assert_eq!(formatted, opened);
}

#[test]
fn metadata_persists_in_backing_storage() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    {
        let mut device = MemoryDevice::new(&mut blocks);
        Superblock::format(&mut device).unwrap();
    }

    let mut device = MemoryDevice::new(&mut blocks);
    let superblock = Superblock::open(&mut device).unwrap();

    assert_eq!(superblock.block_count(), 4);
}

#[test]
fn rejects_empty_device() {
    let mut blocks = [];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::format(&mut device),
        Err(SuperblockError::DeviceTooSmall)
    );
}

#[test]
fn rejects_single_block_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::format(&mut device),
        Err(SuperblockError::DeviceTooSmall)
    );
}

#[test]
fn rejects_unformatted_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::open(&mut device),
        Err(SuperblockError::InvalidMagic)
    );
}

#[test]
fn rejects_unsupported_version() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    {
        let mut device = MemoryDevice::new(&mut blocks);
        Superblock::format(&mut device).unwrap();
    }

    blocks[0][8..12].copy_from_slice(&(VERSION + 1).to_le_bytes());

    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::open(&mut device),
        Err(SuperblockError::UnsupportedVersion)
    );
}

#[test]
fn rejects_invalid_block_size() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    {
        let mut device = MemoryDevice::new(&mut blocks);
        Superblock::format(&mut device).unwrap();
    }

    blocks[0][12..16].copy_from_slice(&512u32.to_le_bytes());

    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::open(&mut device),
        Err(SuperblockError::InvalidBlockSize)
    );
}

#[test]
fn rejects_invalid_block_count() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];

    {
        let mut device = MemoryDevice::new(&mut blocks);
        Superblock::format(&mut device).unwrap();
    }

    blocks[0][16..24].copy_from_slice(&8u64.to_le_bytes());

    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        Superblock::open(&mut device),
        Err(SuperblockError::InvalidBlockCount)
    );
}

#[test]
fn format_preserves_other_blocks() {
    let mut blocks = [[42; BLOCK_SIZE]; 4];
    let mut device = MemoryDevice::new(&mut blocks);

    Superblock::format(&mut device).unwrap();

    assert_eq!(blocks[1..], [[42; BLOCK_SIZE]; 3]);
}

#[test]
fn on_disk_representation() {
    let superblock = Superblock { block_count: 4 };
    let block = superblock.encode();

    assert_eq!(&block[0..8], b"ITOFS\0\0\0");
    assert_eq!(&block[8..12], &3u32.to_le_bytes());
    assert_eq!(&block[12..16], &4096u32.to_le_bytes());
    assert_eq!(&block[16..24], &4u64.to_le_bytes());
    assert!(block[24..].iter().all(|&byte| byte == 0));
}

#[test]
fn rejects_previous_versions() {
    for version in [1u32, 2u32] {
        let mut blocks = [[0; BLOCK_SIZE]; 4];

        {
            let mut device = MemoryDevice::new(&mut blocks);
            Superblock::format(&mut device).unwrap();
        }

        blocks[0][8..12].copy_from_slice(&version.to_le_bytes());

        let mut device = MemoryDevice::new(&mut blocks);

        assert_eq!(
            Superblock::open(&mut device),
            Err(SuperblockError::UnsupportedVersion)
        );
    }
}
