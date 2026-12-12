//! Access-driven representation optimization benchmarks.

use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::{Duration, Instant};

use ito::block::BLOCK_SIZE;
use ito::classification::ClassificationPolicy;
use ito::encoding::Encoding;
use ito::filesystem::{Filesystem, RelocationTarget};
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;
use ito::optimization::OptimizationPolicy;
use ito::tracking::{AccessEntry, AccessTracker};

const LOGICAL_BLOCKS: usize = 128;
const DEVICE_BLOCKS: usize = 256;
const HOT_STRIDE: usize = 4;
const TRAINING_ROUNDS: usize = 8;
const READ_ROUNDS: usize = 16;
const ITERATIONS: usize = 10;
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy)]
enum Mode {
    Raw,
    Adaptive,
    Optimized,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Adaptive => "adaptive",
            Self::Optimized => "optimized",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Storage {
    raw: usize,
    compressed: usize,
    physical: usize,
}

struct Sample {
    read: Duration,
    optimization: Duration,
    relocated: usize,
    storage: Storage,
}

fn generate() -> Vec<u8> {
    let mut input = vec![0; LOGICAL_BLOCKS * BLOCK_SIZE];

    for (index, block) in input.chunks_exact_mut(BLOCK_SIZE).enumerate() {
        block.fill((index % 255 + 1) as u8);
    }

    input
}

fn hot_indices() -> impl Iterator<Item = usize> {
    (0..LOGICAL_BLOCKS).step_by(HOT_STRIDE)
}

fn measure(mode: Mode, input: &[u8]) -> Sample {
    let mut blocks = vec![[0; BLOCK_SIZE]; DEVICE_BLOCKS];
    let mut entries = vec![AccessEntry::new(); LOGICAL_BLOCKS];

    let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
        .unwrap()
        .with_observer(AccessTracker::new(&mut entries));

    let id = fs.create(InodeKind::File).unwrap();

    assert_eq!(fs.write(id, 0, input).unwrap(), input.len());

    if matches!(mode, Mode::Raw) {
        for index in 0..LOGICAL_BLOCKS {
            assert!(fs.relocate_block(id, index, RelocationTarget::Raw).unwrap());
        }
    }

    let mut output = [0; BLOCK_SIZE];

    // Establish the same access history for every configuration.
    for _ in 0..TRAINING_ROUNDS {
        for index in hot_indices() {
            let offset = index * BLOCK_SIZE;

            assert_eq!(fs.read(id, offset as u64, &mut output).unwrap(), BLOCK_SIZE,);

            assert_eq!(&output, &input[offset..offset + BLOCK_SIZE]);
        }
    }

    let mut optimization = Duration::ZERO;
    let mut relocated = 0;

    if matches!(mode, Mode::Optimized) {
        let start = Instant::now();

        let report = fs
            .optimize_file(
                id,
                &ClassificationPolicy::default(),
                &OptimizationPolicy::default(),
            )
            .unwrap();

        optimization = start.elapsed();
        relocated = report.relocated();

        assert_eq!(report.examined(), LOGICAL_BLOCKS);
        assert_eq!(report.out_of_space(), 0);
        assert_eq!(relocated, hot_indices().count());
    }

    let inode = fs.inode(id).unwrap();
    let mut addresses = BTreeSet::new();
    let mut storage = Storage::default();

    for index in 0..LOGICAL_BLOCKS {
        let reference = inode.reference(index).unwrap();

        match reference.encoding() {
            Encoding::Raw => storage.raw += 1,
            Encoding::Rle => storage.compressed += 1,
            Encoding::Zero => unreachable!("workload contains no zero blocks"),
        }

        if let Some(address) = reference.address() {
            addresses.insert(address);
        }
    }

    storage.physical = addresses.len();

    assert_eq!(storage.raw + storage.compressed, LOGICAL_BLOCKS);

    // Measure subsequent reads of the hot working set.
    let start = Instant::now();

    for _ in 0..READ_ROUNDS {
        for index in hot_indices() {
            let offset = index * BLOCK_SIZE;

            let count = fs.read(id, offset as u64, black_box(&mut output)).unwrap();

            black_box(count);
            black_box(&output);
        }
    }

    let read = start.elapsed();

    // Verify the entire file outside the measured interval.
    let mut verified = vec![0; input.len()];

    assert_eq!(fs.read(id, 0, &mut verified).unwrap(), input.len(),);

    assert_eq!(verified, input);

    Sample {
        read,
        optimization,
        relocated,
        storage,
    }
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

fn benchmark(mode: Mode, input: &[u8]) -> Sample {
    let warmup = measure(mode, input);

    let mut reads = Vec::with_capacity(ITERATIONS);
    let mut optimizations = Vec::with_capacity(ITERATIONS);

    for _ in 0..ITERATIONS {
        let sample = measure(mode, input);

        assert_eq!(sample.storage, warmup.storage);
        assert_eq!(sample.relocated, warmup.relocated);

        reads.push(sample.read);
        optimizations.push(sample.optimization);
    }

    Sample {
        read: median(&mut reads),
        optimization: median(&mut optimizations),
        relocated: warmup.relocated,
        storage: warmup.storage,
    }
}

fn print_sample(mode: Mode, sample: &Sample) {
    let bytes = hot_indices().count() * BLOCK_SIZE * READ_ROUNDS;
    let throughput = bytes as f64 / MIB / sample.read.as_secs_f64();

    let physical_kib = sample.storage.physical * BLOCK_SIZE / 1024;

    let savings = 1.0 - sample.storage.physical as f64 / LOGICAL_BLOCKS as f64;

    println!(
        "{:<12} {:>6} {:>6} {:>10} {:>9.2}% {:>12.2} {:>12.2} {:>10}",
        mode.name(),
        sample.storage.raw,
        sample.storage.compressed,
        physical_kib,
        savings * 100.0,
        throughput,
        sample.optimization.as_secs_f64() * 1000.0,
        sample.relocated,
    );
}

fn main() {
    let input = generate();

    println!("Ito: Adaptive optimization");
    println!("Logical blocks: {LOGICAL_BLOCKS}");
    println!("Hot blocks: {}", hot_indices().count());
    println!("Device blocks: {DEVICE_BLOCKS}");
    println!("Training rounds: {TRAINING_ROUNDS}");
    println!("Read rounds: {READ_ROUNDS}");
    println!("Iterations: {ITERATIONS}");
    println!("Device: in-memory");
    println!("Statistic: median");
    println!();

    println!(
        "{:<12} {:>6} {:>6} {:>10} {:>10} {:>12} {:>12} {:>10}",
        "Mode", "Raw", "RLE", "Data KiB", "Savings", "Read MiB/s", "Optimize ms", "Relocated",
    );

    println!("{}", "-".repeat(90));

    let raw = benchmark(Mode::Raw, &input);
    let adaptive = benchmark(Mode::Adaptive, &input);
    let optimized = benchmark(Mode::Optimized, &input);

    print_sample(Mode::Raw, &raw);
    print_sample(Mode::Adaptive, &adaptive);
    print_sample(Mode::Optimized, &optimized);

    println!();

    let adaptive_seconds = adaptive.read.as_secs_f64();
    let optimized_seconds = optimized.read.as_secs_f64();

    println!(
        "Optimized read speedup: {:.2}x",
        adaptive_seconds / optimized_seconds,
    );

    let saved = adaptive_seconds - optimized_seconds;

    if saved > 0.0 {
        let reads = hot_indices().count() * READ_ROUNDS;
        let saved_per_read = saved / reads as f64;

        let break_even = optimized.optimization.as_secs_f64() / saved_per_read;

        println!(
            "Estimated break-even: {:.0} subsequent hot-block reads",
            break_even.ceil(),
        );
    } else {
        println!("Estimated break-even: unavailable (no read improvement)");
    }
}
