# Changelog

## v0.4.0 — Mountable filesystem

Ito can now be mounted and used as a persistent filesystem
through FUSE on Linux.

### Added

- Full-block redo journal with checksums.
- Bounded transactional block device.
- Journaled filesystem formatting and opening.
- Transaction-aware access observation.
- Explicit recovery API.
- Fault-injection crash recovery tests.
- File resizing and truncation.
- File renaming and cross-directory file moves.
- Filesystem allocation statistics.
- Linux Docker development environment.
- FUSE filesystem adapter.
- Command-line interface for formatting, mounting and inspection.
- Mount-local inode identities independent of physical inode reuse.
- Automated mounted filesystem integration tests.
- Comparative benchmarks against ext4 and Btrfs.

### On-disk format

Introduced format version 4 for journaled filesystem images.

Existing version 3 images are not automatically migrated.

### Validation

- All 21 mounted filesystem integration checks passed.
- Persistence across unmounting and remounting verified.
- Physical allocation reclamation verified.
- Comparative benchmarks completed against ext4 and Btrfs.

### Known limitations

- Maximum file size of approximately 1.99 MiB.
- Bounded transaction capacity.
- Incomplete POSIX semantics.
- No exclusive disk image locking.
- No automatic access-driven optimization in mounted filesystems.

## v0.3.0 — Self-organizing storage

- Access frequency and recency tracking.
- Block temperature classification.
- Locality tracking.
- Cost-based optimization.
- Physical block relocation.
- Adaptive representation optimization.
- Benchmark regression tooling.

## v0.2.0 — Adaptive storage

- Zero-block elimination.
- Entropy estimation.
- Run-length encoding.
- Packed physical storage.
- Adaptive representation selection.
- Storage efficiency benchmarks.

## v0.1.0 — Filesystem foundation

- Block device abstraction.
- Memory and file-backed block devices.
- Superblock and block allocator.
- Inodes and file operations.
- Hierarchical directories.
- Path resolution.