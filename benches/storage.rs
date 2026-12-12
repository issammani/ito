//! Storage efficiency and throughput benchmarks.

use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::{Duration, Instant};

use ito::block::{BLOCK_SIZE, BlockId};
use ito::encoding::Encoding;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;

const LOGICAL_BLOCKS: usize = 256;
const DEVICE_BLOCKS: usize = 512;
const ITERATIONS: usize = 10;
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy)]
enum Workload {
    Zero,
    Repeated,
    Runs,
    Mixed,
    Random,
}

impl Workload {
    fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::Repeated => "repeated",
            Self::Runs => "runs",
            Self::Mixed => "mixed",
            Self::Random => "random",
        }
    }

    fn generate(self) -> Vec<u8> {
        let mut data = vec![0; LOGICAL_BLOCKS * BLOCK_SIZE];
        let mut random = Random::new(42);

        for (index, block) in data.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            match self {
                Self::Zero => {}
                Self::Repeated => {
                    block.fill((index % 255 + 1) as u8);
                }
                Self::Runs => {
                    fill_runs(block);
                }
                Self::Mixed => match index % 4 {
                    0 => block.fill(0),
                    1 => block.fill(42),
                    2 => fill_runs(block),
                    _ => random.fill(block),
                },
                Self::Random => {
                    random.fill(block);
                }
            }
        }

        data
    }
}

/// Generates deterministic runs of repeated bytes.
fn fill_runs(block: &mut [u8]) {
    const RUN_LENGTH: usize = 32;

    for (index, run) in block.chunks_mut(RUN_LENGTH).enumerate() {
        run.fill((index % 255 + 1) as u8);
    }
}

/// Deterministic pseudorandom byte generator.
///
/// Used only to generate reproducible benchmark inputs.
struct Random {
    state: u64,
}

impl Random {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;

        self.state
    }

    fn fill(&mut self, output: &mut [u8]) {
        for chunk in output.chunks_mut(size_of::<u64>()) {
            let bytes = self.next().to_le_bytes();

            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }
}

/// Physical storage consumed by a file.
#[derive(Debug, Default, PartialEq, Eq)]
struct Storage {
    raw: usize,
    compressed: usize,
    zero: usize,
    physical: BTreeSet<BlockId>,
}

impl Storage {
    fn physical_blocks(&self) -> usize {
        self.physical.len()
    }

    fn physical_bytes(&self) -> usize {
        self.physical_blocks() * BLOCK_SIZE
    }

    fn savings(&self, logical_bytes: usize) -> f64 {
        let ratio = self.physical_bytes() as f64 / logical_bytes as f64;

        (1.0 - ratio) * 100.0
    }
}

struct Sample {
    write: Duration,
    read: Duration,
    storage: Storage,
}

fn measure(input: &[u8]) -> Sample {
    let mut blocks = vec![[0; BLOCK_SIZE]; DEVICE_BLOCKS];

    let device = MemoryDevice::new(&mut blocks);
    let mut filesystem = Filesystem::format(device).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    let start = Instant::now();

    let written = filesystem.write(id, 0, black_box(input)).unwrap();

    let write = start.elapsed();

    assert_eq!(written, input.len());

    let inode = filesystem.inode(id).unwrap();

    let logical_blocks = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;

    let mut storage = Storage::default();

    for index in 0..logical_blocks {
        let reference = inode.reference(index).unwrap();

        match reference.encoding() {
            Encoding::Raw => storage.raw += 1,
            Encoding::Rle => storage.compressed += 1,
            Encoding::Zero => storage.zero += 1,
        }

        if let Some(address) = reference.address() {
            storage.physical.insert(address);
        }
    }

    assert_eq!(
        storage.raw + storage.compressed + storage.zero,
        logical_blocks
    );

    filesystem.flush().unwrap();

    // Reopen the filesystem to verify persistent representations.
    let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();

    let mut output = vec![0; input.len()];

    let start = Instant::now();

    let read = filesystem.read(id, 0, black_box(&mut output)).unwrap();

    let read_duration = start.elapsed();

    assert_eq!(read, input.len());
    assert_eq!(output, input);

    filesystem.remove(id).unwrap();

    // Verify that the device can accommodate another full raw file
    // after reclaiming the previous file's storage.
    let replacement = filesystem.create(InodeKind::File).unwrap();

    let mut raw = vec![0; input.len()];
    Random::new(17).fill(&mut raw);

    assert_eq!(filesystem.write(replacement, 0, &raw).unwrap(), raw.len());

    filesystem.remove(replacement).unwrap();

    Sample {
        write,
        read: read_duration,
        storage,
    }
}

fn throughput(bytes: usize, duration: Duration) -> f64 {
    bytes as f64 / MIB / duration.as_secs_f64()
}

fn median(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();

    let middle = samples.len() / 2;

    if samples.len().is_multiple_of(2) {
        (samples[middle - 1] + samples[middle]) / 2
    } else {
        samples[middle]
    }
}

fn benchmark(workload: Workload) {
    let input = workload.generate();

    // Warm up before collecting measurements.
    let warmup = measure(&input);

    let mut writes = Vec::with_capacity(ITERATIONS);
    let mut reads = Vec::with_capacity(ITERATIONS);

    for _ in 0..ITERATIONS {
        let sample = measure(&input);

        assert_eq!(sample.storage, warmup.storage);

        writes.push(sample.write);
        reads.push(sample.read);
    }

    let write = median(&mut writes);
    let read = median(&mut reads);
    let storage = warmup.storage;

    println!(
        "{:<12} {:>8} {:>8} {:>8} {:>9.2}% {:>12.2} {:>12.2}",
        workload.name(),
        storage.raw,
        storage.compressed,
        storage.physical_blocks(),
        storage.savings(input.len()),
        throughput(input.len(), write),
        throughput(input.len(), read),
    );
}

fn main() {
    println!("Ito: Storage efficiency");
    println!("Block size: {BLOCK_SIZE} bytes");
    println!("Logical blocks: {LOGICAL_BLOCKS}");
    println!("Device blocks: {DEVICE_BLOCKS}");
    println!(
        "Logical size: {:.2} MiB",
        (LOGICAL_BLOCKS * BLOCK_SIZE) as f64 / MIB
    );
    println!("Iterations: {ITERATIONS}");
    println!("Device: in-memory");
    println!("Statistic: median");
    println!();

    println!(
        "{:<12} {:>8} {:>8} {:>8} {:>10} {:>12} {:>12}",
        "Workload", "Raw", "RLE", "Physical", "Savings", "Write MiB/s", "Read MiB/s",
    );

    println!("{}", "-".repeat(88));

    for workload in [
        Workload::Zero,
        Workload::Repeated,
        Workload::Runs,
        Workload::Mixed,
        Workload::Random,
    ] {
        benchmark(workload);
    }
}
