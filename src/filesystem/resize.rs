//! File resizing and truncation.

use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::inode::{InodeId, InodeKind, MAX_FILE_SIZE};
use crate::observer::AccessObserver;

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Changes the logical size of a regular file.
    ///
    /// Shrinking releases unused physical storage and clears
    /// trailing bytes in the last retained block.
    ///
    /// Growing creates a sparse region that reads as zeros
    /// without allocating additional physical data blocks.
    ///
    /// Journaled filesystems must execute this operation within
    /// a transaction.
    pub fn truncate(&mut self, id: InodeId, size: u64) -> Result<(), FilesystemError<D::Error>> {
        let mut inode = self.inode(id)?;

        if inode.kind() != InodeKind::File {
            return Err(FilesystemError::NotAFile);
        }

        if size > MAX_FILE_SIZE {
            return Err(FilesystemError::FileTooLarge);
        }

        self.validate_references(id, &inode)?;

        match size.cmp(&inode.size()) {
            core::cmp::Ordering::Less => {
                self.shrink_data(id, &mut inode, size)?;
            }
            core::cmp::Ordering::Greater => {
                inode
                    .set_size(size)
                    .map_err(|_| FilesystemError::FileTooLarge)?;

                inode.write(&mut self.device, id)?;
            }
            core::cmp::Ordering::Equal => return Ok(()),
        }

        // Resizing invalidates the previous access history.
        self.observer.remove_inode(id);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BLOCK_SIZE, Block};
    use crate::memory::MemoryDevice;
    use crate::transaction::StagedBlock;

    #[test]
    fn shrinks_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello world").unwrap();
        fs.truncate(id, 5).unwrap();

        let mut output = [0; 11];

        assert_eq!(fs.inode(id).unwrap().size(), 5);
        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 5);
        assert_eq!(&output[..5], b"hello");
    }

    #[test]
    fn grows_file_with_zeros() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();
        fs.truncate(id, 10).unwrap();

        let mut output = [42; 10];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 10);
        assert_eq!(&output[..5], b"hello");
        assert_eq!(&output[5..], &[0; 5]);
    }

    #[test]
    fn grows_empty_file_without_allocating_data() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.truncate(id, MAX_FILE_SIZE).unwrap();

        let inode = fs.inode(id).unwrap();

        assert_eq!(inode.size(), MAX_FILE_SIZE);
        assert_eq!(inode.block(0), None);

        let mut output = [42; 1];

        assert_eq!(fs.read(id, MAX_FILE_SIZE - 1, &mut output).unwrap(), 1);

        assert_eq!(output, [0]);
    }

    #[test]
    fn truncates_file_to_zero() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();
        fs.truncate(id, 0).unwrap();

        let inode = fs.inode(id).unwrap();

        assert_eq!(inode.size(), 0);
        assert_eq!(inode.block(0), None);
        assert_eq!(fs.read(id, 0, &mut [0]).unwrap(), 0);
    }

    #[test]
    fn regrowing_does_not_expose_truncated_bytes() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello world").unwrap();
        fs.truncate(id, 5).unwrap();
        fs.truncate(id, 11).unwrap();

        let mut output = [42; 11];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output[..5], b"hello");
        assert_eq!(&output[5..], &[0; 6]);
    }

    #[test]
    fn releases_trailing_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        let input: Block = core::array::from_fn(|index| index as u8);

        fs.write(id, 0, &input).unwrap();
        fs.write(id, BLOCK_SIZE as u64, &input).unwrap();

        fs.truncate(id, BLOCK_SIZE as u64).unwrap();

        let inode = fs.inode(id).unwrap();

        assert!(inode.block(0).is_some());
        assert_eq!(inode.block(1), None);

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn preserves_retained_packed_payloads() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();
        fs.write(id, BLOCK_SIZE as u64, &[2; BLOCK_SIZE]).unwrap();

        fs.truncate(id, BLOCK_SIZE as u64).unwrap();

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, [1; BLOCK_SIZE]);
        assert_eq!(fs.inode(id).unwrap().block(1), None);
    }

    #[test]
    fn preserves_file_when_size_is_unchanged() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();

        let reference = fs.inode(id).unwrap().reference(0);

        fs.truncate(id, 5).unwrap();

        assert_eq!(fs.inode(id).unwrap().reference(0), reference);

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn rejects_invalid_truncation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();
        let root = fs.root();

        assert_eq!(fs.truncate(root, 0), Err(FilesystemError::NotAFile));

        assert_eq!(fs.truncate(0, 0), Err(FilesystemError::NotFound));

        assert_eq!(
            fs.truncate(id, MAX_FILE_SIZE + 1),
            Err(FilesystemError::FileTooLarge)
        );

        assert_eq!(fs.inode(id).unwrap().size(), 0);
    }

    #[test]
    fn persists_new_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello world").unwrap();
        fs.truncate(id, 5).unwrap();
        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();

        assert_eq!(fs.inode(id).unwrap().size(), 5);

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn commits_truncation_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut slots = [const { StagedBlock::new() }; 8];

        let mut fs =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let id = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;

                fs.write(id, 0, b"hello world")?;

                Ok(id)
            })
            .unwrap();

        fs.transaction(|fs| fs.truncate(id, 5)).unwrap();

        assert_eq!(fs.inode(id).unwrap().size(), 5);

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn aborted_truncation_preserves_contents() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut slots = [const { StagedBlock::new() }; 8];

        let mut fs =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let id = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;

                fs.write(id, 0, b"hello world")?;

                Ok(id)
            })
            .unwrap();

        let result: Result<(), _> = fs.transaction(|fs| {
            fs.truncate(id, 5)?;

            Err(FilesystemError::InvalidName)
        });

        assert!(result.is_err());
        assert_eq!(fs.inode(id).unwrap().size(), 11);

        let mut output = [0; 11];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello world");
    }
}
