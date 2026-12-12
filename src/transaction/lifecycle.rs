//! Transaction lifecycle and recovery.

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::journal::{Journal, JournalEntry, MAX_ENTRIES, RecoveryStatus};

use super::device::{TransactionDevice, TransactionState};
use super::error::TransactionError;
use super::staging::{StagedBlock, Staging};

impl<'a, D: BlockDevice> TransactionDevice<'a, D> {
    /// Opens a transactional device and recovers pending changes.
    ///
    /// The journal must already have been initialized.
    pub fn open(
        device: D,
        journal: Journal,
        slots: &'a mut [StagedBlock],
    ) -> Result<Self, TransactionError<D::Error>> {
        if slots.is_empty() || slots.len() > journal.layout().capacity() {
            return Err(TransactionError::InvalidCapacity);
        }

        let mut transaction = Self {
            device,
            journal,
            staging: Staging::new(slots),
            state: TransactionState::RecoveryRequired,
        };

        transaction.recover()?;

        Ok(transaction)
    }

    /// Begins a new transaction.
    pub fn begin(&mut self) -> Result<(), TransactionError<D::Error>> {
        match self.state {
            TransactionState::Idle => {
                self.staging.clear();
                self.state = TransactionState::Active;

                Ok(())
            }
            TransactionState::Active => Err(TransactionError::AlreadyActive),
            TransactionState::Failed => Err(TransactionError::Aborted),
            TransactionState::RecoveryRequired => Err(TransactionError::RecoveryRequired),
        }
    }

    /// Discards an active or failed transaction.
    pub fn abort(&mut self) -> Result<(), TransactionError<D::Error>> {
        match self.state {
            TransactionState::Active | TransactionState::Failed => {
                self.staging.clear();
                self.state = TransactionState::Idle;

                Ok(())
            }
            TransactionState::Idle => Err(TransactionError::NotActive),
            TransactionState::RecoveryRequired => Err(TransactionError::RecoveryRequired),
        }
    }

    /// Persists and applies all staged physical block replacements.
    ///
    /// A failed commit requires recovery before further operations.
    pub fn commit(&mut self) -> Result<(), TransactionError<D::Error>> {
        match self.state {
            TransactionState::Active => {}
            TransactionState::Idle => {
                return Err(TransactionError::NotActive);
            }
            TransactionState::Failed => {
                return Err(TransactionError::Aborted);
            }
            TransactionState::RecoveryRequired => {
                return Err(TransactionError::RecoveryRequired);
            }
        }

        let count = self.staging.len();

        if count == 0 {
            self.state = TransactionState::Idle;
            return Ok(());
        }

        self.state = TransactionState::RecoveryRequired;

        self.persist()?;
        self.recover()?;

        Ok(())
    }

    /// Resolves an uncertain transaction outcome.
    ///
    /// Pending writes are flushed before inspecting the journal.
    /// Recovery failures leave the device in the recovery-required state.
    pub fn recover(&mut self) -> Result<RecoveryStatus, TransactionError<D::Error>> {
        match self.state {
            TransactionState::Active => {
                return Err(TransactionError::AlreadyActive);
            }
            TransactionState::Failed => {
                return Err(TransactionError::Aborted);
            }
            TransactionState::Idle | TransactionState::RecoveryRequired => {}
        }

        self.state = TransactionState::RecoveryRequired;

        self.device.flush().map_err(TransactionError::Device)?;

        let status = self.journal.recover(&mut self.device)?;

        self.staging.clear();
        self.state = TransactionState::Idle;

        Ok(status)
    }

    fn persist(&mut self) -> Result<(), TransactionError<D::Error>> {
        let placeholder = [0; BLOCK_SIZE];

        let mut entries = [JournalEntry::new(0, &placeholder); MAX_ENTRIES];

        let count = self.staging.len();

        for (destination, entry) in entries.iter_mut().zip(self.staging.entries()) {
            *destination = entry;
        }

        self.journal.commit(&mut self.device, &entries[..count])?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::JournalLayout;
    use crate::memory::MemoryDevice;

    #[test]
    fn opens_in_idle_state() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        assert_eq!(device.state(), TransactionState::Idle);
        assert_eq!(device.capacity(), 4);
        assert_eq!(device.staged_count(), 0);
    }

    #[test]
    fn rejects_invalid_staging_capacity() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 5];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        assert!(matches!(
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots,),
            Err(TransactionError::InvalidCapacity)
        ));

        assert!(matches!(
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut [],),
            Err(TransactionError::InvalidCapacity)
        ));
    }

    #[test]
    fn rejects_nested_transactions() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        device.begin().unwrap();

        assert_eq!(device.begin(), Err(TransactionError::AlreadyActive));
    }

    #[test]
    fn empty_transaction_can_commit() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        device.begin().unwrap();
        device.commit().unwrap();

        assert_eq!(device.state(), TransactionState::Idle);
    }

    #[test]
    fn abort_preserves_original_data() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        device.begin().unwrap();
        device.write_block(2, &[42; BLOCK_SIZE]).unwrap();
        device.abort().unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE]);
        assert_eq!(device.staged_count(), 0);
        assert_eq!(device.state(), TransactionState::Idle);
    }

    #[test]
    fn commits_staged_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        {
            let mut device =
                TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots)
                    .unwrap();

            device.begin().unwrap();
            device.write_block(2, &[42; BLOCK_SIZE]).unwrap();
            device.write_block(3, &[84; BLOCK_SIZE]).unwrap();
            device.commit().unwrap();

            assert_eq!(device.state(), TransactionState::Idle);
            assert_eq!(device.staged_count(), 0);
        }

        assert_eq!(blocks[2], [42; BLOCK_SIZE]);
        assert_eq!(blocks[3], [84; BLOCK_SIZE]);
    }

    #[test]
    fn capacity_failure_prevents_partial_commit() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 1];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut device =
            TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots).unwrap();

        device.begin().unwrap();
        device.write_block(2, &[42; BLOCK_SIZE]).unwrap();

        assert_eq!(
            device.write_block(3, &[84; BLOCK_SIZE]),
            Err(TransactionError::CapacityExceeded)
        );

        assert_eq!(device.state(), TransactionState::Failed);
        assert_eq!(device.commit(), Err(TransactionError::Aborted));

        device.abort().unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE]);
    }

    #[test]
    fn flush_does_not_commit_staged_data() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        {
            let mut device =
                TransactionDevice::open(MemoryDevice::new(&mut blocks), journal, &mut slots)
                    .unwrap();

            device.begin().unwrap();
            device.write_block(2, &[42; BLOCK_SIZE]).unwrap();
            device.flush().unwrap();

            assert_eq!(device.state(), TransactionState::Active);
        }

        assert_eq!(blocks[2], [0; BLOCK_SIZE]);
    }

    #[test]
    fn opening_replays_pending_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut slots = [const { StagedBlock::new() }; 4];
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let mut underlying = MemoryDevice::new(&mut blocks);
        let replacement = [42; BLOCK_SIZE];

        journal
            .commit(&mut underlying, &[JournalEntry::new(2, &replacement)])
            .unwrap();

        let mut device = TransactionDevice::open(underlying, journal, &mut slots).unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, replacement);
        assert_eq!(device.state(), TransactionState::Idle);
    }
}
