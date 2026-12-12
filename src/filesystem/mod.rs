//! High-level filesystem operations.

use crate::allocator::{Allocator, BlockKind};
use crate::block::BlockDevice;
use crate::inode::{Inode, InodeId};
use crate::observer::{AccessObserver, NoTracking};
use crate::superblock::Superblock;

pub use crate::error::FilesystemError;

mod directory;
mod io;
mod journaled;
mod lifecycle;
mod observer;
mod optimization;
mod path;
mod physical;
mod relocation;
mod rename;
mod resize;
mod statistics;
mod storage;

pub use journaled::{JournaledError, JournaledFilesystem};
pub use relocation::RelocationTarget;
pub use statistics::FilesystemStatistics;

/// An Ito filesystem backed by a block device.
///
/// Access observation is optional and disabled by default.
pub struct Filesystem<D: BlockDevice, T: AccessObserver = NoTracking> {
    device: D,
    superblock: Superblock,
    allocator: Allocator,
    root: InodeId,
    observer: T,
}

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Returns the root directory inode.
    pub fn root(&self) -> InodeId {
        self.root
    }

    /// Returns the number of filesystem-visible physical blocks.
    ///
    /// Reserved journal blocks are excluded.
    pub fn block_count(&self) -> u64 {
        self.superblock.block_count()
    }

    /// Reads an allocated inode.
    pub fn inode(&mut self, id: InodeId) -> Result<Inode, FilesystemError<D::Error>> {
        if id < self.allocator.data_start() || id >= self.block_count() {
            return Err(FilesystemError::NotFound);
        }

        if self.allocator.kind(&mut self.device, id)? != Some(BlockKind::Inode) {
            return Err(FilesystemError::NotFound);
        }

        Ok(Inode::read(&mut self.device, id)?)
    }

    /// Persists pending filesystem writes.
    pub fn flush(&mut self) -> Result<(), FilesystemError<D::Error>> {
        self.device.flush().map_err(FilesystemError::Device)
    }

    /// Consumes the filesystem and returns its underlying device.
    ///
    /// Does not implicitly flush pending writes.
    pub fn into_device(self) -> D {
        self.device
    }
}

#[cfg(test)]
mod tests;
