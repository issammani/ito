# ito

An adaptive, self-organizing filesystem written in Rust.

Ito explores two ideas:

- **Entropy-aware storage:** adapting the physical representation of data to its statistical properties.
- **Self-organizing storage:** adapting the physical placement of data to observed access patterns.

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

### Examples

Basic filesystem operations:

```sh
cargo run --example basic
```

Inspect adaptive physical representations:

```sh
cargo run --example adaptive
```

Create and reopen a persistent filesystem image:

```sh
cargo run --features std --example persistent -- ito.img
```

## Benchmarks

Storage efficiency and throughput measured using an in-memory block device on an Apple M4 Pro.

Each workload contains 256 logical blocks, equivalent to 1 MiB of data. Throughput is the median of 10 iterations.

| Workload | Physical size | Savings | Write MiB/s | Read MiB/s |
|---|---:|---:|---:|---:|
| Zero | 0 KiB | 100.00% | 1374.38 | 36668.99 |
| Repeated | 20 KiB | 98.05% | 296.13 | 5384.80 |
| Runs | 72 KiB | 92.97% | 183.54 | 2796.87 |
| Mixed | 280 KiB | 72.66% | 600.56 | 5710.89 |
| Random | 1024 KiB | 0.00% | 1411.47 | 9396.99 |

The mixed workload consists of equal proportions of zero-filled, repeated-byte, long-run and pseudorandom blocks.

Storage figures include packed page overhead but exclude inode and filesystem metadata. Throughput measures logical data processed in memory, not disk performance.

These are synthetic workloads intended to establish a reproducible baseline, not a comparison with existing filesystems.

Run the benchmarks:

```sh
cargo bench --features std --bench storage
```

Historical benchmark results are available in `benches/results/`.

## Roadmap

### Filesystem foundation

- [x] Block device abstraction
- [x] In-memory and file-backed devices
- [x] Persistent metadata
- [x] Block allocation and reclamation
- [x] Files and directories
- [x] Sparse files
- [x] Path resolution

### Adaptive storage

- [x] Block encoding abstraction
- [x] Entropy estimation
- [x] Lossless compression
- [x] Adaptive encoding selection
- [x] Compact physical block mappings
- [x] Packed physical storage
- [x] Storage efficiency benchmarks

### Self-organizing storage

- [ ] Block access statistics
- [ ] Hot and cold data classification
- [ ] Co-access tracking
- [ ] Storage cost model
- [ ] Block relocation
- [ ] Adaptive optimization

### Filesystem integration

- [ ] Transactional metadata updates
- [ ] Crash recovery
- [ ] FUSE adapter
- [ ] Command-line tools
- [ ] Comparative workload benchmarks

## Development

```sh
./scripts/check.sh
```

Check compatibility with a bare-metal target:

```sh
cargo check --target thumbv7em-none-eabihf
```

## Status

Experimental. Not suitable for storing important data.

Adaptive storage is implemented. Self-organizing storage is under development.

Files are currently limited to approximately 2 MiB. Crash recovery, transactional metadata updates and compatibility between experimental on-disk format versions are not guaranteed.

## License

MIT.