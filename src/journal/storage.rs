//! Persistent journal operations.

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::journal::control::Control;
use crate::journal::{JournalEntry, JournalError, JournalLayout, checksum};

/// A physical redo journal backed by a reserved device region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Journal {
    pub(super) layout: JournalLayout,
}

impl Journal {
    /// Constructs a journal using the supplied physical layout.
    pub const fn new(layout: JournalLayout) -> Self {
        Self { layout }
    }

    /// Physical layout of the journal.
    pub const fn layout(&self) -> JournalLayout {
        self.layout
    }

    /// Initializes an empty journal on a new filesystem.
    ///
    /// Must not be used to open an existing filesystem.
    pub fn initialize<D: BlockDevice>(&self, device: &mut D) -> Result<(), JournalError<D::Error>> {
        self.validate_device(device)?;
        self.clear(device)
    }

    /// Persists a transaction without applying destination blocks.
    ///
    /// A successful return means the transaction is committed.
    /// Recovery must apply it before another transaction can begin.
    ///
    /// Following a device error, the caller must recover the journal
    /// before attempting another transaction.
    pub fn commit<D: BlockDevice>(
        &self,
        device: &mut D,
        entries: &[JournalEntry<'_>],
    ) -> Result<(), JournalError<D::Error>> {
        self.validate_device(device)?;

        if entries.is_empty() || entries.len() > self.layout.capacity() {
            return Err(JournalError::InvalidEntryCount);
        }

        if self.read_control(device)? != Control::Empty {
            return Err(JournalError::PendingTransaction);
        }

        let mut descriptors = [0; BLOCK_SIZE];

        for (index, entry) in entries.iter().enumerate() {
            if !self.layout.allows_target(entry.target()) {
                return Err(JournalError::InvalidTarget);
            }

            if entries[..index]
                .iter()
                .any(|previous| previous.target() == entry.target())
            {
                return Err(JournalError::DuplicateTarget);
            }

            entry.descriptor().write(&mut descriptors, index);
        }

        for (index, entry) in entries.iter().enumerate() {
            let address = self
                .layout
                .payload(index)
                .ok_or(JournalError::InvalidEntryCount)?;

            device
                .write_block(address, entry.block())
                .map_err(JournalError::Device)?;
        }

        device
            .write_block(self.layout.descriptors(), &descriptors)
            .map_err(JournalError::Device)?;

        device.flush().map_err(JournalError::Device)?;

        let control = Control::Committed {
            count: entries.len(),
            descriptor_checksum: checksum(&descriptors),
        };

        device
            .write_block(self.layout.control(), &control.encode())
            .map_err(JournalError::Device)?;

        device.flush().map_err(JournalError::Device)
    }

    pub(super) fn validate_device<D: BlockDevice>(
        &self,
        device: &D,
    ) -> Result<(), JournalError<D::Error>> {
        if self.layout.end() != device.block_count() {
            return Err(JournalError::InvalidLayout);
        }

        Ok(())
    }

    pub(super) fn read_control<D: BlockDevice>(
        &self,
        device: &mut D,
    ) -> Result<Control, JournalError<D::Error>> {
        let mut block = [0; BLOCK_SIZE];

        device
            .read_block(self.layout.control(), &mut block)
            .map_err(JournalError::Device)?;

        Control::decode(&block).ok_or(JournalError::InvalidControl)
    }

    pub(super) fn clear<D: BlockDevice>(
        &self,
        device: &mut D,
    ) -> Result<(), JournalError<D::Error>> {
        device
            .write_block(self.layout.control(), &Control::Empty.encode())
            .map_err(JournalError::Device)?;

        device.flush().map_err(JournalError::Device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDevice;

    #[test]
    fn initializes_empty_journal() {
        let mut blocks = [[42; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        journal.initialize(&mut device).unwrap();

        assert_eq!(journal.read_control(&mut device), Ok(Control::Empty));
    }

    #[test]
    fn commit_does_not_modify_destination() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        let replacement = [42; BLOCK_SIZE];

        journal
            .commit(&mut device, &[JournalEntry::new(2, &replacement)])
            .unwrap();

        let mut output = [0; BLOCK_SIZE];
        device.read_block(2, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_empty_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());

        assert_eq!(
            journal.commit(&mut device, &[]),
            Err(JournalError::InvalidEntryCount)
        );
    }

    #[test]
    fn rejects_excessive_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 1).unwrap());
        let block = [42; BLOCK_SIZE];

        let entries = [JournalEntry::new(2, &block), JournalEntry::new(3, &block)];

        assert_eq!(
            journal.commit(&mut device, &entries),
            Err(JournalError::InvalidEntryCount)
        );
    }

    #[test]
    fn rejects_invalid_targets() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        for target in [0, journal.layout().start(), 16, u64::MAX] {
            assert_eq!(
                journal.commit(&mut device, &[JournalEntry::new(target, &block)]),
                Err(JournalError::InvalidTarget)
            );
        }
    }

    #[test]
    fn rejects_duplicate_targets() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];

        let entries = [JournalEntry::new(2, &block), JournalEntry::new(2, &block)];

        assert_eq!(
            journal.commit(&mut device, &entries),
            Err(JournalError::DuplicateTarget)
        );
    }

    #[test]
    fn rejects_pending_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(16, 4).unwrap());
        let block = [42; BLOCK_SIZE];
        let entries = [JournalEntry::new(2, &block)];

        journal.commit(&mut device, &entries).unwrap();

        assert_eq!(
            journal.commit(&mut device, &entries),
            Err(JournalError::PendingTransaction)
        );
    }

    #[test]
    fn rejects_mismatched_device_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);
        let journal = Journal::new(JournalLayout::new(32, 4).unwrap());

        assert_eq!(
            journal.initialize(&mut device),
            Err(JournalError::InvalidLayout)
        );
    }
}
