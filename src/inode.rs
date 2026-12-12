//! Persistent filesystem object metadata.

pub use crate::error::InodeError;

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};
use crate::block_ref::BlockRef;
use crate::mapping::{BlockMapping, MAPPING_SIZE};

/// Address of an inode on the device.
pub type InodeId = BlockId;

/// Size of the inode header in bytes.
const HEADER_SIZE: usize = 16;

/// Maximum number of direct block references per inode.
pub const MAX_BLOCKS: usize = (BLOCK_SIZE - HEADER_SIZE) / MAPPING_SIZE;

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

/// Metadata describing a filesystem object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inode {
    kind: InodeKind,
    size: u64,
    blocks: [BlockMapping; MAX_BLOCKS],
}

impl Inode {
    /// Creates an empty inode.
    pub fn new(kind: InodeKind) -> Self {
        Self {
            kind,
            size: 0,
            blocks: [BlockMapping::zero(); MAX_BLOCKS],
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
    /// For compressed blocks, this is the containing packed page.
    /// Use `reference` to obtain the complete physical representation.
    pub fn block(&self, index: usize) -> Option<BlockId> {
        self.reference(index)?.address()
    }

    /// Updates a logical block with a raw physical address.
    ///
    /// Passing `None` clears the reference.
    pub fn set_block(
        &mut self,
        index: usize,
        id: Option<BlockId>,
    ) -> Result<(), InodeError<core::convert::Infallible>> {
        if index >= MAX_BLOCKS {
            return Err(InodeError::OutOfBounds);
        }

        let reference = match id {
            Some(id) => BlockRef::raw(id).ok_or(InodeError::InvalidBlock)?,
            None => BlockRef::zero(),
        };

        self.set_reference(index, reference)
    }

    /// Returns the physical representation of a logical block.
    ///
    /// An unallocated logical block has a zero reference.
    /// Returns `None` for an out-of-bounds index.
    pub fn reference(&self, index: usize) -> Option<BlockRef> {
        self.blocks.get(index)?.reference()
    }

    /// Updates the physical representation of a logical block.
    pub fn set_reference(
        &mut self,
        index: usize,
        reference: BlockRef,
    ) -> Result<(), InodeError<core::convert::Infallible>> {
        let block = self.blocks.get_mut(index).ok_or(InodeError::OutOfBounds)?;

        *block = BlockMapping::new(reference).ok_or(InodeError::InvalidBlock)?;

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

        for mapping in &self.blocks {
            Self::validate_mapping(mapping, device.block_count())?;
        }

        device
            .write_block(id, &self.encode())
            .map_err(InodeError::Device)
    }

    /// Validates a mapping against the device capacity.
    fn validate_mapping<E>(mapping: &BlockMapping, block_count: u64) -> Result<(), InodeError<E>> {
        let reference = mapping.reference().ok_or(InodeError::InvalidBlock)?;

        if reference
            .address()
            .is_some_and(|address| address >= block_count)
        {
            return Err(InodeError::InvalidBlock);
        }

        Ok(())
    }

    /// Encodes the inode into its on-disk representation.
    fn encode(&self) -> Block {
        let mut block = [0; BLOCK_SIZE];

        block[0] = self.kind as u8;
        block[8..16].copy_from_slice(&self.size.to_le_bytes());

        for (bytes, mapping) in block[HEADER_SIZE..]
            .chunks_exact_mut(MAPPING_SIZE)
            .zip(self.blocks.iter())
        {
            bytes.copy_from_slice(&mapping.encode());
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

        for (bytes, mapping) in block[HEADER_SIZE..]
            .chunks_exact(MAPPING_SIZE)
            .zip(inode.blocks.iter_mut())
        {
            let decoded =
                BlockMapping::decode(bytes.try_into().unwrap()).ok_or(InodeError::InvalidBlock)?;

            Self::validate_mapping(&decoded, block_count)?;

            *mapping = decoded;
        }

        Ok(inode)
    }
}

#[cfg(test)]
#[path = "tests/inode.rs"]
mod tests;
