# ito

An adaptive, self-organizing filesystem written in Rust.

Ito explores two ideas:

- **Entropy-aware storage:** adapting the physical representation of data to its statistical properties.
- **Self-organizing storage:** adapting the representation and placement of data to observed access patterns.

The goal is to explore how a filesystem can improve its storage efficiency and access performance over time without application intervention.

## Principles

- Dependency-free core.
- `no_std` compatibility.
- No unsafe code.
- Simplicity before optimization.
- Measurable improvements.

## Architecture

Ito separates logical blocks from their physical representations. Applications read and write files without knowing how their contents are stored.

```mermaid
flowchart TD
    A[Filesystem API] --> B[Paths and directories]
    B --> C[Inodes]
    C --> D[Logical block mappings]
    D --> E[Adaptive encoding]
    E --> F[Zero]
    E --> G[Raw]
    E --> H[RLE]
    G --> I[Dedicated blocks]
    H --> J[Packed pages]
    I --> K[Physical allocator]
    J --> K
    K --> L[Block device]
    L --> M[Memory]
    L --> N[Disk image]

    A -.-> O[Access observer]
    O --> P[Access statistics]
    O --> Q[Locality tracking]
    P --> R[Temperature classification]
    R --> S[Cost model]
    D --> S
    S --> T[Optimization policy]
    T --> U[Block relocation]
    U --> D
    U --> K
```

## Adaptive storage

Ito uses fixed-size 4 KiB logical blocks. Each block is independently represented using one of three encodings:

| Encoding | Description |
|---|---|
| Zero | All-zero blocks require no physical data storage. |
| Raw | Incompressible blocks are stored directly. |
| RLE | Compressible blocks are encoded and stored in packed physical pages. |

Multiple compressed logical blocks belonging to the same file can share a physical page. Physical storage is reclaimed when representations are replaced or files are removed.

Ito also provides an entropy estimator for analyzing block contents. The current encoding selection is based on encoded size.

## Self-organizing storage

The most space-efficient representation is not necessarily the most efficient representation to access.

A frequently accessed compressed block may benefit from being stored uncompressed, while a rarely accessed block may benefit more from reduced storage consumption.

Ito observes logical block accesses and uses this information to evaluate alternative physical representations.

### Access tracking

Access tracking is optional and disabled by default.

When enabled, Ito records:

- Read and write counts.
- Access frequency and recency.
- Consecutive accesses between logical blocks.

Tracking uses bounded, caller-provided storage and does not require heap allocation.

Access history is currently maintained in memory and is not persisted across filesystem sessions.

### Temperature classification

Logical blocks are classified according to their observed access patterns.

| Temperature | Description |
|---|---|
| Unobserved | No recorded access history. |
| Cold | Not accessed recently. |
| Warm | Recently accessed but below the hot threshold. |
| Hot | Frequently and recently accessed. |

Classification thresholds are configurable.

Recency is measured using a logical access clock instead of wall-clock time.

### Cost model

Ito evaluates alternative representations using a weighted cost model that considers:

- Allocated storage capacity.
- Estimated future access work.
- Estimated relocation work.

A representation change is beneficial when its estimated recurring cost reduction exceeds the one-time cost of relocation.

The weights and expected future access counts are configurable. Current defaults are heuristic and have not yet been calibrated against real storage devices.

### Optimization

Optimization is explicitly triggered by the caller.

```mermaid
flowchart TD
    A[Observed access history] --> B[Classify logical block]
    B --> C[Estimate current representation]
    C --> D[Evaluate alternatives]
    D --> E{Positive net benefit?}
    E -->|No| F[Keep representation]
    E -->|Yes| G[Allocate new representation]
    G --> H[Update logical mapping]
    H --> I[Reclaim old representation]
```

Relocation preserves logical block identities, file contents, file sizes and recorded access history.

Blocks without access history are left unchanged. Candidates requiring unavailable storage are skipped.

Locality information is collected but is not yet used to guide physical placement. Optimization currently changes representations, not arbitrary physical addresses.

## Usage

```rust
use ito::block::BLOCK_SIZE;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;

let mut blocks = [[0; BLOCK_SIZE]; 32];
let mut fs = Filesystem::format(
    MemoryDevice::new(&mut blocks)
).unwrap();

let id = fs.create_path("/hello.txt", InodeKind::File).unwrap();

fs.write(id, 0, b"Hello from Ito!").unwrap();

let mut output = [0; 64];
let count = fs.read(id, 0, &mut output).unwrap();

assert_eq!(&output[..count], b"Hello from Ito!");
```

### Access-driven optimization

```rust
use ito::block::BLOCK_SIZE;
use ito::classification::ClassificationPolicy;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;
use ito::optimization::OptimizationPolicy;
use ito::tracking::{AccessEntry, AccessTracker};

let mut blocks = [[0; BLOCK_SIZE]; 32];
let mut entries = [AccessEntry::new(); 16];

let mut fs = Filesystem::format(
    MemoryDevice::new(&mut blocks)
)
.unwrap()
.with_observer(AccessTracker::new(&mut entries));

let id = fs.create_path("/data", InodeKind::File).unwrap();

fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

let mut output = [0; BLOCK_SIZE];

for _ in 0..8 {
    fs.read(id, 0, &mut output).unwrap();
}

let report = fs.optimize_file(
    id,
    &ClassificationPolicy::default(),
    &OptimizationPolicy::default(),
).unwrap();

assert_eq!(report.relocated(), 1);
```

### Examples

Basic filesystem operations:

```sh
cargo run --example basic
```

Inspect adaptive physical representations:

```sh
cargo run --example adaptive
```

Observe access patterns and optimize physical representations:

```sh
cargo run --example optimization
```

Create and reopen a persistent filesystem image:

```sh
cargo run --features std --example persistent -- ito.img
```

## Benchmarks

All measurements below use an in-memory block device on an Apple M4 Pro.

The v0.3.0 baseline was collected using Rust 1.89.0 on Darwin 25.6.0, with ten independent benchmark runs and two warm-up runs. Each independent run reports the median of ten internal iterations.

### Storage efficiency

Each workload contains 256 logical blocks, equivalent to 1 MiB of data.

| Workload | Physical size | Savings | Write MiB/s | Read MiB/s |
|---|---:|---:|---:|---:|
| Zero | 0 KiB | 100.00% | 909.25 | 23803.75 |
| Repeated | 20 KiB | 98.05% | 193.49 | 3568.14 |
| Runs | 72 KiB | 92.97% | 121.41 | 1856.59 |
| Mixed | 280 KiB | 72.66% | 390.96 | 3725.12 |
| Random | 1024 KiB | 0.00% | 906.71 | 6223.27 |

The mixed workload consists of equal proportions of zero-filled, repeated-byte, long-run and pseudorandom blocks.

Storage figures include packed page overhead but exclude inode and filesystem metadata. Throughput measures logical data processed in memory, not disk performance.

The zero-read workload exhibited higher measurement variance than the other workloads and should be interpreted with additional caution.

Run the storage benchmarks:

```sh
cargo bench --features std --bench storage
```

### Adaptive optimization

The optimization benchmark compares three configurations using identical compressible file contents:

| Configuration | Description |
|---|---|
| Raw | All logical blocks are stored uncompressed. |
| Adaptive | Representations are selected according to encoded size. |
| Optimized | Representations are adjusted according to observed access patterns. |

The workload contains 128 logical blocks, equivalent to 512 KiB of data. Every fourth logical block belongs to the hot working set.

Each configuration receives the same training accesses before subsequent hot-block reads are measured.

| Metric | Raw | Adaptive | Optimized |
|---|---:|---:|---:|
| Raw logical blocks | 128 | 0 | 32 |
| Compressed logical blocks | 0 | 128 | 96 |
| Physical data size | 512 KiB | 12 KiB | 140 KiB |
| Storage savings | 0.00% | 97.66% | 72.66% |
| Read throughput (MiB/s) | 103.94 | 52.83 | 58.84 |
| Optimization duration | — | — | 2.75 ms |
| Relocated blocks | — | — | 32 |

Access-driven optimization improves hot-block read throughput by approximately 11.4% compared with adaptive storage while retaining 72.66% storage savings compared with raw storage.

Using the median throughput and optimization duration, the estimated break-even point is approximately 365 subsequent hot-block reads.

The optimized configuration remains slower than fully raw storage. Reference validation, compression overhead and physical representation management are potential areas for further investigation.

These results demonstrate the feasibility of access-driven representation optimization, not optimal performance.

Measurements do not account for physical storage latency, operating system caching, device wear or durable metadata synchronization.

Run the optimization benchmarks:

```sh
cargo bench --features std --bench optimization
```

### Benchmark reliability

Ito includes a standalone, dependency-free Rust benchmark runner for collecting repeatable measurements and detecting performance regressions.

The runner:

- Executes benchmarks in independent processes.
- Excludes configurable warm-up runs.
- Reports median, minimum, maximum and standard deviation.
- Reports the coefficient of variation.
- Records Git commit, CPU, OS and compiler metadata.
- Saves machine-readable TSV results.
- Compares measurements against saved baselines.
- Adjusts regression thresholds according to observed variance.

Run all benchmarks:

```sh
./scripts/benchmark.sh --runs 10 --warmups 2
```

Save a new baseline:

```sh
./scripts/benchmark.sh \
    --runs 10 \
    --warmups 2 \
    --save baseline
```

Compare against the v0.3.0 baseline:

```sh
./scripts/benchmark.sh \
    --runs 10 \
    --warmups 2 \
    --baseline v0.3.0
```

Baseline comparisons require matching CPU, OS and compiler metadata.

The minimum regression threshold defaults to 5% and can be configured:

```sh
./scripts/benchmark.sh \
    --runs 10 \
    --baseline baseline \
    --threshold 2
```

The effective threshold is the greater of the configured minimum and three times the combined coefficient of variation of the baseline and current measurements.

This is a heuristic for detecting performance changes, not a formal statistical significance test. High-variance measurements may produce overly permissive thresholds.

| Exit code | Description |
|---|---|
| 0 | No regressions detected. |
| 1 | Regression detected. |
| 2 | Execution or configuration error. |

The v0.3.0 baseline was verified using a second independent set of ten runs. All 17 measured metrics remained within their calculated thresholds.

Historical results are available in [`benches/results/`](benches/results/).

These are synthetic workloads intended to establish reproducible baselines, not a comparison with existing filesystems.

## Roadmap

### v0.1.0 — Filesystem foundation

- [x] Block device abstraction
- [x] In-memory and file-backed devices
- [x] Persistent metadata
- [x] Block allocation and reclamation
- [x] Files and directories
- [x] Sparse files
- [x] Path resolution

### v0.2.0 — Adaptive storage

- [x] Block encoding abstraction
- [x] Entropy estimation
- [x] Lossless compression
- [x] Adaptive encoding selection
- [x] Compact physical block mappings
- [x] Packed physical storage
- [x] Storage efficiency benchmarks

### v0.3.0 — Self-organizing storage

- [x] Block access statistics
- [x] Bounded access tracking
- [x] Optional access observers
- [x] Hot and cold data classification
- [x] Locality tracking
- [x] Storage cost model
- [x] Block representation relocation
- [x] Adaptive optimization
- [x] Optimization benchmarks
- [x] Benchmark reliability and regression detection

### v0.4.0 — Filesystem integration

- [ ] Transactional metadata updates
- [ ] Crash recovery
- [ ] Fault injection testing
- [ ] FUSE adapter
- [ ] Command-line tools
- [ ] Comparative workload benchmarks

### Future work

- [ ] Locality-driven physical placement
- [ ] Packed-page compaction
- [ ] Persistent access history
- [ ] Reference validation optimization
- [ ] Cost model calibration
- [ ] Robust benchmark variance estimation

## Development

```sh
./scripts/check.sh
```

Check compatibility with a bare-metal target:

```sh
cargo check --target thumbv7em-none-eabihf
```

Check the standalone benchmark runner:

```sh
cargo fmt --manifest-path tools/benchmark/Cargo.toml -- --check

cargo clippy \
    --manifest-path tools/benchmark/Cargo.toml \
    --all-targets -- -D warnings

cargo test --manifest-path tools/benchmark/Cargo.toml
```

## Status

Experimental. Not suitable for storing important data.

Adaptive storage and access-driven representation optimization are implemented.

Optimization is currently explicit, uses heuristic cost estimates and does not provide transactional crash consistency.

Files are currently limited to approximately 2 MiB. Crash recovery, transactional metadata updates and compatibility between experimental on-disk format versions are not guaranteed.

## License

MIT.