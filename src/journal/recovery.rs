//! Journal validation and idempotent recovery.

use crate::block::{BLOCK_SIZE, Block, BlockDevice};
use crate::journal::control::Control;
use crate::journal::entry::Descriptor;
use crate::journal::{Journal, JournalError, checksum};

/// Result of inspecting and recovering a journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryStatus {
    Clean,
    Replayed { blocks: usize },
}

impl Journal {
    /// Recovers a committed transaction, if present.
    ///
    /// All descriptors and payloads are validated before destination
    /// blocks are modified.
    ///
    /// Recovery can be repeated after an interrupted replay.
    pub fn recover<D: BlockDevice>(
        &self,
        device: &mut D,
    ) -> Result<RecoveryStatus, JournalError<D::Error>> {
        self.validate_device(device)?;

        let Control::Committed {
            count,
            descriptor_checksum,
        } = self.read_control(device)?
        else {
            return Ok(RecoveryStatus::Clean);
        };

        if count > self.layout.capacity() {
            return Err(JournalError::InvalidEntryCount);
        }

        let mut descriptors = [0; BLOCK_SIZE];

        device
            .read_block(self.layout.descriptors(), &mut descriptors)
            .map_err(JournalError::Device)?;

        if checksum(&descriptors) != descriptor_checksum {
            return Err(JournalError::InvalidDescriptor);
        }

        self.validate_entries(device, &descriptors, count)?;
        self.replay_entries(device, &descriptors, count)?;

        device.flush().map_err(JournalError::Device)?;

        self.clear(device)?;

        Ok(RecoveryStatus::Replayed { blocks: count })
    }

    fn validate_entries<D: BlockDevice>(
        &self,
        device: &mut D,
        descriptors: &Block,
        count: usize,
    ) -> Result<(), JournalError<D::Error>> {
        let mut payload = [0; BLOCK_SIZE];

        for index in 0..count {
            let descriptor =
                Descriptor::read(descriptors, index).ok_or(JournalError::InvalidDescriptor)?;

            if !self.layout.allows_target(descriptor.target()) {
                return Err(JournalError::InvalidTarget);
            }

            for previous in 0..index {
                let previous = Descriptor::read(descriptors, previous)
                    .ok_or(JournalError::InvalidDescriptor)?;

                if previous.target() == descriptor.target() {
                    return Err(JournalError::DuplicateTarget);
                }
            }

            self.read_payload(device, index, &mut payload)?;

            if !descriptor.matches(&payload) {
                return Err(JournalError::InvalidPayload);
            }
        }

        Ok(())
    }

    fn replay_entries<D: BlockDevice>(
        &self,
        device: &mut D,
        descriptors: &Block,
        count: usize,
    ) -> Result<(), JournalError<D::Error>> {
        let mut payload = [0; BLOCK_SIZE];

        for index in 0..count {
            let descriptor =
                Descriptor::read(descriptors, index).ok_or(JournalError::InvalidDescriptor)?;

            self.read_payload(device, index, &mut payload)?;

            if !descriptor.matches(&payload) {
                return Err(JournalError::InvalidPayload);
            }

            device
                .write_block(descriptor.target(), &payload)
                .map_err(JournalError::Device)?;
        }

        Ok(())
    }

    fn read_payload<D: BlockDevice>(
        &self,
        device: &mut D,
        index: usize,
        payload: &mut Block,
    ) -> Result<(), JournalError<D::Error>> {
        let address = self
            .layout
            .payload(index)
            .ok_or(JournalError::InvalidEntryCount)?;

        device
            .read_block(address, payload)
            .map_err(JournalError::Device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{JournalEntry, JournalLayout};
    use crate::memory::MemoryDevice;

    #[test]
    fn empty_journal_requires_no_recovery() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        assert_eq!(journal.recover(&mut device), Ok(RecoveryStatus::Clean));
    }

    #[test]
    fn replays_committed_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let first = [42; BLOCK_SIZE];
        let second = [84; BLOCK_SIZE];

        journal
            .commit(
                &mut device,
                &[JournalEntry::new(2, &first), JournalEntry::new(3, &second)],
            )
            .unwrap();

        assert_eq!(
            journal.recover(&mut device),
            Ok(RecoveryStatus::Replayed { blocks: 2 })
        );

        let mut output = [0; BLOCK_SIZE];

        device.read_block(2, &mut output).unwrap();
        assert_eq!(output, first);

        device.read_block(3, &mut output).unwrap();
        assert_eq!(output, second);
    }

    #[test]
    fn recovery_clears_commit_record() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        journal
            .commit(&mut device, &[JournalEntry::new(2, &block)])
            .unwrap();

        journal.recover(&mut device).unwrap();

        assert_eq!(journal.recover(&mut device), Ok(RecoveryStatus::Clean));
    }

    #[test]
    fn journal_can_be_reused_after_recovery() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        for value in [42, 84] {
            let block = [value; BLOCK_SIZE];

            journal
                .commit(&mut device, &[JournalEntry::new(2, &block)])
                .unwrap();

            journal.recover(&mut device).unwrap();
        }

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [84; BLOCK_SIZE]);
    }

    #[test]
    fn ignores_uncommitted_payload() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        device
            .write_block(journal.layout().payload(0).unwrap(), &[42; BLOCK_SIZE])
            .unwrap();

        assert_eq!(journal.recover(&mut device), Ok(RecoveryStatus::Clean));
    }

    #[test]
    fn rejects_corrupted_control() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        device
            .write_block(journal.layout().control(), &[42; BLOCK_SIZE])
            .unwrap();

        assert_eq!(
            journal.recover(&mut device),
            Err(JournalError::InvalidControl)
        );
    }

    #[test]
    fn rejects_corrupted_descriptors() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        journal
            .commit(&mut device, &[JournalEntry::new(2, &block)])
            .unwrap();

        device
            .write_block(journal.layout().descriptors(), &[0; BLOCK_SIZE])
            .unwrap();

        assert_eq!(
            journal.recover(&mut device),
            Err(JournalError::InvalidDescriptor)
        );
    }

    #[test]
    fn validates_all_payloads_before_replay() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        journal
            .commit(
                &mut device,
                &[JournalEntry::new(2, &block), JournalEntry::new(3, &block)],
            )
            .unwrap();

        device
            .write_block(journal.layout().payload(1).unwrap(), &[84; BLOCK_SIZE])
            .unwrap();

        assert_eq!(
            journal.recover(&mut device),
            Err(JournalError::InvalidPayload)
        );

        let mut output = [0; BLOCK_SIZE];

        device.read_block(2, &mut output).unwrap();
        assert_eq!(output, [0; BLOCK_SIZE]);

        device.read_block(3, &mut output).unwrap();
        assert_eq!(output, [0; BLOCK_SIZE]);
    }

    #[test]
    fn recovery_preserves_invalid_committed_journal() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        journal
            .commit(&mut device, &[JournalEntry::new(2, &block)])
            .unwrap();

        let before = journal.read_control(&mut device).unwrap();

        device
            .write_block(journal.layout().payload(0).unwrap(), &[0; BLOCK_SIZE])
            .unwrap();

        assert_eq!(
            journal.recover(&mut device),
            Err(JournalError::InvalidPayload)
        );

        assert_eq!(journal.read_control(&mut device), Ok(before));
    }
}
