//! Filesystem and inode lifecycle operations.

use crate::allocator::{Allocator, BlockKind};
use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::encoding::Encoding;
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
        let root = allocator.allocate_kind(&mut device, BlockKind::Inode)?;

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

        filesystem.validate_references(root, &inode)?;

        Ok(filesystem)
    }

    /// Creates an empty, unlinked filesystem object.
    pub fn create(&mut self, kind: InodeKind) -> Result<InodeId, FilesystemError<D::Error>> {
        let id = self
            .allocator
            .allocate_kind(&mut self.device, BlockKind::Inode)?;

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
        let logical_blocks = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;

        for index in 0..MAX_BLOCKS {
            let reference = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            let Some(block) = reference.address() else {
                continue;
            };

            if reference.encoding() != Encoding::Raw
                || index >= logical_blocks
                || block == id
                || block == self.root
                || block < self.allocator.data_start()
                || block >= self.block_count()
            {
                return Err(FilesystemError::InvalidReference);
            }

            if self.allocator.kind(&mut self.device, block)? != Some(BlockKind::Raw) {
                return Err(FilesystemError::InvalidReference);
            }

            if (0..index).any(|previous| inode.block(previous) == Some(block)) {
                return Err(FilesystemError::InvalidReference);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_ref::BlockRef;
    use crate::memory::MemoryDevice;
    use crate::packed::HEADER_SIZE;

    #[test]
    fn rejects_references_beyond_logical_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let physical = fs.allocator.allocate(&mut fs.device).unwrap();

        let mut inode = fs.inode(id).unwrap();
        inode.set_block(1, Some(physical)).unwrap();
        inode.set_size(1).unwrap();
        inode.write(&mut fs.device, id).unwrap();

        assert_eq!(
            fs.read(id, 0, &mut [0]),
            Err(FilesystemError::InvalidReference)
        );

        assert_eq!(fs.remove(id), Err(FilesystemError::InvalidReference));

        assert!(fs.allocator.is_allocated(&mut fs.device, physical).unwrap());
    }

    #[test]
    fn rejects_corrupted_root_on_open() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let mut inode = fs.inode(root).unwrap();
        inode.set_block(0, Some(root)).unwrap();
        inode.set_size(BLOCK_SIZE as u64).unwrap();
        inode.write(&mut fs.device, root).unwrap();

        assert!(matches!(
            Filesystem::open(fs.into_device()),
            Err(FilesystemError::InvalidReference)
        ));
    }

    #[test]
    fn rejects_non_inode_blocks_as_inodes() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for kind in [BlockKind::Raw, BlockKind::Packed] {
            let id = fs.allocator.allocate_kind(&mut fs.device, kind).unwrap();

            Inode::new(InodeKind::File)
                .write(&mut fs.device, id)
                .unwrap();

            assert_eq!(fs.inode(id), Err(FilesystemError::NotFound));
        }
    }

    #[test]
    fn rejects_non_raw_data_references() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        for kind in [BlockKind::Inode, BlockKind::Packed] {
            let physical = fs.allocator.allocate_kind(&mut fs.device, kind).unwrap();

            let mut inode = fs.inode(id).unwrap();

            inode.set_block(0, Some(physical)).unwrap();
            inode.set_size(1).unwrap();
            inode.write(&mut fs.device, id).unwrap();

            assert_eq!(fs.remove(id), Err(FilesystemError::InvalidReference));

            assert_eq!(
                fs.allocator.kind(&mut fs.device, physical).unwrap(),
                Some(kind)
            );
        }
    }

    #[test]
    fn rejects_compressed_mapping_to_raw_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let physical = fs.allocator.allocate(&mut fs.device).unwrap();

        let reference = BlockRef::new(physical, HEADER_SIZE as u16, 32, Encoding::Rle).unwrap();

        let mut inode = fs.inode(id).unwrap();

        inode.set_reference(0, reference).unwrap();
        inode.set_size(BLOCK_SIZE as u64).unwrap();
        inode.write(&mut fs.device, id).unwrap();

        assert_eq!(
            fs.read(id, 0, &mut [0]),
            Err(FilesystemError::InvalidReference)
        );

        assert_eq!(
            fs.write(id, 0, &[42]),
            Err(FilesystemError::InvalidReference)
        );

        assert_eq!(fs.remove(id), Err(FilesystemError::InvalidReference));

        assert_eq!(
            fs.allocator.kind(&mut fs.device, physical).unwrap(),
            Some(BlockKind::Raw)
        );
    }
}
