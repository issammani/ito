//! Atomic execution of filesystem operations.

use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::observer::NoTracking;
use crate::transaction::{TransactionDevice, TransactionError};

use super::super::Filesystem;

impl<'a, D: BlockDevice> Filesystem<TransactionDevice<'a, D>, NoTracking> {
    /// Executes a collection of filesystem operations atomically.
    ///
    /// Successful operations are committed together. If the operation
    /// returns an error, all staged physical writes are discarded.
    ///
    /// A failed commit may require journal recovery.
    pub fn transaction<R>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<R, FilesystemError<TransactionError<D::Error>>>,
    ) -> Result<R, FilesystemError<TransactionError<D::Error>>> {
        self.device.begin().map_err(FilesystemError::Device)?;

        match operation(self) {
            Ok(result) => {
                if self.device.state() == crate::transaction::TransactionState::Failed {
                    self.device.abort().map_err(FilesystemError::Device)?;

                    return Err(FilesystemError::Device(TransactionError::Aborted));
                }

                self.device.commit().map_err(FilesystemError::Device)?;

                Ok(result)
            }
            Err(error) => {
                self.device.abort().map_err(FilesystemError::Device)?;

                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BLOCK_SIZE, Block};
    use crate::inode::InodeKind;
    use crate::memory::MemoryDevice;
    use crate::transaction::{StagedBlock, TransactionState};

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
}
