//! Relocation of existing logical block representations.

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::block_ref::BlockRef;
use crate::encoding::{Adaptive, Encoding};
use crate::error::FilesystemError;
use crate::inode::{InodeId, InodeKind};
use crate::observer::AccessObserver;
use crate::packed::PAYLOAD_CAPACITY;

use super::Filesystem;

/// Desired physical representation of a logical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelocationTarget {
    /// Store the block without compression.
    Raw,

    /// Select the smallest supported representation.
    Adaptive,
}

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Changes the physical representation of an existing logical block.
    ///
    /// Returns whether the block mapping changed.
    ///
    /// File contents, logical size and access history are preserved.
    /// Relocation requires sufficient space for the new representation
    /// before the previous representation can be released.
    ///
    /// Device failures may leave allocated but unreachable storage.
    /// This operation is not transactionally crash-safe.
    pub fn relocate_block(
        &mut self,
        id: InodeId,
        index: usize,
        target: RelocationTarget,
    ) -> Result<bool, FilesystemError<D::Error>> {
        let mut inode = self.inode(id)?;

        if inode.kind() != InodeKind::File {
            return Err(FilesystemError::NotAFile);
        }

        let logical_blocks = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;

        if index >= logical_blocks {
            return Err(FilesystemError::InvalidReference);
        }

        self.validate_references(id, &inode)?;

        let previous = inode
            .reference(index)
            .ok_or(FilesystemError::InvalidReference)?;

        if target == RelocationTarget::Raw && previous.encoding() == Encoding::Raw {
            return Ok(false);
        }

        let mut block = [0; BLOCK_SIZE];

        self.read_physical(previous, &mut block)?;

        let reference = match target {
            RelocationTarget::Raw => self.store_raw(BlockRef::zero(), &block)?,
            RelocationTarget::Adaptive => {
                let representation = Adaptive::select(&block);

                let encoding = match representation.encoding() {
                    Encoding::Rle if representation.size() > PAYLOAD_CAPACITY => Encoding::Raw,
                    encoding => encoding,
                };

                if encoding == previous.encoding() {
                    return Ok(false);
                }

                self.store_physical(&inode, BlockRef::zero(), &block)?
            }
        };

        if inode.set_reference(index, reference).is_err() {
            self.release_physical(reference)?;

            return Err(FilesystemError::InvalidReference);
        }

        // Do not reclaim either representation if the metadata
        // write fails: the persisted mapping may be ambiguous.
        inode.write(&mut self.device, id)?;

        self.release_physical(previous)?;

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AllocatorError;
    use crate::memory::MemoryDevice;
    use crate::tracking::{AccessEntry, AccessTracker, BlockKey};

    #[test]
    fn promotes_compressed_block_to_raw() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let input = [42; BLOCK_SIZE];

        fs.write(id, 0, &input).unwrap();

        let previous = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(previous.encoding(), Encoding::Rle);
        assert!(fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap());

        let current = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(current.encoding(), Encoding::Raw);
        assert_ne!(previous.address(), current.address());

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn demotes_raw_block_to_compressed() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let input = [42; BLOCK_SIZE];

        fs.write(id, 0, &input).unwrap();
        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert!(
            fs.relocate_block(id, 0, RelocationTarget::Adaptive)
                .unwrap()
        );

        let reference = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(reference.encoding(), Encoding::Rle);

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn preserves_partial_block_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();
        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert_eq!(fs.inode(id).unwrap().size(), 5);

        let mut output = [0; BLOCK_SIZE];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 5);
        assert_eq!(&output[..5], b"hello");
    }

    #[test]
    fn preserves_neighboring_packed_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();
        fs.write(id, BLOCK_SIZE as u64, &[2; BLOCK_SIZE]).unwrap();

        let inode = fs.inode(id).unwrap();
        let first = inode.reference(0).unwrap();
        let second = inode.reference(1).unwrap();

        assert_eq!(first.address(), second.address());

        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert_eq!(fs.inode(id).unwrap().reference(1), Some(second));

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, BLOCK_SIZE as u64, &mut output).unwrap();

        assert_eq!(output, [2; BLOCK_SIZE]);
    }

    #[test]
    fn reclaims_previous_allocation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let previous = fs.inode(id).unwrap().block(0).unwrap();

        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert_eq!(fs.allocator.kind(&mut fs.device, previous).unwrap(), None,);
    }

    #[test]
    fn preserves_mapping_when_device_is_full() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let input = [42; BLOCK_SIZE];

        fs.write(id, 0, &input).unwrap();

        let previous = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(
            fs.relocate_block(id, 0, RelocationTarget::Raw),
            Err(FilesystemError::Allocator(AllocatorError::OutOfSpace)),
        );

        assert_eq!(fs.inode(id).unwrap().reference(0), Some(previous));

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn skips_unchanged_representation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let previous = fs.inode(id).unwrap().reference(0).unwrap();

        assert!(
            !fs.relocate_block(id, 0, RelocationTarget::Adaptive)
                .unwrap()
        );
        assert_eq!(fs.inode(id).unwrap().reference(0), Some(previous));

        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert!(!fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap());
    }

    #[test]
    fn supports_zero_block_transitions() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[0; BLOCK_SIZE]).unwrap();

        assert!(fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap());

        let address = fs.inode(id).unwrap().block(0).unwrap();

        assert!(
            fs.relocate_block(id, 0, RelocationTarget::Adaptive)
                .unwrap()
        );

        assert!(fs.inode(id).unwrap().reference(0).unwrap().is_zero());
        assert_eq!(fs.allocator.kind(&mut fs.device, address).unwrap(), None);
    }

    #[test]
    fn rejects_invalid_relocations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let root = fs.root();

        assert_eq!(
            fs.relocate_block(id, 0, RelocationTarget::Raw),
            Err(FilesystemError::InvalidReference),
        );

        assert_eq!(
            fs.relocate_block(root, 0, RelocationTarget::Raw),
            Err(FilesystemError::NotAFile),
        );
    }

    #[test]
    fn relocation_does_not_record_accesses() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let key = BlockKey::new(id, 0);

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let previous = *fs.observer().get(key).unwrap();
        let tick = fs.observer().clock().now();

        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        assert_eq!(fs.observer().get(key), Some(&previous));
        assert_eq!(fs.observer().clock().now(), tick);
    }

    #[test]
    fn persists_relocated_representation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();
        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();
        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();

        let reference = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(reference.encoding(), Encoding::Raw);

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, [42; BLOCK_SIZE]);
    }
}
