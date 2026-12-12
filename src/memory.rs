//! In-memory block storage.

pub use crate::error::MemoryError;

use crate::block::{Block, BlockDevice, BlockId};

/// A block device backed by a mutable slice of blocks.
pub struct MemoryDevice<'a> {
    blocks: &'a mut [Block],
}

impl<'a> MemoryDevice<'a> {
    pub fn new(blocks: &'a mut [Block]) -> Self {
        Self { blocks }
    }

    /// Converts a block address into a valid slice index.
    fn index(&self, id: BlockId) -> Result<usize, MemoryError> {
        let index = usize::try_from(id).map_err(|_| MemoryError::OutOfBounds)?;

        if index >= self.blocks.len() {
            return Err(MemoryError::OutOfBounds);
        }

        Ok(index)
    }
}

impl BlockDevice for MemoryDevice<'_> {
    type Error = MemoryError;

    fn block_count(&self) -> u64 {
        self.blocks.len() as u64
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> Result<(), Self::Error> {
        let index = self.index(id)?;
        block.copy_from_slice(&self.blocks[index]);
        Ok(())
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> Result<(), Self::Error> {
        let index = self.index(id)?;
        self.blocks[index].copy_from_slice(block);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/memory.rs"]
mod tests;
