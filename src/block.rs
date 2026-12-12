//! Block storage abstraction.

/// Size of a logical block in bytes.
/// NOTE(Issam: We can make thi configurable later.
pub const BLOCK_SIZE: usize = 4096;

/// Address of a block within a device.
pub type BlockId = u64;

/// A fixed-size logical block.
pub type Block = [u8; BLOCK_SIZE];

/// A block-addressable storage device.
pub trait BlockDevice {
    /// Error returned by the underlying device.
    type Error;

    /// Returns the total number of addressable blocks.
    fn block_count(&self) -> u64;

    /// Reads a block into the provided buffer.
    fn read_block(&mut self, id: BlockId, block: &mut Block) -> Result<(), Self::Error>;

    /// Writes a block from the provided buffer.
    fn write_block(&mut self, id: BlockId, block: &Block) -> Result<(), Self::Error>;

    /// Ensures pending writes are persisted by the device.
    fn flush(&mut self) -> Result<(), Self::Error>;
}
