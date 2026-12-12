# ito (糸)

An adaptive, self-organizing filesystem written in Rust.

Ito explores two ideas:

- **Adaptive storage:** choosing how data is physically represented based on its contents.
- **Self-organizing storage:** adapting physical storage based on how data is accessed.

Instead of treating every block equally, Ito distinguishes between
logical data, physical representation and access behavior.

Ito is an experimental filesystem, not intended for production use.

## Features

- Dependency-free filesystem core.
- `no_std` support.
- No unsafe code in the filesystem core.
- Fixed 4 KiB logical blocks.
- Sparse files and zero-block elimination.
- Adaptive run-length encoding.
- Packed physical storage.
- Automatic fallback to raw storage.
- Access frequency and recency tracking.
- Block locality tracking.
- Cost-based representation selection.
- Explicit block relocation and file optimization.
- Persistent disk images.
- Write-ahead redo journaling.
- Transactional filesystem operations.
- Crash recovery.
- Hierarchical directories.
- Linux FUSE adapter.
- Command-line interface.
- Filesystem allocation statistics.

## Architecture

```mermaid
flowchart TD
    A[Applications] --> B[FUSE adapter]
    C[Rust applications] --> D[Filesystem API]
    B --> D

    D --> E[Directories and inodes]
    D --> F[Logical block mappings]
    D --> G[Access observation]

    F --> H[Adaptive storage]
    H --> I[Zero blocks]
    H --> J[Packed encoded blocks]
    H --> K[Raw blocks]

    G --> L[Access history]
    G --> M[Locality history]

    L --> N[Optimization policy]
    M --> N
    N --> O[Cost model]
    O --> P[Block relocation]
    P --> H

    E --> Q[Block allocator]
    J --> Q
    K --> Q

    Q --> R[Transaction device]
    R --> S[Redo journal]
    R --> T[Block device]

    T --> U[Memory]
    T --> V[Disk image]
```

The filesystem core is independent of the operating system.
The FUSE adapter exposes the core through a conventional mounted
filesystem interface.

Access observation and optimization are optional. The current FUSE
adapter uses adaptive storage but does not automatically optimize
files based on access history.

## Adaptive storage

Every logical block is 4096 bytes, but its physical representation
can vary.

| Representation | Description |
|---|---|
| Zero | No physical data allocation |
| Encoded | Run-length encoded data stored in packed pages |
| Raw | An uncompressed physical block |

Ito evaluates the contents of a block before choosing its
representation.

```mermaid
flowchart TD
    A[4096-byte logical block] --> B{All zero?}
    B -->|Yes| C[Zero reference]
    B -->|No| D[Evaluate RLE encoding]
    D --> E{Encoding reduces size?}
    E -->|Yes| F[Packed storage]
    E -->|No| G[Raw storage]
```

Logical block addresses remain independent of physical storage.
Multiple encoded blocks can occupy a single physical page.

Incompressible data is stored without compression, avoiding
unnecessary expansion.

## Self-organizing storage

The most compact representation is not necessarily the most
efficient representation to access.

Ito can observe:

- Read frequency.
- Write frequency.
- Access recency.
- Relationships between consecutively accessed blocks.

Access history can be used to classify blocks as cold, warm or hot.

An optimization policy evaluates alternative representations using
estimated storage costs, access costs and relocation costs.

```mermaid
flowchart LR
    A[Block access] --> B[Access history]
    B --> C[Temperature classification]
    C --> D[Representation estimates]
    D --> E[Cost comparison]
    E --> F{Beneficial relocation?}
    F -->|Yes| G[Relocate block]
    F -->|No| H[Keep representation]
```

For example, a frequently accessed encoded block may be relocated
to raw storage when the expected reduction in access cost outweighs
the additional storage consumption.

Optimization is explicit and policy-driven. Ito does not currently
run a background optimization service.

Access history is currently maintained in memory and is not
persisted across mounts.

## Persistence and journaling

Ito supports persistent block devices backed by disk images.

The journaled filesystem uses a bounded, full-block redo journal.
Transactions stage modified blocks before publishing a commit record.

```mermaid
sequenceDiagram
    participant F as Filesystem
    participant T as Transaction
    participant J as Journal
    participant D as Block device

    F->>T: Begin transaction
    F->>T: Stage modified blocks
    F->>T: Commit
    T->>J: Write descriptors and payloads
    T->>D: Flush
    T->>J: Publish commit record
    T->>D: Flush
    T->>D: Apply modified blocks
    T->>D: Flush
    T->>J: Clear commit record
    T->>D: Flush
```

If an interruption occurs after a transaction has been committed
to the journal, recovery can replay its modified blocks.

The journal includes checksums to detect accidental corruption.

The recovery model assumes atomic writes of the journal commit
record and reliable block-device flush semantics. These assumptions
are not guaranteed by every physical storage device.

Crash recovery tests simulate interrupted writes and flushes.
They do not currently model torn sectors, arbitrary hardware
corruption or partial persistence within a failed flush.

## Getting started

### Requirements

- Rust 1.89 or newer.
- Linux with FUSE support for mounted filesystem operations.
- Docker with Compose for the development sandbox.

The filesystem core can be built and tested independently of FUSE.

### Development sandbox

Build the sandbox:

```sh
docker compose -f docker/compose.yaml build
```

Start an interactive session:

```sh
./scripts/sandbox.sh
```

The sandbox provides Rust, FUSE, filesystem utilities and fio.

Loop device access is enabled for comparative filesystem benchmarks.
The container does not require privileged mode, but it does require
SYS_ADMIN and access to the relevant devices.

Only run the sandbox in a trusted development environment.

### Build the CLI

Inside the sandbox:

```sh
cargo build --release --manifest-path tools/fuse/Cargo.toml
```

Add the compiled binary to your PATH:

```sh
export PATH="${CARGO_TARGET_DIR:-$PWD/tools/fuse/target}/release:$PATH"
```

### Create a filesystem

Create a 64 MiB disk image:

```sh
ito format disk.img 64
```

Inspect its geometry:

```sh
ito info disk.img
```

Inspect its allocation statistics:

```sh
ito stats disk.img
```

### Mount a filesystem

```sh
mkdir -p mount
ito mount disk.img mount &
ITO_PID=$!
```

Wait for the mount to become available:

```sh
until mountpoint -q mount; do
    kill -0 "$ITO_PID" || exit 1
    sleep 0.1
done
```

Use it like a conventional filesystem:

```sh
echo "Hello, Ito!" > mount/hello.txt

mkdir mount/documents

mv mount/hello.txt mount/documents/hello.txt

cat mount/documents/hello.txt
```

Unmount it:

```sh
fusermount3 -u mount
wait "$ITO_PID"
```

The contents remain available when the image is mounted again.

Do not open the same disk image through multiple filesystem
instances simultaneously. Exclusive image locking is not yet
implemented.

In particular, run `ito info` and `ito stats` only when the image
is unmounted.

## Command-line interface

| Command | Description |
|---|---|
| `ito format <image> <size-mib>` | Create a journaled filesystem image |
| `ito info <image>` | Display filesystem geometry |
| `ito stats <image>` | Display allocation statistics |
| `ito mount <image> <mountpoint>` | Mount a filesystem |
| `ito help` | Display available commands |

## Testing

Run the core checks:

```sh
./scripts/check.sh
```

This includes formatting, Clippy, tests and a bare-metal
`no_std` compilation check.

Run the FUSE adapter tests:

```sh
cargo test --manifest-path tools/fuse/Cargo.toml
```

Run the mounted filesystem integration suite:

```sh
./scripts/sandbox.sh ./scripts/integration.sh
```

The integration suite covers 21 checks, including:

- File creation, reading and writing.
- Overwriting and appending.
- Truncation and sparse files.
- Random and compressible data.
- Nested directories.
- File renaming and moving.
- File and directory removal.
- Safe inode identity reuse.
- Persistence across mounts.
- Physical block reclamation.

The v0.4.0 integration run completed all 21 checks successfully.

## Benchmarks

Ito provides two complementary benchmark suites:

- Core benchmarks that isolate storage and optimization behavior.
- Mounted filesystem benchmarks that measure end-to-end behavior.

### Core benchmarks

```sh
cargo bench --features std
```

The core benchmarks use an in-memory block device to isolate
filesystem implementation costs from physical storage latency.

The benchmark runner also supports baseline comparisons and
regression detection:

```sh
./scripts/benchmark.sh
```

### Adaptive storage

The following measurements are from the v0.2.0 core benchmark
using 256 logical blocks (1 MiB).

| Workload | Physical data blocks | Storage savings |
|---|---:|---:|
| Zero | 0 | 100.00% |
| Repeated bytes | 5 | 98.05% |
| Runs | 18 | 92.97% |
| Mixed | 70 | 72.66% |
| Random | 256 | 0.00% |

These measurements count physical data blocks, excluding
filesystem metadata.

### Self-organizing storage

The v0.3.0 optimization benchmark evaluates three storage
strategies using a synthetic hot-block access pattern.

| Strategy | Read throughput | Physical data storage |
|---|---:|---:|
| Adaptive | 52.83 MiB/s | 12 KiB |
| Optimized | 58.84 MiB/s | 140 KiB |
| Raw | 103.94 MiB/s | 512 KiB |

Optimization took approximately 2.75 ms.

The optimized representation improved read throughput by
approximately 11.4% over the adaptive representation while
using approximately 72.7% less physical data storage than the
fully raw representation.

These results demonstrate the trade-off between storage
consumption and access performance.

### Mounted filesystem comparison

Run the comparative benchmark:

```sh
./scripts/sandbox.sh ./scripts/compare.sh
```

The v0.4.0 benchmark compares Ito against ext4 and Btrfs with
Zstandard compression enabled.

Environment:

| Parameter | Value |
|---|---|
| Architecture | AArch64 |
| Kernel | Linux 6.10.14-linuxkit |
| Environment | Docker Desktop |
| fio version | 3.33 |
| File size | 1 MiB |
| I/O size | 4 KiB |
| I/O engine | Synchronous |
| Queue depth | 1 |
| Workers | 1 |
| Runs | 5 |
| Write synchronization | fsync after each write |
| Ito image size | 64 MiB |
| ext4 image size | 64 MiB |
| Btrfs image size | 256 MiB |

#### I/O throughput

Median throughput across five runs, in MiB/s.

| Workload | Ito | ext4 | Btrfs |
|---|---:|---:|---:|
| Sequential read | 250.00 | 1000.00 | 500.00 |
| Sequential write | 1.76 | 4.48 | 1.17 |
| Random read | 12.50 | 71.43 | 50.00 |
| Random write | 1.81 | 4.00 | 2.72 |

#### I/O operations per second

| Workload | Ito | ext4 | Btrfs |
|---|---:|---:|---:|
| Sequential read | 64000 | 256000 | 128000 |
| Sequential write | 451 | 1147 | 300 |
| Random read | 3200 | 18285 | 12800 |
| Random write | 463 | 1024 | 695 |

#### Storage consumption

Incremental filesystem allocation for a 1 MiB logical file,
in KiB.

| Workload | Ito | ext4 | Btrfs |
|---|---:|---:|---:|
| Zero-filled | 8 | 1024 | 32 |
| Repeated bytes | 28 | 1024 | 32 |
| Random bytes | 1032 | 1024 | 1024 |
| Sparse | 8 | 0 | 0 |

Compared with ext4, Ito reported:

- 99.22% lower allocation for zero-filled files.
- 97.27% lower allocation for repeated bytes.
- 0.78% higher allocation for random bytes.

#### Small-file operations

Elapsed time for operations on 256 small files, in milliseconds.

| Operation | Ito | ext4 | Btrfs |
|---|---:|---:|---:|
| Create | 1520 | 46 | 44 |
| Read | 327 | 107 | 205 |
| Delete | 889 | 98 | 141 |

#### Interpretation

Ito demonstrates substantial storage savings on highly
compressible data while retaining a small incremental
allocation overhead for incompressible data.

Random access and metadata operations remain important
optimization opportunities.

These measurements are an initial development baseline,
not a definitive filesystem performance ranking.

Important qualifications:

- Ito runs in userspace through FUSE, while ext4 and Btrfs
  run in the Linux kernel.
- All measurements include virtualization overhead.
- Sequential reads are heavily influenced by caching and
  short measurement durations.
- Write synchronization is requested after each fio write,
  but internal journaling and durability mechanisms differ.
- Small-file measurements include shell and process overhead.
- Small-file workloads synchronize at batch boundaries,
  while Ito commits individual mutations.
- Storage accounting differs between filesystems.
- Incremental allocation does not include the full cost of
  reserved filesystem metadata and journal space.
- Reported allocation is not equivalent to physical SSD usage.
- The mounted Ito benchmark does not enable access-driven
  optimization.

## Project structure

| Path | Responsibility |
|---|---|
| `src/` | Filesystem core |
| `src/filesystem/` | High-level filesystem operations |
| `src/optimization/` | Representation optimization |
| `benches/` | Core performance benchmarks |
| `tests/` | Integration and crash recovery tests |
| `examples/` | Core API examples |
| `tools/benchmark/` | Benchmark runner |
| `tools/fuse/` | FUSE adapter and CLI |
| `scripts/` | Development and benchmark scripts |
| `docker/` | Linux development environment |

## Current limitations

Ito is an experimental filesystem.

- Maximum file size is 2,088,960 bytes (approximately 1.99 MiB).
- File block mappings are stored directly in inodes.
- Directory lookups use linear searches.
- Transactions have bounded staging capacity.
- Large mutations may exceed journal capacity.
- Packed pages are not automatically compacted.
- Access history is not persisted.
- Access-driven optimization is not integrated into the
  mounted filesystem.
- Physical placement does not yet adapt to observed locality.
- File permissions, ownership and timestamps are not fully
  persisted.
- Hard links and symbolic links are not supported.
- Removing open files is not supported.
- Rename-overwrite semantics are not supported.
- Moving directories between parents is not supported.
- Exclusive disk image locking is not implemented.
- Full POSIX compatibility is not provided.
- Migration between on-disk format versions is not supported.

Use disposable disk images and keep independent copies of
important data.

## Roadmap

### v0.1.0 — Filesystem foundation

- [x] Block device abstraction.
- [x] Memory-backed block device.
- [x] Superblock.
- [x] Block allocator.
- [x] Inodes.
- [x] File operations.
- [x] Persistent block device.
- [x] Directory operations.
- [x] Path resolution.

### v0.2.0 — Adaptive storage

- [x] Block encoding.
- [x] Entropy estimation.
- [x] Zero-block elimination.
- [x] Run-length encoding.
- [x] Packed physical pages.
- [x] Adaptive representation selection.
- [x] Storage benchmarks.

### v0.3.0 — Self-organizing storage

- [x] Access observation.
- [x] Access frequency and recency tracking.
- [x] Temperature classification.
- [x] Locality tracking.
- [x] Cost model.
- [x] Block relocation.
- [x] Representation optimization.
- [x] Optimization benchmarks.
- [x] Benchmark regression tooling.

### v0.4.0 — Mountable filesystem

- [x] Journal design.
- [x] Journal layout and checksums.
- [x] Redo journal.
- [x] Transactional block device.
- [x] Journaled filesystem format.
- [x] Transactional access observation.
- [x] Recovery API.
- [x] Crash recovery tests.
- [x] File resizing.
- [x] File renaming and moving.
- [x] Filesystem statistics.
- [x] Linux development sandbox.
- [x] FUSE adapter.
- [x] Command-line interface.
- [x] Safe FUSE inode identities.
- [x] Mounted filesystem integration tests.
- [x] Comparative filesystem benchmarks.

### v0.4.x — Consolidation

- [ ] Review module boundaries and public APIs.
- [ ] Remove unnecessary abstractions and duplication.
- [ ] Simplify filesystem validation.
- [ ] Review transaction boundaries.
- [ ] Introduce exclusive image locking.
- [ ] Profile read, write and metadata operations.
- [ ] Reduce redundant block-device operations.
- [ ] Improve benchmark reproducibility.
- [ ] Preserve correctness and no_std compatibility.

### v0.5.0 — Scalable file mappings

- [ ] Remove the current inode mapping size limitation.
- [ ] Support larger files.
- [ ] Introduce scalable block mapping structures.
- [ ] Improve large-file transaction handling.
- [ ] Benchmark large-file workloads.

### v0.6.0 — Locality-aware storage

- [ ] Locality-aware physical placement.
- [ ] Packed-page compaction.
- [ ] Fragmentation measurement.
- [ ] Improved relocation policies.
- [ ] Persistent access history.
- [ ] Integration of optimization into mounted filesystems.

## Philosophy

Storage efficiency and access efficiency are different objectives.

Ito explores how a filesystem can balance them by treating the
physical representation of data as a decision that can change
over time.

The goal is to investigate these trade-offs while keeping the
implementation small, understandable and measurable.

## License

MIT