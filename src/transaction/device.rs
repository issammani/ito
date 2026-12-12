//! Transactional block device abstraction.

use crate::block::{Block, BlockDevice, BlockId};
use crate::journal::Journal;

use super::error::TransactionError;
use super::staging::Staging;

/// Current state of a transactional block device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionState {
    Idle,
    Active,
    Failed,
    RecoveryRequired,
}

/// A block device with bounded staging and persistent redo journaling.
pub struct TransactionDevice<'a, D: BlockDevice> {
    pub(super) device: D,
    pub(super) journal: Journal,
    pub(super) staging: Staging<'a>,
    pub(super) state: TransactionState,
}

impl<D: BlockDevice> TransactionDevice<'_, D> {
    /// Current transaction state.
    pub const fn state(&self) -> TransactionState {
        self.state
    }

    /// Maximum number of distinct staged physical blocks.
    pub const fn capacity(&self) -> usize {
        self.staging.capacity()
    }

    /// Number of currently staged physical blocks.
    pub const fn staged_count(&self) -> usize {
        self.staging.len()
    }

    /// Journal associated with this device.
    pub const fn journal(&self) -> Journal {
        self.journal
    }

    fn ensure_readable(&self) -> Result<(), TransactionError<D::Error>> {
        match self.state {
            TransactionState::Idle | TransactionState::Active => Ok(()),
            TransactionState::Failed => Err(TransactionError::Aborted),
            TransactionState::RecoveryRequired => Err(TransactionError::RecoveryRequired),
        }
    }

    fn ensure_writable(&self) -> Result<(), TransactionError<D::Error>> {
        match self.state {
            TransactionState::Active => Ok(()),
            TransactionState::Idle => Err(TransactionError::NotActive),
            TransactionState::Failed => Err(TransactionError::Aborted),
            TransactionState::RecoveryRequired => Err(TransactionError::RecoveryRequired),
        }
    }
}

impl<D: BlockDevice> BlockDevice for TransactionDevice<'_, D> {
    type Error = TransactionError<D::Error>;

    fn block_count(&self) -> u64 {
        self.journal.layout().start()
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> Result<(), Self::Error> {
        self.ensure_readable()?;

        if id >= self.block_count() {
            return Err(TransactionError::InvalidAddress);
        }

        if let Some(staged) = self.staging.get(id) {
            block.copy_from_slice(staged);
            return Ok(());
        }

        match self.device.read_block(id, block) {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.state == TransactionState::Active {
                    self.state = TransactionState::Failed;
                }

                Err(TransactionError::Device(error))
            }
        }
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> Result<(), Self::Error> {
        self.ensure_writable()?;

        if !self.journal.layout().allows_target(id) {
            self.state = TransactionState::Failed;
            return Err(TransactionError::InvalidAddress);
        }

        if !self.staging.write(id, block) {
            self.state = TransactionState::Failed;
            return Err(TransactionError::CapacityExceeded);
        }

        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.ensure_readable()?;

        // Staged writes become durable only through an explicit commit.
        if self.state == TransactionState::Active {
            return Ok(());
        }

        self.device.flush().map_err(TransactionError::Device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::journal::JournalLayout;
    use crate::memory::MemoryDevice;
    use crate::transaction::StagedBlock;

    #[test]
    fn hides_journal_region() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        assert_eq!(device.block_count(), 10);
    }

    #[test]
    fn reads_underlying_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        blocks[2] = [42; BLOCK_SIZE];

        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn reads_staged_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        device.begin().unwrap();
        device.write_block(2, &[42; BLOCK_SIZE]).unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_writes_without_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        assert_eq!(
            device.write_block(2, &[42; BLOCK_SIZE]),
            Err(TransactionError::NotActive)
        );
    }

    #[test]
    fn rejects_journal_reads() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        let mut output = [0; BLOCK_SIZE];

        assert_eq!(
            device.read_block(journal.layout().control(), &mut output),
            Err(TransactionError::InvalidAddress)
        );
    }

    #[test]
    fn rejects_protected_writes() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        for target in [0, journal.layout().control(), 16] {
            device.begin().unwrap();

            assert_eq!(
                device.write_block(target, &[42; BLOCK_SIZE]),
                Err(TransactionError::InvalidAddress)
            );

            assert_eq!(device.state(), TransactionState::Failed);

            device.abort().unwrap();
        }
    }
}
