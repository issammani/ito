//! File-backed block storage.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};

/// A block device backed by a file.
pub struct FileDevice {
    file: File,
    block_count: u64,
}

impl FileDevice {
    /// Creates a new disk image with the given number of blocks.
    ///
    /// Fails if the file already exists.
    pub fn create(path: impl AsRef<Path>, block_count: u64) -> io::Result<Self> {
        let size = block_count
            .checked_mul(BLOCK_SIZE as u64)
            .ok_or(io::ErrorKind::InvalidInput)?;

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;

        file.set_len(size)?;
        file.sync_all()?;

        Ok(Self { file, block_count })
    }

    /// Opens an existing disk image.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;

        let size = file.metadata()?.len();

        if !size.is_multiple_of(BLOCK_SIZE as u64) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Disk image is not block-aligned",
            ));
        }

        Ok(Self {
            file,
            block_count: size / BLOCK_SIZE as u64,
        })
    }

    /// Seeks to the beginning of the requested block.
    fn seek_block(&mut self, id: BlockId) -> io::Result<()> {
        if id >= self.block_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Block address is out of bounds",
            ));
        }

        self.file.seek(SeekFrom::Start(id * BLOCK_SIZE as u64))?;

        Ok(())
    }
}

impl BlockDevice for FileDevice {
    type Error = io::Error;

    fn block_count(&self) -> u64 {
        self.block_count
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> io::Result<()> {
        self.seek_block(id)?;
        self.file.read_exact(block)
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> io::Result<()> {
        self.seek_block(id)?;
        self.file.write_all(block)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    /// Temporary disk image removed when the test finishes.
    struct TestImage {
        path: PathBuf,
    }

    impl TestImage {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let path =
                std::env::temp_dir().join(std::format!("ito-{}-{id}.img", std::process::id()));

            Self { path }
        }
    }

    impl Drop for TestImage {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn create_device() {
        let image = TestImage::new();
        let device = FileDevice::create(&image.path, 4).unwrap();

        assert_eq!(device.block_count(), 4);
        assert_eq!(
            std::fs::metadata(&image.path).unwrap().len(),
            4 * BLOCK_SIZE as u64
        );
    }

    #[test]
    fn new_blocks_are_zeroed() {
        let image = TestImage::new();
        let mut device = FileDevice::create(&image.path, 1).unwrap();
        let mut output = [42; BLOCK_SIZE];

        device.read_block(0, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE]);
    }

    #[test]
    fn write_and_read_block() {
        let image = TestImage::new();
        let mut device = FileDevice::create(&image.path, 2).unwrap();
        let mut output = [0; BLOCK_SIZE];

        device.write_block(1, &[42; BLOCK_SIZE]).unwrap();
        device.read_block(1, &mut output).unwrap();

        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn writes_do_not_affect_other_blocks() {
        let image = TestImage::new();
        let mut device = FileDevice::create(&image.path, 2).unwrap();
        let mut output = [0; BLOCK_SIZE];

        device.write_block(1, &[42; BLOCK_SIZE]).unwrap();
        device.read_block(0, &mut output).unwrap();

        assert_eq!(output, [0; BLOCK_SIZE]);
    }

    #[test]
    fn data_persists_after_reopening() {
        let image = TestImage::new();

        {
            let mut device = FileDevice::create(&image.path, 2).unwrap();

            device.write_block(1, &[42; BLOCK_SIZE]).unwrap();
            device.flush().unwrap();
        }

        let mut device = FileDevice::open(&image.path).unwrap();
        let mut output = [0; BLOCK_SIZE];

        device.read_block(1, &mut output).unwrap();

        assert_eq!(device.block_count(), 2);
        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn read_out_of_bounds() {
        let image = TestImage::new();
        let mut device = FileDevice::create(&image.path, 1).unwrap();
        let mut output = [0; BLOCK_SIZE];

        let error = device.read_block(1, &mut output).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn write_out_of_bounds() {
        let image = TestImage::new();
        let mut device = FileDevice::create(&image.path, 1).unwrap();

        let error = device.write_block(1, &[42; BLOCK_SIZE]).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn rejects_unaligned_image() {
        let image = TestImage::new();

        std::fs::write(&image.path, [0; 10]).unwrap();

        assert!(matches!(
            FileDevice::open(&image.path),
            Err(error) if error.kind() == io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn does_not_overwrite_existing_image() {
        let image = TestImage::new();

        FileDevice::create(&image.path, 1).unwrap();

        assert!(matches!(
            FileDevice::create(&image.path, 2),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists
        ));
    }

    #[test]
    fn rejects_oversized_device() {
        let image = TestImage::new();

        assert!(matches!(
            FileDevice::create(&image.path, u64::MAX),
            Err(error) if error.kind() == io::ErrorKind::InvalidInput
        ));

        assert!(!image.path.exists());
    }
}
