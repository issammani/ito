//! Filesystem access observer configuration.

use crate::block::BlockDevice;
use crate::observer::{AccessObserver, NoTracking};

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Replaces the access observer without changing filesystem data.
    pub fn with_observer<O: AccessObserver>(self, observer: O) -> Filesystem<D, O> {
        Filesystem {
            device: self.device,
            superblock: self.superblock,
            allocator: self.allocator,
            root: self.root,
            observer,
        }
    }

    /// Returns the current access observer.
    pub const fn observer(&self) -> &T {
        &self.observer
    }

    /// Returns mutable access to the current observer.
    pub fn observer_mut(&mut self) -> &mut T {
        &mut self.observer
    }

    /// Disables access observation.
    pub fn without_observer(self) -> Filesystem<D> {
        self.with_observer(NoTracking)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::inode::InodeKind;
    use crate::memory::MemoryDevice;
    use crate::tracking::{AccessEntry, AccessTracker, BlockKey};

    #[test]
    fn attaches_observer_without_changing_data() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();

        let mut fs = fs.with_observer(AccessTracker::new(&mut entries));

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");

        let stats = fs.observer().get(BlockKey::new(id, 0)).unwrap();

        assert_eq!(stats.reads(), 1);
        assert_eq!(stats.writes(), 0);
    }

    #[test]
    fn disables_observation_without_changing_data() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();

        let mut fs = fs.without_observer();
        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn clears_observer_history() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();

        assert_eq!(fs.observer().len(), 1);

        fs.observer_mut().clear();

        assert!(fs.observer().is_empty());
        assert_eq!(fs.inode(id).unwrap().size(), 5);
    }

    #[test]
    fn tracks_multiple_logical_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let offset = BLOCK_SIZE as u64 - 2;
        let mut output = [0; 4];

        fs.write(id, offset, b"abcd").unwrap();
        fs.read(id, offset, &mut output).unwrap();

        for index in 0..2 {
            let stats = fs.observer().get(BlockKey::new(id, index)).unwrap();

            assert_eq!(stats.reads(), 1);
            assert_eq!(stats.writes(), 1);
        }

        assert_eq!(&output, b"abcd");
        assert_eq!(fs.observer().clock().now(), 4);
    }

    #[test]
    fn directory_operations_are_not_observed() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        fs.create_path("/documents", InodeKind::Directory).unwrap();
        fs.create_path("/documents/file", InodeKind::File).unwrap();

        fs.resolve("/documents/file").unwrap();
        fs.entry_count(fs.root()).unwrap();
        fs.entry(fs.root(), 0).unwrap();

        fs.remove_path("/documents/file").unwrap();
        fs.remove_path("/documents").unwrap();

        assert!(fs.observer().is_empty());
        assert_eq!(fs.observer().clock().now(), 0);
    }

    #[test]
    fn removes_history_when_file_is_deleted() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create_path("/file", InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();
        fs.remove_path("/file").unwrap();

        assert!(fs.observer().is_empty());
    }

    #[test]
    fn ignores_empty_operations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[]).unwrap();
        fs.read(id, 0, &mut []).unwrap();
        fs.read(id, 100, &mut [0; 4]).unwrap();

        assert!(fs.observer().is_empty());
    }

    #[test]
    fn preserves_history_across_representation_changes() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let raw: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);

        fs.write(id, 0, &raw).unwrap();
        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();
        fs.write(id, 0, &[0; BLOCK_SIZE]).unwrap();

        let stats = fs.observer().get(BlockKey::new(id, 0)).unwrap();

        assert_eq!(stats.writes(), 3);
    }
}
