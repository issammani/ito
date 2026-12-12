//! Offset-based file input and output.

use crate::block::BlockDevice;
use crate::error::FilesystemError;
use crate::inode::{Inode, InodeId, InodeKind};

use crate::observer::AccessObserver;

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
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

        self.read_data(Some(id), &inode, offset, output)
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

        self.write_data(id, &mut inode, offset, input)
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
    use crate::block::BLOCK_SIZE;
    use crate::encoding::Encoding;
    use crate::error::AllocatorError;
    use crate::inode::MAX_FILE_SIZE;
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

        let input: [u8; BLOCK_SIZE + 1] = core::array::from_fn(|index| (index % 255 + 1) as u8);

        assert_eq!(
            fs.write(id, 0, &input),
            Err(FilesystemError::Allocator(AllocatorError::OutOfSpace))
        );

        assert_eq!(fs.inode(id).unwrap().size(), BLOCK_SIZE as u64);
        assert_eq!(fs.read(id, 0, &mut output).unwrap(), BLOCK_SIZE);
        assert_eq!(&output, &input[..BLOCK_SIZE]);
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

    #[test]
    fn writes_zero_blocks_without_physical_storage() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[0; BLOCK_SIZE * 2]).unwrap();

        let inode = fs.inode(id).unwrap();

        assert_eq!(inode.size(), BLOCK_SIZE as u64 * 2);
        assert!(inode.reference(0).unwrap().is_zero());
        assert!(inode.reference(1).unwrap().is_zero());

        let mut output = [42; BLOCK_SIZE * 2];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE * 2]);
    }

    #[test]
    fn compresses_multiple_blocks_into_one_page() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let input = [42; BLOCK_SIZE * 4];
        let mut output = [0; BLOCK_SIZE * 4];

        fs.write(id, 0, &input).unwrap();
        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(input, output);

        let inode = fs.inode(id).unwrap();
        let address = inode.block(0).unwrap();

        for index in 0..4 {
            let reference = inode.reference(index).unwrap();

            assert_eq!(reference.encoding(), Encoding::Rle);
            assert_eq!(reference.address(), Some(address));
        }
    }

    #[test]
    fn persists_mixed_physical_representations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let raw: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);

        fs.write(id, 0, &raw).unwrap();
        fs.write(id, BLOCK_SIZE as u64, &[42; BLOCK_SIZE]).unwrap();
        fs.write(id, BLOCK_SIZE as u64 * 2, &[0; BLOCK_SIZE])
            .unwrap();

        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();
        let inode = fs.inode(id).unwrap();

        assert_eq!(inode.reference(0).unwrap().encoding(), Encoding::Raw);
        assert_eq!(inode.reference(1).unwrap().encoding(), Encoding::Rle);
        assert_eq!(inode.reference(2).unwrap().encoding(), Encoding::Zero);

        let mut output = [0; BLOCK_SIZE * 3];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output[..BLOCK_SIZE], &raw);
        assert_eq!(&output[BLOCK_SIZE..BLOCK_SIZE * 2], &[42; BLOCK_SIZE]);
        assert_eq!(&output[BLOCK_SIZE * 2..], &[0; BLOCK_SIZE]);
    }

    #[test]
    fn transitions_between_physical_representations() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let raw: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);

        let mut output = [0; BLOCK_SIZE];

        fs.write(id, 0, &raw).unwrap();

        let inode = fs.inode(id).unwrap();
        let raw_address = inode.block(0).unwrap();

        assert_eq!(inode.reference(0).unwrap().encoding(), Encoding::Raw);

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let inode = fs.inode(id).unwrap();
        let packed_address = inode.block(0).unwrap();

        assert_eq!(inode.reference(0).unwrap().encoding(), Encoding::Rle);

        assert!(
            !fs.allocator
                .is_allocated(&mut fs.device, raw_address)
                .unwrap()
        );

        fs.read(id, 0, &mut output).unwrap();
        assert_eq!(output, [42; BLOCK_SIZE]);

        fs.write(id, 0, &[0; BLOCK_SIZE]).unwrap();

        assert!(fs.inode(id).unwrap().reference(0).unwrap().is_zero());

        assert!(
            !fs.allocator
                .is_allocated(&mut fs.device, packed_address)
                .unwrap()
        );

        fs.read(id, 0, &mut output).unwrap();
        assert_eq!(output, [0; BLOCK_SIZE]);

        fs.write(id, 0, &raw).unwrap();

        assert_eq!(
            fs.inode(id).unwrap().reference(0).unwrap().encoding(),
            Encoding::Raw
        );

        fs.read(id, 0, &mut output).unwrap();
        assert_eq!(output, raw);
    }

    #[test]
    fn overwriting_with_zeros_preserves_shared_payloads() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[1; BLOCK_SIZE]).unwrap();
        fs.write(id, BLOCK_SIZE as u64, &[2; BLOCK_SIZE]).unwrap();

        fs.write(id, 0, &[0; BLOCK_SIZE]).unwrap();

        let inode = fs.inode(id).unwrap();

        assert!(inode.reference(0).unwrap().is_zero());
        assert_eq!(inode.reference(1).unwrap().encoding(), Encoding::Rle);

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, BLOCK_SIZE as u64, &mut output).unwrap();

        assert_eq!(output, [2; BLOCK_SIZE]);
    }

    #[test]
    fn overwrites_raw_block_on_full_device() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let first: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);

        let second: [u8; BLOCK_SIZE] = core::array::from_fn(|index| !(index as u8));

        fs.write(id, 0, &first).unwrap();

        let reference = fs.inode(id).unwrap().reference(0).unwrap();

        fs.write(id, 0, &second).unwrap();

        assert_eq!(fs.inode(id).unwrap().reference(0), Some(reference));

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, second);
    }
}
