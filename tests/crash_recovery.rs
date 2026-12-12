//! End-to-end crash recovery tests.

use ito::block::{BLOCK_SIZE, Block, BlockDevice, BlockId};
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;
use ito::transaction::StagedBlock;

const DEVICE_BLOCKS: usize = 32;
const JOURNAL_CAPACITY: usize = 8;
const MAX_FAILURE_POINTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Interrupted,
    OutOfBounds,
}

/// Simulates storage with volatile writes and explicit durability.
struct FaultDevice<'a> {
    volatile: &'a mut [Block],
    durable: &'a mut [Block],
    remaining: Option<usize>,
}

impl<'a> FaultDevice<'a> {
    fn new(volatile: &'a mut [Block], durable: &'a mut [Block], fail_after: usize) -> Self {
        assert_eq!(volatile.len(), durable.len());

        volatile.copy_from_slice(durable);

        Self {
            volatile,
            durable,
            remaining: Some(fail_after),
        }
    }

    fn checkpoint(&mut self) -> Result<(), Fault> {
        if let Some(remaining) = &mut self.remaining {
            if *remaining == 0 {
                return Err(Fault::Interrupted);
            }

            *remaining -= 1;
        }

        Ok(())
    }
}

impl BlockDevice for FaultDevice<'_> {
    type Error = Fault;

    fn block_count(&self) -> u64 {
        self.volatile.len() as u64
    }

    fn read_block(&mut self, id: BlockId, block: &mut Block) -> Result<(), Self::Error> {
        let index = usize::try_from(id).map_err(|_| Fault::OutOfBounds)?;

        let source = self.volatile.get(index).ok_or(Fault::OutOfBounds)?;

        block.copy_from_slice(source);

        Ok(())
    }

    fn write_block(&mut self, id: BlockId, block: &Block) -> Result<(), Self::Error> {
        self.checkpoint()?;

        let index = usize::try_from(id).map_err(|_| Fault::OutOfBounds)?;

        let target = self.volatile.get_mut(index).ok_or(Fault::OutOfBounds)?;

        target.copy_from_slice(block);

        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.checkpoint()?;

        self.durable.copy_from_slice(self.volatile);

        Ok(())
    }
}

fn formatted_device() -> Vec<Block> {
    let mut blocks = vec![[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    Filesystem::format_journaled(MemoryDevice::new(&mut blocks), JOURNAL_CAPACITY, &mut slots)
        .unwrap();

    blocks
}

fn device_with_file(contents: &[u8]) -> Vec<Block> {
    let mut blocks = formatted_device();
    let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

    {
        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut blocks), &mut slots).unwrap();

        let root = fs.root();

        fs.transaction(|fs| {
            let id = fs.create_entry(root, "file", InodeKind::File)?;

            fs.write(id, 0, contents)?;

            Ok(())
        })
        .unwrap();
    }

    blocks
}

#[test]
fn crash_during_creation_is_atomic() {
    let baseline = formatted_device();
    let contents = b"Hello, Ito!";

    let mut interrupted = 0;
    let mut completed = false;

    for fail_after in 0..MAX_FAILURE_POINTS {
        let mut durable = baseline.clone();
        let mut volatile = baseline.clone();
        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let success = {
            let device = FaultDevice::new(&mut volatile, &mut durable, fail_after);

            match Filesystem::open_journaled(device, &mut slots) {
                Ok(mut fs) => {
                    let root = fs.root();

                    fs.transaction(|fs| {
                        let id = fs.create_entry(root, "file", InodeKind::File)?;

                        fs.write(id, 0, contents)?;

                        Ok(())
                    })
                    .is_ok()
                }
                Err(_) => false,
            }
        };

        // Simulate power loss by discarding volatile storage.
        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut durable), &mut slots).unwrap();

        let root = fs.root();

        match fs.lookup(root, "file") {
            Ok(id) => {
                let mut output = [0; 11];

                assert_eq!(fs.read(id, 0, &mut output).unwrap(), contents.len());

                assert_eq!(&output, contents);
                assert_eq!(fs.entry_count(root).unwrap(), 1);
            }
            Err(error) => {
                assert!(matches!(error, ito::error::FilesystemError::NotFound));

                assert!(!success);
                assert_eq!(fs.entry_count(root).unwrap(), 0);
            }
        }

        if success {
            completed = true;
            break;
        }

        interrupted += 1;
    }

    assert!(interrupted > 0);
    assert!(completed);
}

#[test]
fn crash_during_overwrite_is_atomic() {
    let original = [0x41; BLOCK_SIZE];
    let replacement = [0x42; BLOCK_SIZE];

    let baseline = device_with_file(&original);

    let mut interrupted = 0;
    let mut completed = false;

    for fail_after in 0..MAX_FAILURE_POINTS {
        let mut durable = baseline.clone();
        let mut volatile = baseline.clone();
        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let success = {
            let device = FaultDevice::new(&mut volatile, &mut durable, fail_after);

            match Filesystem::open_journaled(device, &mut slots) {
                Ok(mut fs) => {
                    let id = fs.lookup(fs.root(), "file").unwrap();

                    fs.transaction(|fs| {
                        fs.write(id, 0, &replacement)?;

                        Ok(())
                    })
                    .is_ok()
                }
                Err(_) => false,
            }
        };

        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut durable), &mut slots).unwrap();

        let id = fs.lookup(fs.root(), "file").unwrap();
        let mut output = [0; BLOCK_SIZE];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), BLOCK_SIZE);

        assert!(
            output == original || output == replacement,
            "inconsistent contents at failure point {fail_after}"
        );

        if success {
            assert_eq!(output, replacement);

            completed = true;
            break;
        }

        interrupted += 1;
    }

    assert!(interrupted > 0);
    assert!(completed);
}

#[test]
fn crash_during_raw_overwrite_is_atomic() {
    let original: Block = core::array::from_fn(|index| (index % 256) as u8);

    let replacement: Block = core::array::from_fn(|index| (255 - index % 256) as u8);

    let baseline = device_with_file(&original);

    let mut interrupted = 0;
    let mut completed = false;

    for fail_after in 0..MAX_FAILURE_POINTS {
        let mut durable = baseline.clone();
        let mut volatile = baseline.clone();
        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let success = {
            let device = FaultDevice::new(&mut volatile, &mut durable, fail_after);

            match Filesystem::open_journaled(device, &mut slots) {
                Ok(mut fs) => {
                    let id = fs.lookup(fs.root(), "file").unwrap();

                    fs.transaction(|fs| {
                        fs.write(id, 0, &replacement)?;

                        Ok(())
                    })
                    .is_ok()
                }
                Err(_) => false,
            }
        };

        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut durable), &mut slots).unwrap();

        let id = fs.lookup(fs.root(), "file").unwrap();
        let mut output = [0; BLOCK_SIZE];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), BLOCK_SIZE);

        assert!(
            output == original || output == replacement,
            "inconsistent raw block at failure point {fail_after}"
        );

        if success {
            assert_eq!(output, replacement);

            completed = true;
            break;
        }

        interrupted += 1;
    }

    assert!(interrupted > 0);
    assert!(completed);
}

#[test]
fn crash_during_multiblock_write_is_atomic() {
    let original = [0x41; BLOCK_SIZE * 2];
    let replacement = [0x42; BLOCK_SIZE * 2];

    let baseline = device_with_file(&original);

    let mut interrupted = 0;
    let mut completed = false;

    for fail_after in 0..MAX_FAILURE_POINTS {
        let mut durable = baseline.clone();
        let mut volatile = baseline.clone();
        let mut slots = [const { StagedBlock::new() }; JOURNAL_CAPACITY];

        let success = {
            let device = FaultDevice::new(&mut volatile, &mut durable, fail_after);

            match Filesystem::open_journaled(device, &mut slots) {
                Ok(mut fs) => {
                    let id = fs.lookup(fs.root(), "file").unwrap();

                    fs.transaction(|fs| {
                        fs.write(id, 0, &replacement)?;

                        Ok(())
                    })
                    .is_ok()
                }
                Err(_) => false,
            }
        };

        let mut fs =
            Filesystem::open_journaled(MemoryDevice::new(&mut durable), &mut slots).unwrap();

        let id = fs.lookup(fs.root(), "file").unwrap();
        let mut output = [0; BLOCK_SIZE * 2];

        assert_eq!(fs.read(id, 0, &mut output).unwrap(), output.len());

        assert!(
            output == original || output == replacement,
            "partial transaction at failure point {fail_after}"
        );

        if success {
            assert_eq!(output, replacement);

            completed = true;
            break;
        }

        interrupted += 1;
    }

    assert!(interrupted > 0);
    assert!(completed);
}
