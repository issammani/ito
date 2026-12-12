//! On-disk filesystem metadata.

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};

/// Signature identifying an Ito filesystem.
const MAGIC: [u8; 8] = *b"ITOFS\0\0\0";

/// Current on-disk format version.
const VERSION: u32 = 1;

/// Location of the superblock.
pub const SUPERBLOCK_ID: BlockId = 0;

/// Error returned when accessing filesystem metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperblockError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The device has insufficient capacity.
    DeviceTooSmall,
    /// The device does not contain an Ito superblock.
    InvalidMagic,
    /// The on-disk format version is unsupported.
    UnsupportedVersion,
    /// The stored block size is unsupported.
    InvalidBlockSize,
    /// The stored block count does not match the device.
    InvalidBlockCount,
}

/// Metadata describing a formatted Ito device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    block_count: u64,
}

impl Superblock {
    /// Returns the total number of blocks in the filesystem.
    pub fn block_count(&self) -> u64 {
        self.block_count
    }

    /// Initializes a device with an Ito superblock.
    ///
    /// Overwrites the existing superblock, if present.
    pub fn format<D: BlockDevice>(device: &mut D) -> Result<Self, SuperblockError<D::Error>> {
        let block_count = device.block_count();

        if block_count < 2 {
            return Err(SuperblockError::DeviceTooSmall);
        }

        let superblock = Self { block_count };

        device
            .write_block(SUPERBLOCK_ID, &superblock.encode())
            .map_err(SuperblockError::Device)?;

        device.flush().map_err(SuperblockError::Device)?;

        Ok(superblock)
    }

    /// Reads and validates an existing superblock.
    pub fn open<D: BlockDevice>(device: &mut D) -> Result<Self, SuperblockError<D::Error>> {
        if device.block_count() < 2 {
            return Err(SuperblockError::DeviceTooSmall);
        }

        let mut block = [0; BLOCK_SIZE];

        device
            .read_block(SUPERBLOCK_ID, &mut block)
            .map_err(SuperblockError::Device)?;

        Self::decode(&block, device.block_count())
    }

    /// Encodes the superblock into its on-disk representation.
    fn encode(&self) -> Block {
        let mut block = [0; BLOCK_SIZE];

        block[0..8].copy_from_slice(&MAGIC);
        block[8..12].copy_from_slice(&VERSION.to_le_bytes());
        block[12..16].copy_from_slice(&(BLOCK_SIZE as u32).to_le_bytes());
        block[16..24].copy_from_slice(&self.block_count.to_le_bytes());

        block
    }

    /// Decodes and validates an on-disk superblock.
    fn decode<E>(block: &Block, device_block_count: u64) -> Result<Self, SuperblockError<E>> {
        if block[0..8] != MAGIC {
            return Err(SuperblockError::InvalidMagic);
        }

        let version = u32::from_le_bytes(block[8..12].try_into().unwrap());

        if version != VERSION {
            return Err(SuperblockError::UnsupportedVersion);
        }

        let block_size = u32::from_le_bytes(block[12..16].try_into().unwrap());

        if block_size != BLOCK_SIZE as u32 {
            return Err(SuperblockError::InvalidBlockSize);
        }

        let block_count = u64::from_le_bytes(block[16..24].try_into().unwrap());

        if block_count < 2 || block_count != device_block_count {
            return Err(SuperblockError::InvalidBlockCount);
        }

        Ok(Self { block_count })
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(&block[8..12], &1u32.to_le_bytes());
        assert_eq!(&block[12..16], &4096u32.to_le_bytes());
        assert_eq!(&block[16..24], &4u64.to_le_bytes());
        assert!(block[24..].iter().all(|&byte| byte == 0));
    }
}
