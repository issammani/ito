//! Persistent filesystem object metadata.

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};

/// Address of an inode on the device.
pub type InodeId = BlockId;

/// Size of the inode header in bytes.
const HEADER_SIZE: usize = 16;

/// Size of an encoded block reference in bytes.
const REFERENCE_SIZE: usize = size_of::<BlockId>();

/// Maximum number of direct block references per inode.
pub const MAX_BLOCKS: usize = (BLOCK_SIZE - HEADER_SIZE) / REFERENCE_SIZE;

/// Maximum logical size supported by an inode.
pub const MAX_FILE_SIZE: u64 = MAX_BLOCKS as u64 * BLOCK_SIZE as u64;

/// Type of filesystem object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InodeKind {
    /// Regular file.
    File = 1,
    /// Directory.
    Directory = 2,
}

/// Error returned when accessing an inode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InodeError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The stored inode kind is invalid.
    InvalidKind,
    /// The logical size exceeds the supported limit.
    InvalidSize,
    /// The requested logical block is out of bounds.
    OutOfBounds,
    /// The stored physical block address is invalid.
    InvalidBlock,
}

/// Metadata describing a filesystem object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inode {
    kind: InodeKind,
    size: u64,
    blocks: [BlockId; MAX_BLOCKS],
}

impl Inode {
    /// Creates an empty inode.
    pub fn new(kind: InodeKind) -> Self {
        Self {
            kind,
            size: 0,
            blocks: [0; MAX_BLOCKS],
        }
    }

    /// Returns the type of filesystem object.
    pub fn kind(&self) -> InodeKind {
        self.kind
    }

    /// Returns the logical size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Updates the logical size.
    pub fn set_size(&mut self, size: u64) -> Result<(), InodeError<core::convert::Infallible>> {
        if size > MAX_FILE_SIZE {
            return Err(InodeError::InvalidSize);
        }

        self.size = size;

        Ok(())
    }

    /// Returns the physical address of a logical block.
    ///
    /// An absent reference represents an unallocated block.
    pub fn block(&self, index: usize) -> Option<BlockId> {
        self.blocks.get(index).copied().filter(|&id| id != 0)
    }

    /// Updates a logical block reference.
    ///
    /// Passing `None` clears the reference.
    pub fn set_block(
        &mut self,
        index: usize,
        id: Option<BlockId>,
    ) -> Result<(), InodeError<core::convert::Infallible>> {
        let block = self.blocks.get_mut(index).ok_or(InodeError::OutOfBounds)?;

        if id == Some(0) {
            return Err(InodeError::InvalidBlock);
        }

        *block = id.unwrap_or(0);

        Ok(())
    }

    /// Reads an inode from the device.
    pub fn read<D: BlockDevice>(device: &mut D, id: InodeId) -> Result<Self, InodeError<D::Error>> {
        if id == 0 || id >= device.block_count() {
            return Err(InodeError::InvalidBlock);
        }

        let mut block = [0; BLOCK_SIZE];

        device
            .read_block(id, &mut block)
            .map_err(InodeError::Device)?;

        Self::decode(&block, device.block_count())
    }

    /// Writes an inode to the device.
    pub fn write<D: BlockDevice>(
        &self,
        device: &mut D,
        id: InodeId,
    ) -> Result<(), InodeError<D::Error>> {
        if id == 0 || id >= device.block_count() {
            return Err(InodeError::InvalidBlock);
        }

        if self.blocks.iter().any(|&id| id >= device.block_count()) {
            return Err(InodeError::InvalidBlock);
        }

        device
            .write_block(id, &self.encode())
            .map_err(InodeError::Device)
    }

    /// Encodes the inode into its on-disk representation.
    fn encode(&self) -> Block {
        let mut block = [0; BLOCK_SIZE];

        block[0] = self.kind as u8;
        block[8..16].copy_from_slice(&self.size.to_le_bytes());

        for (bytes, id) in block[HEADER_SIZE..]
            .chunks_exact_mut(REFERENCE_SIZE)
            .zip(self.blocks.iter())
        {
            bytes.copy_from_slice(&id.to_le_bytes());
        }

        block
    }

    /// Decodes and validates an on-disk inode.
    fn decode<E>(block: &Block, block_count: u64) -> Result<Self, InodeError<E>> {
        let kind = match block[0] {
            1 => InodeKind::File,
            2 => InodeKind::Directory,
            _ => return Err(InodeError::InvalidKind),
        };

        let size = u64::from_le_bytes(block[8..16].try_into().unwrap());

        if size > MAX_FILE_SIZE {
            return Err(InodeError::InvalidSize);
        }

        let mut inode = Self::new(kind);
        inode.size = size;

        for (bytes, id) in block[HEADER_SIZE..]
            .chunks_exact(REFERENCE_SIZE)
            .zip(inode.blocks.iter_mut())
        {
            *id = BlockId::from_le_bytes(bytes.try_into().unwrap());

            if *id >= block_count {
                return Err(InodeError::InvalidBlock);
            }
        }

        Ok(inode)
    }
}

#[cfg(test)]
mod tests {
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
}
