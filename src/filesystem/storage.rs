//! Shared inode data storage.

use core::cmp::min;

use crate::access::AccessKind;
use crate::tracking::BlockKey;

use crate::block::{BLOCK_SIZE, Block, BlockDevice};
use crate::block_ref::BlockRef;
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeId, InodeKind, MAX_FILE_SIZE};

use crate::observer::AccessObserver;

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Reads data from an inode.
    pub(super) fn read_data(
        &mut self,
        id: Option<InodeId>,
        inode: &Inode,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, FilesystemError<D::Error>> {
        if offset >= inode.size() || output.is_empty() {
            return Ok(0);
        }

        let length = min(output.len() as u64, inode.size() - offset) as usize;
        let mut processed = 0;
        let mut block = [0; BLOCK_SIZE];

        while processed < length {
            let position = offset + processed as u64;
            let index = (position / BLOCK_SIZE as u64) as usize;
            let start = (position % BLOCK_SIZE as u64) as usize;
            let count = min(BLOCK_SIZE - start, length - processed);

            let reference = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            self.read_physical(reference, &mut block)?;

            output[processed..processed + count].copy_from_slice(&block[start..start + count]);

            if let Some(id) = id {
                self.observer
                    .record(BlockKey::new(id, index), AccessKind::Read);
            }

            processed += count;
        }

        Ok(processed)
    }

    /// Writes data using adaptive physical representations.
    pub(super) fn write_data(
        &mut self,
        id: InodeId,
        inode: &mut Inode,
        offset: u64,
        input: &[u8],
    ) -> Result<usize, FilesystemError<D::Error>> {
        if input.is_empty() {
            return Ok(0);
        }

        offset
            .checked_add(input.len() as u64)
            .filter(|&end| end <= MAX_FILE_SIZE)
            .ok_or(FilesystemError::FileTooLarge)?;

        let mut processed = 0;
        let mut block = [0; BLOCK_SIZE];

        while processed < input.len() {
            let position = offset + processed as u64;
            let index = (position / BLOCK_SIZE as u64) as usize;
            let start = (position % BLOCK_SIZE as u64) as usize;
            let count = min(BLOCK_SIZE - start, input.len() - processed);

            let previous = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            if count != BLOCK_SIZE {
                self.read_physical(previous, &mut block)?;
            }

            block[start..start + count].copy_from_slice(&input[processed..processed + count]);

            let size = inode.size().max(position + count as u64);

            self.replace_data_block(id, inode, index, size, &block)?;

            if inode.kind() == InodeKind::File {
                self.observer
                    .record(BlockKey::new(id, index), AccessKind::Write);
            }

            processed += count;
        }

        Ok(processed)
    }

    /// Replaces a logical block and persists its new mapping.
    fn replace_data_block(
        &mut self,
        id: InodeId,
        inode: &mut Inode,
        index: usize,
        size: u64,
        block: &Block,
    ) -> Result<(), FilesystemError<D::Error>> {
        let previous = inode
            .reference(index)
            .ok_or(FilesystemError::InvalidReference)?;

        let reference = match inode.kind() {
            InodeKind::File => self.store_physical(inode, previous, block)?,
            InodeKind::Directory => self.store_raw(previous, block)?,
        };

        let previous_size = inode.size();

        inode
            .set_reference(index, reference)
            .map_err(|_| FilesystemError::InvalidReference)?;

        inode
            .set_size(size)
            .map_err(|_| FilesystemError::FileTooLarge)?;

        if reference != previous || size != previous_size {
            inode.write(&mut self.device, id)?;
        }

        // Release the previous representation only after persisting
        // the replacement mapping.
        if reference != previous {
            self.release_physical(previous)?;
        }

        Ok(())
    }

    /// Shrinks an inode and releases unused trailing blocks.
    pub(super) fn shrink_data(
        &mut self,
        id: InodeId,
        inode: &mut Inode,
        size: u64,
    ) -> Result<(), FilesystemError<D::Error>> {
        if size > inode.size() {
            return Err(FilesystemError::InvalidReference);
        }

        if size == inode.size() {
            return Ok(());
        }

        let previous = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;
        let remaining = size.div_ceil(BLOCK_SIZE as u64) as usize;
        let tail = (size % BLOCK_SIZE as u64) as usize;

        // Clear unused bytes in the last retained logical block.
        if tail != 0 {
            let index = remaining - 1;

            let reference = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            if !reference.is_zero() {
                let mut block = [0; BLOCK_SIZE];

                self.read_physical(reference, &mut block)?;

                block[tail..].fill(0);

                self.replace_data_block(id, inode, index, inode.size(), &block)?;
            }
        }

        let original = inode.clone();

        for index in remaining..previous {
            inode
                .set_reference(index, BlockRef::zero())
                .map_err(|_| FilesystemError::InvalidReference)?;
        }

        inode
            .set_size(size)
            .map_err(|_| FilesystemError::FileTooLarge)?;

        // Remove mappings before reclaiming physical storage.
        inode.write(&mut self.device, id)?;

        for index in remaining..previous {
            let reference = original
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            self.release_physical(reference)?;
        }

        Ok(())
    }
}
