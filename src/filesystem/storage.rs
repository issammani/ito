//! Shared inode data storage.

use core::cmp::min;

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeId, MAX_FILE_SIZE};

use super::Filesystem;

impl<D: BlockDevice> Filesystem<D> {
    /// Reads data from an inode.
    pub(super) fn read_data(
        &mut self,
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

            let destination = &mut output[processed..processed + count];

            if let Some(physical) = inode.block(index) {
                self.device
                    .read_block(physical, &mut block)
                    .map_err(FilesystemError::Device)?;

                destination.copy_from_slice(&block[start..start + count]);
            } else {
                destination.fill(0);
            }

            processed += count;
        }

        Ok(processed)
    }

    /// Writes data to an inode, allocating blocks when necessary.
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

            let existing = inode.block(index);

            if let Some(physical) = existing {
                if count != BLOCK_SIZE {
                    self.device
                        .read_block(physical, &mut block)
                        .map_err(FilesystemError::Device)?;
                }
            } else {
                block.fill(0);
            }

            block[start..start + count].copy_from_slice(&input[processed..processed + count]);

            let physical = match existing {
                Some(physical) => physical,
                None => self.allocator.allocate(&mut self.device)?,
            };

            if let Err(error) = self.device.write_block(physical, &block) {
                if existing.is_none() {
                    self.allocator.free(&mut self.device, physical)?;
                }

                return Err(FilesystemError::Device(error));
            }

            let previous_size = inode.size();
            let size = previous_size.max(position + count as u64);

            if existing.is_none() {
                inode
                    .set_block(index, Some(physical))
                    .map_err(|_| FilesystemError::InvalidReference)?;
            }

            if size != previous_size {
                inode
                    .set_size(size)
                    .map_err(|_| FilesystemError::FileTooLarge)?;
            }

            if existing.is_none() || size != previous_size {
                inode.write(&mut self.device, id)?;
            }

            processed += count;
        }

        Ok(processed)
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

        let previous = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;
        let remaining = size.div_ceil(BLOCK_SIZE as u64) as usize;

        // Clear unused bytes in the last retained block.
        let tail = (size % BLOCK_SIZE as u64) as usize;

        if tail != 0
            && let Some(physical) = inode.block(remaining - 1)
        {
            let mut block = [0; BLOCK_SIZE];

            self.device
                .read_block(physical, &mut block)
                .map_err(FilesystemError::Device)?;

            block[tail..].fill(0);

            self.device
                .write_block(physical, &block)
                .map_err(FilesystemError::Device)?;
        }

        let original = inode.clone();

        for index in remaining..previous {
            inode
                .set_block(index, None)
                .map_err(|_| FilesystemError::InvalidReference)?;
        }

        inode
            .set_size(size)
            .map_err(|_| FilesystemError::FileTooLarge)?;

        // Remove references before releasing physical storage.
        inode.write(&mut self.device, id)?;

        for index in remaining..previous {
            if let Some(physical) = original.block(index) {
                self.allocator.free(&mut self.device, physical)?;
            }
        }

        Ok(())
    }
}
