//! Restricted block device view used during formatting.

use crate::block::{Block, BlockDevice, BlockId};
use crate::transaction::TransactionError;

/// A temporary view of the filesystem-visible device region.
pub(super) struct FormatView<'a, D> {
    device: &'a mut D,
    block_count: u64,
}

impl<'a, D: BlockDevice> FormatView<'a, D> {
    pub(super) const fn new(device: &'a mut D, block_count: u64) -> Self {
        Self {
            device,
            block_count,
        }
    }
}

impl<D: BlockDevice> BlockDevice for FormatView<'_, D> {
    type Error = TransactionError<D::Error>;

    fn block_count(&self) -> u64 {
        self.block_count
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> Result<(), Self::Error> {
        if id >= self.block_count {
            return Err(TransactionError::InvalidAddress);
        }

        self.device
            .read_block(id, block)
            .map_err(TransactionError::Device)
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> Result<(), Self::Error> {
        if id == 0 || id >= self.block_count {
            return Err(TransactionError::InvalidAddress);
        }

        self.device
            .write_block(id, block)
            .map_err(TransactionError::Device)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.device.flush().map_err(TransactionError::Device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::memory::MemoryDevice;

    #[test]
    fn exposes_restricted_capacity() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let view = FormatView::new(&mut device, 10);

        assert_eq!(view.block_count(), 10);
    }

    #[test]
    fn writes_visible_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let mut view = FormatView::new(&mut device, 10);

        view.write_block(9, &[42; BLOCK_SIZE]).unwrap();

        assert_eq!(blocks[9], [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_hidden_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let mut view = FormatView::new(&mut device, 10);
        let mut output = [0; BLOCK_SIZE];

        assert_eq!(
            view.read_block(10, &mut output),
            Err(TransactionError::InvalidAddress)
        );

        assert_eq!(
            view.write_block(10, &[42; BLOCK_SIZE]),
            Err(TransactionError::InvalidAddress)
        );
    }

    #[test]
    fn protects_volume_header() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let mut view = FormatView::new(&mut device, 10);

        assert_eq!(
            view.write_block(0, &[42; BLOCK_SIZE]),
            Err(TransactionError::InvalidAddress)
        );
    }
}
