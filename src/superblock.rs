//! On-disk filesystem metadata.

pub use crate::error::SuperblockError;

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};
use crate::volume::Volume;

/// Signature identifying an Ito filesystem.
const MAGIC: [u8; 8] = *b"ITOFS\0\0\0";

/// Legacy non-journaled on-disk format version.
const VERSION: u32 = 3;

/// Location of the superblock.
pub const SUPERBLOCK_ID: BlockId = 0;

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

    /// Derives filesystem-visible geometry from a journaled volume.
    pub(crate) const fn from_volume(volume: Volume) -> Self {
        Self {
            block_count: volume.filesystem_block_count(),
        }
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
#[path = "tests/superblock.rs"]
mod tests;
