//! Atomic execution and recovery of filesystem operations.

use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::inode::InodeKind;
use crate::observer::{AccessObserver, NoTracking, TransactionObserver};
use crate::transaction::{TransactionDevice, TransactionError, TransactionState};

use super::super::Filesystem;
use super::JournaledFilesystem;

impl<'a, D: BlockDevice> Filesystem<TransactionDevice<'a, D>, NoTracking> {
    /// Executes filesystem operations atomically.
    pub fn transaction<R>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<R, FilesystemError<TransactionError<D::Error>>>,
    ) -> Result<R, FilesystemError<TransactionError<D::Error>>> {
        execute(self, operation)
    }
}

impl<'a, D: BlockDevice, T: AccessObserver>
    Filesystem<TransactionDevice<'a, D>, TransactionObserver<'_, T>>
{
    /// Executes filesystem operations and publishes committed observations.
    pub fn transaction<R>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<R, FilesystemError<TransactionError<D::Error>>>,
    ) -> Result<R, FilesystemError<TransactionError<D::Error>>> {
        execute(self, operation)
    }
}

impl<'a, D: BlockDevice, T: AccessObserver> Filesystem<TransactionDevice<'a, D>, T> {
    /// Returns whether the filesystem requires journal recovery.
    pub fn requires_recovery(&self) -> bool {
        self.device.state() == TransactionState::RecoveryRequired
    }

    /// Recovers pending physical changes and detaches the observer.
    ///
    /// An uncertain commit may have changed inode ownership or file
    /// contents without publishing the corresponding observations.
    ///
    /// Attach a fresh observer after successful recovery.
    pub fn recover(
        self,
    ) -> Result<JournaledFilesystem<'a, D>, FilesystemError<TransactionError<D::Error>>> {
        let mut filesystem = self.without_observer();

        filesystem
            .device
            .recover()
            .map_err(FilesystemError::Device)?;

        let root = filesystem.root();
        let inode = filesystem.inode(root)?;

        if inode.kind() != InodeKind::Directory {
            return Err(FilesystemError::InvalidRoot);
        }

        filesystem.validate_references(root, &inode)?;

        Ok(filesystem)
    }
}

fn execute<'a, D: BlockDevice, T: AccessObserver, R>(
    fs: &mut Filesystem<TransactionDevice<'a, D>, T>,
    operation: impl FnOnce(
        &mut Filesystem<TransactionDevice<'a, D>, T>,
    ) -> Result<R, FilesystemError<TransactionError<D::Error>>>,
) -> Result<R, FilesystemError<TransactionError<D::Error>>> {
    fs.device.begin().map_err(FilesystemError::Device)?;
    fs.observer.begin_transaction();

    match operation(fs) {
        Ok(value) => {
            if fs.device.state() == TransactionState::Failed {
                fs.observer.abort_transaction();
                fs.device.abort().map_err(FilesystemError::Device)?;

                return Err(FilesystemError::Device(TransactionError::Aborted));
            }

            if !fs.observer.transaction_valid() {
                fs.observer.abort_transaction();
                fs.device.abort().map_err(FilesystemError::Device)?;

                return Err(FilesystemError::Device(TransactionError::CapacityExceeded));
            }

            match fs.device.commit() {
                Ok(()) => {
                    fs.observer.commit_transaction();
                    Ok(value)
                }
                Err(error) => {
                    fs.observer.abort_transaction();
                    Err(FilesystemError::Device(error))
                }
            }
        }
        Err(error) => {
            fs.observer.abort_transaction();
            fs.device.abort().map_err(FilesystemError::Device)?;

            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BLOCK_SIZE, Block};
    use crate::memory::MemoryDevice;
    use crate::tracking::{AccessEntry, AccessTracker, BlockKey};
    use crate::transaction::StagedBlock;

    const DEVICE_BLOCKS: usize = 32;
    const CAPACITY: usize = 8;

    fn setup<'a>(
        blocks: &'a mut [Block],
        slots: &'a mut [StagedBlock],
    ) -> Filesystem<TransactionDevice<'a, MemoryDevice<'a>>> {
        Filesystem::format_journaled(MemoryDevice::new(blocks), CAPACITY, slots).unwrap()
    }

    #[test]
    fn commits_file_creation() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let id = fs
            .transaction(|fs| fs.create_entry(root, "hello.txt", InodeKind::File))
            .unwrap();

        assert_eq!(fs.lookup(root, "hello.txt").unwrap(), id);
        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn commits_creation_and_write_together() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let id = fs
            .transaction(|fs| {
                let id = fs.create_entry(root, "hello.txt", InodeKind::File)?;

                fs.write(id, 0, b"Hello, Ito!")?;

                Ok(id)
            })
            .unwrap();

        let mut output = [0; 11];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 11);
        assert_eq!(&output, b"Hello, Ito!");
    }

    #[test]
    fn aborts_creation_on_operation_error() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let result = fs.transaction(|fs| {
            fs.create_entry(root, "hello.txt", InodeKind::File)?;

            fs.create_entry(root, "hello.txt", InodeKind::File)
        });

        assert!(matches!(result, Err(FilesystemError::AlreadyExists)));

        assert!(matches!(
            fs.lookup(root, "hello.txt"),
            Err(FilesystemError::NotFound)
        ));

        assert_eq!(fs.entry_count(root).unwrap(), 0);
        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn abort_preserves_existing_file_contents() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let id = fs
            .transaction(|fs| {
                let id = fs.create_entry(root, "hello.txt", InodeKind::File)?;

                fs.write(id, 0, b"original")?;

                Ok(id)
            })
            .unwrap();

        let result: Result<(), _> = fs.transaction(|fs| {
            fs.write(id, 0, b"modified")?;

            Err(FilesystemError::InvalidName)
        });

        assert!(matches!(result, Err(FilesystemError::InvalidName)));

        let mut output = [0; 8];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"original");
    }

    #[test]
    fn rejects_nested_transactions() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut fs = setup(&mut blocks, &mut slots);

        let result = fs.transaction(|fs| fs.transaction(|_| Ok(())));

        assert!(matches!(
            result,
            Err(FilesystemError::Device(TransactionError::AlreadyActive))
        ));

        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn capacity_failure_aborts_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [StagedBlock::new()];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let result = fs.transaction(|fs| fs.create_entry(root, "hello.txt", InodeKind::File));

        assert!(result.is_err());

        assert_eq!(fs.entry_count(root).unwrap(), 0);
        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn ignored_device_failure_cannot_commit() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [StagedBlock::new()];
        let mut fs = setup(&mut blocks, &mut slots);

        let root = fs.root();

        let result = fs.transaction(|fs| {
            let _ = fs.create_entry(root, "hello.txt", InodeKind::File);

            Ok(())
        });

        assert!(matches!(
            result,
            Err(FilesystemError::Device(TransactionError::Aborted))
        ));

        assert_eq!(fs.entry_count(root).unwrap(), 0);
        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn committed_transaction_survives_reopen() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];

        {
            let mut fs = setup(&mut blocks, &mut slots);
            let root = fs.root();

            fs.transaction(|fs| {
                let id = fs.create_entry(root, "hello.txt", InodeKind::File)?;

                fs.write(id, 0, b"persistent")?;

                Ok(())
            })
            .unwrap();
        }

        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots).unwrap();

        let id = fs.lookup(fs.root(), "hello.txt").unwrap();
        let mut output = [0; 10];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"persistent");
    }

    #[test]
    fn committed_write_updates_access_history() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 8];

        let observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        let mut fs = setup(&mut blocks, &mut slots).with_observer(observer);

        let id = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;
                fs.write(id, 0, b"hello")?;

                Ok(id)
            })
            .unwrap();

        let stats = fs.observer().inner().get(BlockKey::new(id, 0)).unwrap();

        assert_eq!(stats.writes(), 1);
    }

    #[test]
    fn aborted_write_does_not_update_history() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 8];

        let observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        let mut fs = setup(&mut blocks, &mut slots).with_observer(observer);

        let id = fs.transaction(|fs| fs.create(InodeKind::File)).unwrap();

        let result: Result<(), _> = fs.transaction(|fs| {
            fs.write(id, 0, b"hello")?;

            Err(FilesystemError::InvalidName)
        });

        assert!(result.is_err());
        assert!(fs.observer().inner().is_empty());
        assert_eq!(fs.inode(id).unwrap().size(), 0);
    }

    #[test]
    fn observation_overflow_aborts_physical_changes() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 1];

        let observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        let mut fs = setup(&mut blocks, &mut slots).with_observer(observer);

        let result = fs.transaction(|fs| {
            let id = fs.create(InodeKind::File)?;
            fs.write(id, 0, b"hello")?;

            Ok(id)
        });

        assert!(matches!(
            result,
            Err(FilesystemError::Device(TransactionError::CapacityExceeded))
        ));

        assert!(fs.observer().inner().is_empty());
        assert_eq!(fs.device.state(), TransactionState::Idle);
    }

    #[test]
    fn clean_filesystem_can_recover() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];

        let fs = setup(&mut blocks, &mut slots);
        let root = fs.root();

        assert!(!fs.requires_recovery());

        let mut fs = fs.recover().unwrap();

        assert!(!fs.requires_recovery());
        assert_eq!(fs.root(), root);
        assert_eq!(fs.inode(root).unwrap().kind(), InodeKind::Directory);
    }

    #[test]
    fn recovery_preserves_committed_contents() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];

        let mut fs = setup(&mut blocks, &mut slots);

        let id = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;

                fs.write(id, 0, b"persistent")?;

                Ok(id)
            })
            .unwrap();

        let mut fs = fs.recover().unwrap();
        let mut output = [0; 10];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 10);
        assert_eq!(&output, b"persistent");
    }

    #[test]
    fn recovery_detaches_observer() {
        let mut blocks = [[0; BLOCK_SIZE]; DEVICE_BLOCKS];
        let mut slots = [const { StagedBlock::new() }; CAPACITY];
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 8];

        let observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        let mut fs = setup(&mut blocks, &mut slots).with_observer(observer);

        let id = fs
            .transaction(|fs| {
                let id = fs.create(InodeKind::File)?;

                fs.write(id, 0, b"hello")?;

                Ok(id)
            })
            .unwrap();

        assert!(!fs.observer().inner().is_empty());

        let mut fs = fs.recover().unwrap();

        assert_eq!(size_of_val(fs.observer()), 0);
        assert_eq!(fs.inode(id).unwrap().size(), 5);
    }
}
