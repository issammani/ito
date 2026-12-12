//! Persistent volume geometry for journaled filesystems.

use crate::block::{BLOCK_SIZE, Block, BlockDevice};
use crate::error::SuperblockError;
use crate::journal::{JournalLayout, checksum};
use crate::superblock::SUPERBLOCK_ID;

const MAGIC: [u8; 8] = *b"ITOFS\0\0\0";
const VERSION: u32 = 4;

const MAGIC_END: usize = 8;
const VERSION_END: usize = 12;
const BLOCK_SIZE_END: usize = 16;
const BLOCK_COUNT_END: usize = 24;
const CAPACITY_END: usize = 28;
const CHECKSUM_OFFSET: usize = BLOCK_SIZE - 4;

/// Persistent geometry of a journaled Ito volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    journal: JournalLayout,
}

impl Volume {
    /// Constructs volume geometry without modifying the device.
    pub const fn new(journal: JournalLayout) -> Self {
        Self { journal }
    }

    /// Total physical device capacity in blocks.
    pub const fn block_count(&self) -> u64 {
        self.journal.end()
    }

    /// Number of blocks visible to the filesystem.
    ///
    /// Includes filesystem metadata but excludes the journal.
    pub const fn filesystem_block_count(&self) -> u64 {
        self.journal.start()
    }

    /// Persistent journal geometry.
    pub const fn journal(&self) -> JournalLayout {
        self.journal
    }

    /// Writes the volume header to the underlying physical device.
    ///
    /// The caller must initialize filesystem metadata and the
    /// journal before publishing this header.
    pub fn write<D: BlockDevice>(&self, device: &mut D) -> Result<(), SuperblockError<D::Error>> {
        if device.block_count() != self.block_count() {
            return Err(SuperblockError::InvalidBlockCount);
        }

        device
            .write_block(SUPERBLOCK_ID, &self.encode())
            .map_err(SuperblockError::Device)?;

        device.flush().map_err(SuperblockError::Device)
    }

    /// Reads and validates persistent volume geometry.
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

    fn encode(&self) -> Block {
        let mut block = [0; BLOCK_SIZE];

        block[..MAGIC_END].copy_from_slice(&MAGIC);

        block[MAGIC_END..VERSION_END].copy_from_slice(&VERSION.to_le_bytes());

        block[VERSION_END..BLOCK_SIZE_END].copy_from_slice(&(BLOCK_SIZE as u32).to_le_bytes());

        block[BLOCK_SIZE_END..BLOCK_COUNT_END].copy_from_slice(&self.block_count().to_le_bytes());

        block[BLOCK_COUNT_END..CAPACITY_END]
            .copy_from_slice(&(self.journal.capacity() as u32).to_le_bytes());

        let crc = checksum(&block[..CHECKSUM_OFFSET]);

        block[CHECKSUM_OFFSET..].copy_from_slice(&crc.to_le_bytes());

        block
    }

    fn decode<E>(block: &Block, device_block_count: u64) -> Result<Self, SuperblockError<E>> {
        if block[..MAGIC_END] != MAGIC {
            return Err(SuperblockError::InvalidMagic);
        }

        let version = u32::from_le_bytes(block[MAGIC_END..VERSION_END].try_into().unwrap());

        if version != VERSION {
            return Err(SuperblockError::UnsupportedVersion);
        }

        let block_size = u32::from_le_bytes(block[VERSION_END..BLOCK_SIZE_END].try_into().unwrap());

        if block_size != BLOCK_SIZE as u32 {
            return Err(SuperblockError::InvalidBlockSize);
        }

        let expected = u32::from_le_bytes(block[CHECKSUM_OFFSET..].try_into().unwrap());

        if checksum(&block[..CHECKSUM_OFFSET]) != expected {
            return Err(SuperblockError::InvalidBlockCount);
        }

        let block_count =
            u64::from_le_bytes(block[BLOCK_SIZE_END..BLOCK_COUNT_END].try_into().unwrap());

        if block_count != device_block_count {
            return Err(SuperblockError::InvalidBlockCount);
        }

        let capacity = u32::from_le_bytes(block[BLOCK_COUNT_END..CAPACITY_END].try_into().unwrap());

        let journal = JournalLayout::new(block_count, capacity as usize)
            .map_err(|_| SuperblockError::InvalidBlockCount)?;

        Ok(Self::new(journal))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDevice;

    #[test]
    fn volume_geometry() {
        let volume = Volume::new(JournalLayout::new(32, 4).unwrap());

        assert_eq!(volume.block_count(), 32);
        assert_eq!(volume.filesystem_block_count(), 26);
        assert_eq!(volume.journal().capacity(), 4);
    }

    #[test]
    fn persists_volume_geometry() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut device = MemoryDevice::new(&mut blocks);

        let volume = Volume::new(JournalLayout::new(32, 4).unwrap());

        volume.write(&mut device).unwrap();

        assert_eq!(Volume::open(&mut device), Ok(volume));
    }

    #[test]
    fn preserves_other_blocks() {
        let mut blocks = [[42; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        let volume = Volume::new(JournalLayout::new(16, 4).unwrap());

        volume.write(&mut device).unwrap();

        assert_eq!(blocks[1..], [[42; BLOCK_SIZE]; 15]);
    }

    #[test]
    fn rejects_mismatched_device_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        let volume = Volume::new(JournalLayout::new(32, 4).unwrap());

        assert_eq!(
            volume.write(&mut device),
            Err(SuperblockError::InvalidBlockCount)
        );
    }

    #[test]
    fn rejects_previous_format() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        crate::superblock::Superblock::format(&mut device).unwrap();

        assert_eq!(
            Volume::open(&mut device),
            Err(SuperblockError::UnsupportedVersion)
        );
    }

    #[test]
    fn rejects_corrupted_geometry() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];

        let volume = Volume::new(JournalLayout::new(16, 4).unwrap());

        blocks[0] = volume.encode();
        blocks[0][BLOCK_COUNT_END] ^= 1;

        let mut device = MemoryDevice::new(&mut blocks);

        assert_eq!(
            Volume::open(&mut device),
            Err(SuperblockError::InvalidBlockCount)
        );
    }

    #[test]
    fn rejects_invalid_journal_capacity() {
        let volume = Volume::new(JournalLayout::new(16, 4).unwrap());

        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut header = volume.encode();

        header[BLOCK_COUNT_END..CAPACITY_END].copy_from_slice(&0u32.to_le_bytes());

        let crc = checksum(&header[..CHECKSUM_OFFSET]);

        header[CHECKSUM_OFFSET..].copy_from_slice(&crc.to_le_bytes());

        blocks[0] = header;

        let mut device = MemoryDevice::new(&mut blocks);

        assert_eq!(
            Volume::open(&mut device),
            Err(SuperblockError::InvalidBlockCount)
        );
    }

    #[test]
    fn rejects_resized_device() {
        let volume = Volume::new(JournalLayout::new(16, 4).unwrap());

        let mut blocks = [[0; BLOCK_SIZE]; 32];
        blocks[0] = volume.encode();

        let mut device = MemoryDevice::new(&mut blocks);

        assert_eq!(
            Volume::open(&mut device),
            Err(SuperblockError::InvalidBlockCount)
        );
    }
}
