//! Journaled volume initialization.

use crate::allocator::{Allocator, BlockKind};
use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeKind};
use crate::journal::{Journal, JournalLayout};
use crate::superblock::SUPERBLOCK_ID;
use crate::transaction::TransactionError;
use crate::volume::Volume;

use super::error::JournaledError;
use super::view::FormatView;

pub(super) fn format_volume<D: BlockDevice>(
    device: &mut D,
    capacity: usize,
    staging_capacity: usize,
) -> Result<Volume, JournaledError<D::Error>> {
    let layout =
        JournalLayout::new(device.block_count(), capacity).map_err(JournaledError::Layout)?;

    if staging_capacity == 0 || staging_capacity > capacity {
        return Err(JournaledError::Transaction(
            TransactionError::InvalidCapacity,
        ));
    }

    let volume = Volume::new(layout);

    // Validate allocator geometry before modifying persistent state.
    {
        let view = FormatView::new(device, volume.filesystem_block_count());

        Allocator::open(&view)
            .map_err(FilesystemError::Allocator)
            .map_err(JournaledError::Filesystem)?;
    }

    // Invalidate any previous filesystem before overwriting metadata.
    device
        .write_block(SUPERBLOCK_ID, &[0; BLOCK_SIZE])
        .map_err(TransactionError::Device)
        .map_err(JournaledError::Transaction)?;

    device
        .flush()
        .map_err(TransactionError::Device)
        .map_err(JournaledError::Transaction)?;

    initialize_filesystem(device, volume).map_err(JournaledError::Filesystem)?;

    Journal::new(layout)
        .initialize(device)
        .map_err(JournaledError::Journal)?;

    // Publish the volume only after all initialization is durable.
    volume.write(device).map_err(JournaledError::Volume)?;

    Ok(volume)
}

fn initialize_filesystem<D: BlockDevice>(
    device: &mut D,
    volume: Volume,
) -> Result<(), FilesystemError<TransactionError<D::Error>>> {
    let mut view = FormatView::new(device, volume.filesystem_block_count());

    let allocator = Allocator::format(&mut view)?;

    let root = allocator.allocate_kind(&mut view, BlockKind::Inode)?;

    Inode::new(InodeKind::Directory).write(&mut view, root)?;

    view.flush().map_err(FilesystemError::Device)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDevice;

    #[test]
    fn initializes_volume_header() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        let volume = format_volume(&mut device, 4, 4).unwrap();

        assert_eq!(Volume::open(&mut device).unwrap(), volume);
        assert_eq!(volume.filesystem_block_count(), 10);
    }

    #[test]
    fn initializes_clean_journal() {
        let mut blocks = [[42; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        let volume = format_volume(&mut device, 4, 4).unwrap();

        assert_eq!(
            Journal::new(volume.journal()).recover(&mut device).unwrap(),
            crate::journal::RecoveryStatus::Clean
        );
    }

    #[test]
    fn invalid_capacity_preserves_device() {
        let mut blocks = [[42; BLOCK_SIZE]; 16];
        let mut device = MemoryDevice::new(&mut blocks);

        assert!(format_volume(&mut device, 4, 5).is_err());

        assert_eq!(blocks, [[42; BLOCK_SIZE]; 16]);
    }

    #[test]
    fn invalid_allocator_geometry_preserves_device() {
        let mut blocks = [[42; BLOCK_SIZE]; 5];
        let mut device = MemoryDevice::new(&mut blocks);

        assert!(format_volume(&mut device, 1, 1).is_err());

        assert_eq!(blocks, [[42; BLOCK_SIZE]; 5]);
    }
}
