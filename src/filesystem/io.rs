//! Offset-based file input and output.

use core::cmp::min;

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeId, InodeKind, MAX_FILE_SIZE};

use super::Filesystem;

impl<D: BlockDevice> Filesystem<D> {
    /// Reads file contents starting at the given byte offset.
    ///
    /// Returns the number of bytes read. Reading beyond the end
    /// of the file returns zero bytes.
    pub fn read(
        &mut self,
        id: InodeId,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, FilesystemError<D::Error>> {
        let inode = self.file_inode(id)?;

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

    /// Writes file contents starting at the given byte offset.
    ///
    /// Extends the file when necessary. Unwritten regions between
    /// the previous end of the file and the offset read as zeros.
    ///
    /// An error may leave a partially completed write.
    pub fn write(
        &mut self,
        id: InodeId,
        offset: u64,
        input: &[u8],
    ) -> Result<usize, FilesystemError<D::Error>> {
        let mut inode = self.file_inode(id)?;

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

    /// Reads and validates a regular file inode.
    fn file_inode(&mut self, id: InodeId) -> Result<Inode, FilesystemError<D::Error>> {
        let inode = self.inode(id)?;

        if inode.kind() != InodeKind::File {
            return Err(FilesystemError::NotAFile);
        }

        self.validate_references(id, &inode)?;

        Ok(inode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AllocatorError;
    use crate::memory::MemoryDevice;

    #[test]
    fn writes_and_reads_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [0; 5];

        assert_eq!(fs.write(id, 0, b"hello").unwrap(), 5);
        assert_eq!(fs.read(id, 0, &mut output).unwrap(), 5);
        assert_eq!(&output, b"hello");
        assert_eq!(fs.inode(id).unwrap().size(), 5);
    }

    #[test]
    fn overwrites_partial_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [0; 5];

        fs.write(id, 0, b"hello").unwrap();
        fs.write(id, 1, b"ipp").unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hippo");
        assert_eq!(fs.inode(id).unwrap().size(), 5);
    }

    #[test]
    fn writes_across_block_boundary() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let offset = BLOCK_SIZE as u64 - 2;
        let mut output = [0; 4];

        fs.write(id, offset, b"abcd").unwrap();
        fs.read(id, offset, &mut output).unwrap();

        assert_eq!(&output, b"abcd");
        assert_eq!(fs.inode(id).unwrap().size(), offset + 4);
    }

    #[test]
    fn reads_until_end_of_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [42; 4];

        fs.write(id, 0, b"abc").unwrap();

        assert_eq!(fs.read(id, 1, &mut output).unwrap(), 2);
        assert_eq!(output, [b'b', b'c', 42, 42]);
        assert_eq!(fs.read(id, 3, &mut output).unwrap(), 0);
        assert_eq!(fs.read(id, u64::MAX, &mut output).unwrap(), 0);
    }

    #[test]
    fn supports_sparse_files() {
        let mut blocks = [[42; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let offset = BLOCK_SIZE as u64 * 2 + 1;
        let mut output = [42; BLOCK_SIZE * 2 + 2];

        fs.write(id, offset, b"x").unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert!(output[..offset as usize].iter().all(|&byte| byte == 0));
        assert_eq!(output[offset as usize], b'x');

        let inode = fs.inode(id).unwrap();

        assert_eq!(inode.block(0), None);
        assert_eq!(inode.block(1), None);
        assert!(inode.block(2).is_some());
    }

    #[test]
    fn extends_existing_block_with_zeros() {
        let mut blocks = [[42; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [42; 5];

        fs.write(id, 0, b"a").unwrap();
        fs.write(id, 4, b"b").unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, [b'a', 0, 0, 0, b'b']);
    }

    #[test]
    fn overwrites_full_block_without_allocating() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [0; BLOCK_SIZE];

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();
        let physical = fs.inode(id).unwrap().block(0);

        fs.write(id, 0, &[2; BLOCK_SIZE]).unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(fs.inode(id).unwrap().block(0), physical);
        assert_eq!(output, [2; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_invalid_operations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let root = fs.root();

        assert_eq!(fs.write(root, 0, b"x"), Err(FilesystemError::NotAFile));
        assert_eq!(fs.read(root, 0, &mut [0]), Err(FilesystemError::NotAFile));
        assert_eq!(fs.write(0, 0, b"x"), Err(FilesystemError::NotFound));
        assert_eq!(
            fs.write(id, MAX_FILE_SIZE, b"x"),
            Err(FilesystemError::FileTooLarge)
        );
        assert_eq!(
            fs.write(id, u64::MAX, b"x"),
            Err(FilesystemError::FileTooLarge)
        );
        assert_eq!(fs.inode(id).unwrap().size(), 0);
    }

    #[test]
    fn supports_maximum_file_size() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [0];

        fs.write(id, MAX_FILE_SIZE - 1, b"x").unwrap();
        fs.read(id, MAX_FILE_SIZE - 1, &mut output).unwrap();

        assert_eq!(fs.inode(id).unwrap().size(), MAX_FILE_SIZE);
        assert_eq!(output, [b'x']);
    }

    #[test]
    fn handles_empty_operations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        assert_eq!(fs.write(id, 100, b"").unwrap(), 0);
        assert_eq!(fs.read(id, 0, &mut []).unwrap(), 0);
        assert_eq!(fs.inode(id).unwrap().size(), 0);
        assert_eq!(fs.inode(id).unwrap().block(0), None);
    }

    #[test]
    fn preserves_completed_blocks_when_out_of_space() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [0; BLOCK_SIZE];

        assert_eq!(
            fs.write(id, 0, &[42; BLOCK_SIZE + 1]),
            Err(FilesystemError::Allocator(AllocatorError::OutOfSpace))
        );

        assert_eq!(fs.inode(id).unwrap().size(), BLOCK_SIZE as u64);
        assert_eq!(fs.read(id, 0, &mut output).unwrap(), BLOCK_SIZE);
        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn persists_file_contents() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"ito").unwrap();
        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();
        let mut output = [0; 3];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"ito");
    }

    #[test]
    fn reclaims_file_storage() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, b"old data").unwrap();
        fs.remove(id).unwrap();

        let id = fs.create(InodeKind::File).unwrap();
        let mut output = [42; 4];

        fs.write(id, 3, b"x").unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, [0, 0, 0, b'x']);
    }
}
