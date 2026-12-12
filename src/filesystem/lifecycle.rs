//! Filesystem and inode lifecycle operations.

use crate::allocator::Allocator;
use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeId, InodeKind, MAX_BLOCKS};
use crate::superblock::Superblock;

use super::Filesystem;

impl<D: BlockDevice> Filesystem<D> {
    /// Formats a device with an empty filesystem.
    ///
    /// Existing filesystem metadata is overwritten.
    pub fn format(mut device: D) -> Result<Self, FilesystemError<D::Error>> {
        // Validate capacity before modifying the device.
        Allocator::open(&device)?;

        let allocator = Allocator::format(&mut device)?;
        let root = allocator.allocate(&mut device)?;

        Inode::new(InodeKind::Directory).write(&mut device, root)?;

        device.flush().map_err(FilesystemError::Device)?;

        let superblock = Superblock::format(&mut device)?;

        Ok(Self {
            device,
            superblock,
            allocator,
            root,
        })
    }

    /// Opens an existing filesystem.
    pub fn open(mut device: D) -> Result<Self, FilesystemError<D::Error>> {
        let superblock = Superblock::open(&mut device)?;
        let allocator = Allocator::open(&device)?;
        let root = allocator.data_start();

        let mut filesystem = Self {
            device,
            superblock,
            allocator,
            root,
        };

        let inode = filesystem.inode(root)?;

        if inode.kind() != InodeKind::Directory {
            return Err(FilesystemError::InvalidRoot);
        }

        Ok(filesystem)
    }

    /// Creates an empty, unlinked filesystem object.
    pub fn create(&mut self, kind: InodeKind) -> Result<InodeId, FilesystemError<D::Error>> {
        let id = self.allocator.allocate(&mut self.device)?;

        if let Err(error) = Inode::new(kind).write(&mut self.device, id) {
            self.allocator.free(&mut self.device, id)?;

            return Err(error.into());
        }

        Ok(id)
    }

    /// Removes an unlinked filesystem object and releases its blocks.
    ///
    /// Non-empty directories cannot be removed.
    pub fn remove(&mut self, id: InodeId) -> Result<(), FilesystemError<D::Error>> {
        if id == self.root {
            return Err(FilesystemError::RemoveRoot);
        }

        let inode = self.inode(id)?;

        if inode.kind() == InodeKind::Directory && inode.size() != 0 {
            return Err(FilesystemError::DirectoryNotEmpty);
        }

        self.validate_references(id, &inode)?;

        for index in 0..MAX_BLOCKS {
            if let Some(block) = inode.block(index) {
                self.allocator.free(&mut self.device, block)?;
            }
        }

        self.allocator.free(&mut self.device, id)?;

        Ok(())
    }

    /// Validates all block references before modifying allocation state.
    pub(super) fn validate_references(
        &mut self,
        id: InodeId,
        inode: &Inode,
    ) -> Result<(), FilesystemError<D::Error>> {
        for index in 0..MAX_BLOCKS {
            let Some(block) = inode.block(index) else {
                continue;
            };

            if block == id
                || block == self.root
                || block < self.allocator.data_start()
                || block >= self.block_count()
            {
                return Err(FilesystemError::InvalidReference);
            }

            if !self.allocator.is_allocated(&mut self.device, block)? {
                return Err(FilesystemError::InvalidReference);
            }

            if (0..index).any(|previous| inode.block(previous) == Some(block)) {
                return Err(FilesystemError::InvalidReference);
            }
        }

        Ok(())
    }
}
