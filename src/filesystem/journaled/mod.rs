//! Journal-aware filesystem lifecycle.

mod error;
mod format;
mod transaction;
mod view;

pub use error::JournaledError;

use crate::allocator::Allocator;
use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::inode::InodeKind;
use crate::journal::Journal;
use crate::observer::NoTracking;
use crate::superblock::Superblock;
use crate::transaction::{StagedBlock, TransactionDevice};
use crate::volume::Volume;

use super::Filesystem;

/// A filesystem backed by a transactional block device.
pub type JournaledFilesystem<'a, D> = Filesystem<TransactionDevice<'a, D>>;

impl<'a, D: BlockDevice> Filesystem<TransactionDevice<'a, D>> {
    /// Formats a device with an empty journaled filesystem.
    ///
    /// Existing filesystem metadata is overwritten.
    pub fn format_journaled(
        mut device: D,
        capacity: usize,
        slots: &'a mut [StagedBlock],
    ) -> Result<Self, JournaledError<D::Error>> {
        let volume = format::format_volume(&mut device, capacity, slots.len())?;

        Self::open_volume(device, volume, slots)
    }

    /// Opens a journaled filesystem and recovers pending transactions.
    pub fn open_journaled(
        mut device: D,
        slots: &'a mut [StagedBlock],
    ) -> Result<Self, JournaledError<D::Error>> {
        let volume = Volume::open(&mut device).map_err(JournaledError::Volume)?;

        Self::open_volume(device, volume, slots)
    }

    fn open_volume(
        device: D,
        volume: Volume,
        slots: &'a mut [StagedBlock],
    ) -> Result<Self, JournaledError<D::Error>> {
        let device = TransactionDevice::open(device, Journal::new(volume.journal()), slots)
            .map_err(JournaledError::Transaction)?;

        let allocator = Allocator::open(&device)
            .map_err(FilesystemError::Allocator)
            .map_err(JournaledError::Filesystem)?;

        let root = allocator.data_start();

        let mut filesystem = Self {
            device,
            superblock: Superblock::from_volume(volume),
            allocator,
            root,
            observer: NoTracking,
        };

        let inode = filesystem.inode(root).map_err(JournaledError::Filesystem)?;

        if inode.kind() != InodeKind::Directory {
            return Err(JournaledError::Filesystem(FilesystemError::InvalidRoot));
        }

        filesystem
            .validate_references(root, &inode)
            .map_err(JournaledError::Filesystem)?;

        Ok(filesystem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::memory::MemoryDevice;
    use crate::transaction::TransactionState;

    #[test]
    fn formats_journaled_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];

        let mut fs =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 4, &mut slots).unwrap();

        assert_eq!(fs.block_count(), 10);

        let root = fs.root();

        assert_eq!(fs.inode(root).unwrap().kind(), InodeKind::Directory);

        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn reopens_journaled_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];

        let root = {
            let fs = Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 4, &mut slots)
                .unwrap();

            fs.root()
        };

        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots).unwrap();

        assert_eq!(fs.root(), root);
        assert_eq!(fs.block_count(), 10);

        assert_eq!(fs.inode(root).unwrap().kind(), InodeKind::Directory);
    }

    #[test]
    fn discovers_journal_capacity_from_disk() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut slots = [const { StagedBlock::new() }; 4];

        {
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();
        }

        let fs = Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots).unwrap();

        assert_eq!(fs.device.journal().layout().capacity(), 8);
        assert_eq!(fs.block_count(), 22);
    }

    #[test]
    fn rejects_unformatted_device() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];

        assert!(matches!(
            Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots,),
            Err(JournaledError::Volume(_))
        ));
    }

    #[test]
    fn rejects_legacy_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];

        {
            Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        }

        assert!(matches!(
            Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots,),
            Err(JournaledError::Volume(
                crate::error::SuperblockError::UnsupportedVersion
            ))
        ));
    }

    #[test]
    fn legacy_open_rejects_journaled_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];

        {
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 4, &mut slots).unwrap();
        }

        assert!(matches!(
            Filesystem::open(MemoryDevice::new(&mut blocks)),
            Err(FilesystemError::Superblock(
                crate::error::SuperblockError::UnsupportedVersion
            ))
        ));
    }
}
