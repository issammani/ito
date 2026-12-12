//! High-level filesystem operations.

use crate::allocator::{Allocator, AllocatorError};
use crate::block::BlockDevice;
use crate::inode::{Inode, InodeError, InodeId, InodeKind, MAX_BLOCKS};
use crate::superblock::{Superblock, SuperblockError};

/// Error returned by a filesystem operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesystemError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// A superblock operation failed.
    Superblock(SuperblockError<E>),
    /// A block allocation operation failed.
    Allocator(AllocatorError<E>),
    /// An inode operation failed.
    Inode(InodeError<E>),
    /// The requested inode does not exist.
    NotFound,
    /// The root directory is invalid.
    InvalidRoot,
    /// The root directory cannot be removed.
    RemoveRoot,
    /// The directory is not empty.
    DirectoryNotEmpty,
    /// The inode contains invalid block references.
    InvalidReference,
}

/// An Ito filesystem backed by a block device.
pub struct Filesystem<D: BlockDevice> {
    device: D,
    superblock: Superblock,
    allocator: Allocator,
    root: InodeId,
}

impl<D: BlockDevice> Filesystem<D> {
    /// Formats a device with an empty filesystem.
    ///
    /// Existing filesystem metadata is overwritten.
    pub fn format(mut device: D) -> Result<Self, FilesystemError<D::Error>> {
        // Validate capacity before modifying the device.
        Allocator::open(&device).map_err(FilesystemError::Allocator)?;

        let allocator = Allocator::format(&mut device).map_err(FilesystemError::Allocator)?;

        let root = allocator
            .allocate(&mut device)
            .map_err(FilesystemError::Allocator)?;

        Inode::new(InodeKind::Directory)
            .write(&mut device, root)
            .map_err(FilesystemError::Inode)?;

        device.flush().map_err(FilesystemError::Device)?;

        let superblock = Superblock::format(&mut device).map_err(FilesystemError::Superblock)?;

        Ok(Self {
            device,
            superblock,
            allocator,
            root,
        })
    }

    /// Opens an existing filesystem.
    pub fn open(mut device: D) -> Result<Self, FilesystemError<D::Error>> {
        let superblock = Superblock::open(&mut device).map_err(FilesystemError::Superblock)?;

        let allocator = Allocator::open(&device).map_err(FilesystemError::Allocator)?;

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

    /// Returns the root directory inode.
    pub fn root(&self) -> InodeId {
        self.root
    }

    /// Returns the total number of physical blocks.
    pub fn block_count(&self) -> u64 {
        self.superblock.block_count()
    }

    /// Reads an allocated inode.
    pub fn inode(&mut self, id: InodeId) -> Result<Inode, FilesystemError<D::Error>> {
        if id < self.allocator.data_start() || id >= self.block_count() {
            return Err(FilesystemError::NotFound);
        }

        if !self
            .allocator
            .is_allocated(&mut self.device, id)
            .map_err(FilesystemError::Allocator)?
        {
            return Err(FilesystemError::NotFound);
        }

        Inode::read(&mut self.device, id).map_err(FilesystemError::Inode)
    }

    /// Creates an empty, unlinked filesystem object.
    pub fn create(&mut self, kind: InodeKind) -> Result<InodeId, FilesystemError<D::Error>> {
        let id = self
            .allocator
            .allocate(&mut self.device)
            .map_err(FilesystemError::Allocator)?;

        if let Err(error) = Inode::new(kind).write(&mut self.device, id) {
            self.allocator
                .free(&mut self.device, id)
                .map_err(FilesystemError::Allocator)?;

            return Err(FilesystemError::Inode(error));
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

        // Validate all references before modifying allocation state.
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

            if !self
                .allocator
                .is_allocated(&mut self.device, block)
                .map_err(FilesystemError::Allocator)?
            {
                return Err(FilesystemError::InvalidReference);
            }

            if (0..index).any(|previous| inode.block(previous) == Some(block)) {
                return Err(FilesystemError::InvalidReference);
            }
        }

        for index in 0..MAX_BLOCKS {
            if let Some(block) = inode.block(index) {
                self.allocator
                    .free(&mut self.device, block)
                    .map_err(FilesystemError::Allocator)?;
            }
        }

        self.allocator
            .free(&mut self.device, id)
            .map_err(FilesystemError::Allocator)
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
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::memory::MemoryDevice;

    #[test]
    fn formats_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        assert_eq!(filesystem.block_count(), 8);
        assert_eq!(filesystem.root(), 2);
    }

    #[test]
    fn creates_root_directory() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = filesystem.inode(filesystem.root()).unwrap();

        assert_eq!(root.kind(), InodeKind::Directory);
        assert_eq!(root.size(), 0);
    }

    #[test]
    fn opens_existing_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();
        let root = filesystem.inode(filesystem.root()).unwrap();

        assert_eq!(root.kind(), InodeKind::Directory);
        assert_eq!(filesystem.block_count(), 8);
    }

    #[test]
    fn rejects_unformatted_device() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];

        assert!(matches!(
            Filesystem::open(MemoryDevice::new(&mut blocks)),
            Err(FilesystemError::Superblock(SuperblockError::InvalidMagic))
        ));
    }

    #[test]
    fn rejects_small_device() {
        let mut blocks = [[0; BLOCK_SIZE]; 2];

        assert!(matches!(
            Filesystem::format(MemoryDevice::new(&mut blocks)),
            Err(FilesystemError::Allocator(AllocatorError::DeviceTooSmall))
        ));
    }

    #[test]
    fn rejects_invalid_root() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = filesystem.root();
        let mut device = filesystem.into_device();

        Inode::new(InodeKind::File)
            .write(&mut device, root)
            .unwrap();

        assert!(matches!(
            Filesystem::open(device),
            Err(FilesystemError::InvalidRoot)
        ));
    }

    #[test]
    fn creates_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();
        let inode = filesystem.inode(id).unwrap();

        assert_eq!(inode.kind(), InodeKind::File);
        assert_eq!(inode.size(), 0);
    }

    #[test]
    fn creates_directory() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::Directory).unwrap();
        let inode = filesystem.inode(id).unwrap();

        assert_eq!(inode.kind(), InodeKind::Directory);
        assert_eq!(inode.size(), 0);
    }

    #[test]
    fn creates_distinct_inodes() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let first = filesystem.create(InodeKind::File).unwrap();
        let second = filesystem.create(InodeKind::File).unwrap();

        assert_ne!(first, second);
        assert_ne!(first, filesystem.root());
        assert_ne!(second, filesystem.root());
    }

    #[test]
    fn removes_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        filesystem.remove(id).unwrap();

        assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
    }

    #[test]
    fn removes_empty_directory() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::Directory).unwrap();

        filesystem.remove(id).unwrap();

        assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
    }

    #[test]
    fn reuses_removed_inode() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        filesystem.remove(id).unwrap();

        assert_eq!(filesystem.create(InodeKind::File).unwrap(), id);
    }

    #[test]
    fn rejects_root_removal() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        assert_eq!(
            filesystem.remove(filesystem.root()),
            Err(FilesystemError::RemoveRoot)
        );
    }

    #[test]
    fn rejects_nonempty_directory_removal() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::Directory).unwrap();
        let mut inode = filesystem.inode(id).unwrap();

        inode.set_size(1).unwrap();
        inode.write(&mut filesystem.device, id).unwrap();

        assert_eq!(
            filesystem.remove(id),
            Err(FilesystemError::DirectoryNotEmpty)
        );
    }

    #[test]
    fn rejects_missing_inode() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for id in [0, 1, 3, 8, u64::MAX] {
            assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
        }
    }

    #[test]
    fn rejects_double_removal() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        filesystem.remove(id).unwrap();

        assert_eq!(filesystem.remove(id), Err(FilesystemError::NotFound));
    }

    #[test]
    fn reports_out_of_space() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        filesystem.create(InodeKind::File).unwrap();

        assert_eq!(
            filesystem.create(InodeKind::File),
            Err(FilesystemError::Allocator(AllocatorError::OutOfSpace))
        );
    }

    #[test]
    fn releases_inode_data_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        let data = filesystem
            .allocator
            .allocate(&mut filesystem.device)
            .unwrap();

        let mut inode = filesystem.inode(id).unwrap();

        inode.set_block(0, Some(data)).unwrap();
        inode.set_size(1).unwrap();
        inode.write(&mut filesystem.device, id).unwrap();

        filesystem.remove(id).unwrap();

        assert!(
            !filesystem
                .allocator
                .is_allocated(&mut filesystem.device, data)
                .unwrap()
        );
    }

    #[test]
    fn rejects_duplicate_block_references() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        let data = filesystem
            .allocator
            .allocate(&mut filesystem.device)
            .unwrap();

        let mut inode = filesystem.inode(id).unwrap();

        inode.set_block(0, Some(data)).unwrap();
        inode.set_block(1, Some(data)).unwrap();
        inode.write(&mut filesystem.device, id).unwrap();

        assert_eq!(
            filesystem.remove(id),
            Err(FilesystemError::InvalidReference)
        );

        assert!(
            filesystem
                .allocator
                .is_allocated(&mut filesystem.device, data)
                .unwrap()
        );
    }

    #[test]
    fn inode_persists_after_reopening() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        filesystem.flush().unwrap();

        let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();

        assert_eq!(filesystem.inode(id).unwrap().kind(), InodeKind::File);
    }

    #[test]
    fn removal_persists_after_reopening() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = filesystem.create(InodeKind::File).unwrap();

        filesystem.remove(id).unwrap();
        filesystem.flush().unwrap();

        let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();

        assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
    }
}
