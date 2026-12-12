//! Physical filesystem storage statistics.

use crate::allocator::BlockKind;
use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::observer::AccessObserver;

use super::Filesystem;

/// Physical block usage within a filesystem.
///
/// Reserved journal blocks are excluded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FilesystemStatistics {
    total: u64,
    reserved: u64,
    free: u64,
    inodes: u64,
    raw: u64,
    packed: u64,
}

impl FilesystemStatistics {
    /// Returns the total number of filesystem-visible blocks.
    pub const fn total_blocks(&self) -> u64 {
        self.total
    }

    /// Returns the number of reserved metadata blocks.
    pub const fn reserved_blocks(&self) -> u64 {
        self.reserved
    }

    /// Returns the number of available blocks.
    pub const fn free_blocks(&self) -> u64 {
        self.free
    }

    /// Returns the number of occupied blocks, including metadata.
    pub const fn used_blocks(&self) -> u64 {
        self.total - self.free
    }

    /// Returns the number of allocated inode blocks.
    pub const fn inode_blocks(&self) -> u64 {
        self.inodes
    }

    /// Returns the number of uncompressed data blocks.
    pub const fn raw_blocks(&self) -> u64 {
        self.raw
    }

    /// Returns the number of packed data blocks.
    pub const fn packed_blocks(&self) -> u64 {
        self.packed
    }

    /// Returns the number of physical data blocks.
    pub const fn data_blocks(&self) -> u64 {
        self.raw + self.packed
    }
}

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Collects physical storage usage from the allocation bitmap.
    ///
    /// The result reflects the current device view, including
    /// staged changes when called inside a transaction.
    ///
    /// This operation scans the allocation map and does not
    /// modify storage or access history.
    pub fn statistics(&mut self) -> Result<FilesystemStatistics, FilesystemError<D::Error>> {
        let total = self.block_count();
        let reserved = self.allocator.data_start();

        let mut statistics = FilesystemStatistics {
            total,
            reserved,
            ..FilesystemStatistics::default()
        };

        for id in reserved..total {
            match self.allocator.kind(&mut self.device, id)? {
                None => statistics.free += 1,
                Some(BlockKind::Inode) => statistics.inodes += 1,
                Some(BlockKind::Raw) => statistics.raw += 1,
                Some(BlockKind::Packed) => statistics.packed += 1,
            }
        }

        Ok(statistics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BLOCK_SIZE, Block};
    use crate::inode::InodeKind;
    use crate::memory::MemoryDevice;
    use crate::transaction::StagedBlock;

    const DEVICE_BLOCKS: usize = 32;
    const JOURNAL_CAPACITY: usize = 8;

    fn assert_consistent(statistics: FilesystemStatistics) {
        assert_eq!(
            statistics.total_blocks(),
            statistics.reserved_blocks()
                + statistics.free_blocks()
                + statistics.inode_blocks()
                + statistics.raw_blocks()
                + statistics.packed_blocks()
        );

        assert_eq!(
            statistics.total_blocks(),
            statistics.used_blocks() + statistics.free_blocks()
        );

        assert_eq!(
            statistics.data_blocks(),
            statistics.raw_blocks() + statistics.packed_blocks()
        );
    }

    #[test]
    fn reports_empty_filesystem() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let statistics = fs.statistics().unwrap();

        assert_eq!(statistics.total_blocks(), DEVICE_BLOCKS as u64);

        assert_eq!(statistics.reserved_blocks(), 2);
        assert_eq!(statistics.inode_blocks(), 1);
        assert_eq!(statistics.raw_blocks(), 0);
        assert_eq!(statistics.packed_blocks(), 0);
        assert_eq!(statistics.free_blocks(), 29);
        assert_eq!(statistics.used_blocks(), 3);

        assert_consistent(statistics);
    }

    #[test]
    fn counts_allocated_inodes() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let before = fs.statistics().unwrap();

        fs.create(InodeKind::File).unwrap();

        let after = fs.statistics().unwrap();

        assert_eq!(after.inode_blocks(), before.inode_blocks() + 1);

        assert_eq!(after.free_blocks(), before.free_blocks() - 1);

        assert_consistent(after);
    }

    #[test]
    fn counts_raw_data_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        let input: Block = core::array::from_fn(|index| index as u8);

        fs.write(id, 0, &input).unwrap();

        let statistics = fs.statistics().unwrap();

        assert_eq!(statistics.raw_blocks(), 1);
        assert_eq!(statistics.packed_blocks(), 0);
        assert_eq!(statistics.data_blocks(), 1);

        assert_consistent(statistics);
    }

    #[test]
    fn counts_packed_data_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();

        fs.write(id, BLOCK_SIZE as u64, &[2; BLOCK_SIZE]).unwrap();

        let statistics = fs.statistics().unwrap();

        assert_eq!(statistics.raw_blocks(), 0);
        assert_eq!(statistics.packed_blocks(), 1);
        assert_eq!(statistics.data_blocks(), 1);

        assert_consistent(statistics);
    }

    #[test]
    fn sparse_files_do_not_consume_data_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        let before = fs.statistics().unwrap();

        fs.truncate(id, BLOCK_SIZE as u64 * 10).unwrap();

        let after = fs.statistics().unwrap();

        assert_eq!(before, after);
        assert_eq!(after.data_blocks(), 0);

        assert_consistent(after);
    }

    #[test]
    fn truncation_releases_data_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();

        let before = fs.statistics().unwrap();

        fs.truncate(id, 0).unwrap();

        let after = fs.statistics().unwrap();

        assert_eq!(after.data_blocks(), 0);

        assert_eq!(after.free_blocks(), before.free_blocks() + 1);

        assert_consistent(after);
    }

    #[test]
    fn removing_file_releases_inode_and_data() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let baseline = fs.statistics().unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();

        fs.remove(id).unwrap();

        let after = fs.statistics().unwrap();

        assert_eq!(baseline, after);
        assert_consistent(after);
    }

    #[test]
    fn counts_directory_storage_as_raw() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        fs.create_entry(root, "file", InodeKind::File).unwrap();

        let statistics = fs.statistics().unwrap();

        assert_eq!(statistics.inode_blocks(), 2);
        assert_eq!(statistics.raw_blocks(), 1);
        assert_eq!(statistics.packed_blocks(), 0);

        assert_consistent(statistics);
    }

    #[test]
    fn excludes_reserved_journal_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let mut fs = Filesystem::format_journaled(
            MemoryDevice::new(&mut blocks),
            JOURNAL_CAPACITY,
            &mut slots,
        )
        .unwrap();

        let statistics = fs.statistics().unwrap();

        assert_eq!(statistics.total_blocks(), fs.block_count());

        assert_eq!(
            statistics.total_blocks(),
            DEVICE_BLOCKS as u64 - JOURNAL_CAPACITY as u64 - 2
        );

        assert_eq!(statistics.inode_blocks(), 1);

        assert_consistent(statistics);
    }

    #[test]
    fn statistics_include_staged_allocations() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let mut fs = Filesystem::format_journaled(
            MemoryDevice::new(&mut blocks),
            JOURNAL_CAPACITY,
            &mut slots,
        )
        .unwrap();

        let before = fs.statistics().unwrap();

        let staged = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;

                fs.write(id, 0, &[1; BLOCK_SIZE])?;

                fs.statistics()
            })
            .unwrap();

        assert_eq!(staged.inode_blocks(), before.inode_blocks() + 1);

        assert_eq!(staged.packed_blocks(), before.packed_blocks() + 1);

        assert_eq!(fs.statistics().unwrap(), staged);

        assert_consistent(staged);
    }

    #[test]
    fn aborted_transaction_preserves_statistics() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let mut fs = Filesystem::format_journaled(
            MemoryDevice::new(&mut blocks),
            JOURNAL_CAPACITY,
            &mut slots,
        )
        .unwrap();

        let before = fs.statistics().unwrap();

        let result: Result<(), _> = fs.transaction(|fs| {
            let id = fs.create(InodeKind::File)?;

            fs.write(id, 0, &[1; BLOCK_SIZE])?;

            Err(FilesystemError::InvalidName)
        });

        assert!(result.is_err());

        let after = fs.statistics().unwrap();

        assert_eq!(before, after);
        assert_consistent(after);
    }

    #[test]
    fn statistics_survive_reopen() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();

        let before = fs.statistics().unwrap();

        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();

        let after = fs.statistics().unwrap();

        assert_eq!(before, after);
        assert_consistent(after);
    }
}
