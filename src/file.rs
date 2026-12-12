//! File-backed block storage.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};

/// A block device backed by a file.
pub struct FileDevice {
    file: File,
    block_count: u64,
}

impl FileDevice {
    /// Creates a new disk image with the given number of blocks.
    ///
    /// Fails if the file already exists.
    pub fn create(path: impl AsRef<Path>, block_count: u64) -> io::Result<Self> {
        let size = block_count
            .checked_mul(BLOCK_SIZE as u64)
            .ok_or(io::ErrorKind::InvalidInput)?;

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;

        file.set_len(size)?;
        file.sync_all()?;

        Ok(Self { file, block_count })
    }

    /// Opens an existing disk image.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;

        let size = file.metadata()?.len();

        if !size.is_multiple_of(BLOCK_SIZE as u64) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Disk image is not block-aligned",
            ));
        }

        Ok(Self {
            file,
            block_count: size / BLOCK_SIZE as u64,
        })
    }

    /// Seeks to the beginning of the requested block.
    fn seek_block(&mut self, id: BlockId) -> io::Result<()> {
        if id >= self.block_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Block address is out of bounds",
            ));
        }

        self.file.seek(SeekFrom::Start(id * BLOCK_SIZE as u64))?;

        Ok(())
    }
}

impl BlockDevice for FileDevice {
    type Error = io::Error;

    fn block_count(&self) -> u64 {
        self.block_count
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> io::Result<()> {
        self.seek_block(id)?;
        self.file.read_exact(block)
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> io::Result<()> {
        self.seek_block(id)?;
        self.file.write_all(block)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}

#[cfg(test)]
#[path = "tests/file.rs"]
mod tests;
