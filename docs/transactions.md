# Transactions and crash recovery

## Motivation

Ito modifies multiple physical blocks during filesystem operations.

Creating a file, writing data, updating a directory or relocating a
physical representation may require changes to allocation metadata,
inodes and physical data blocks.

An interruption between these changes can leave the filesystem in an
inconsistent state.

Transactions provide a mechanism for applying related physical block
changes as a single recoverable operation.

## Goals

- Recover from interrupted filesystem operations.
- Preserve allocation and mapping consistency.
- Prevent partially committed transactions from becoming visible.
- Support idempotent recovery.
- Preserve the dependency-free and `no_std` core.
- Avoid unsafe code.
- Use bounded memory and storage.

## Non-goals

The initial transaction implementation does not provide:

- Concurrent transactions.
- Distributed transactions.
- Filesystem snapshots.
- Historical file versions.
- Protection against arbitrary device corruption.
- Protection against devices that violate durability guarantees.
- Atomicity across multiple independent filesystem operations.

## Failure model

The filesystem may be interrupted between any two block device
operations.

A block device operation may also return an error.

A successful write does not necessarily mean that its contents are
durable. Durability requires a successful flush.

The initial journal assumes that the physical block containing the
commit record can be written atomically.

Devices that cannot provide this guarantee require an additional
commit-record protection mechanism.

Journal checksums detect accidental corruption but do not provide
cryptographic authentication.

## Transaction model

Ito uses a physical redo journal.

A transaction contains the final contents of every physical block
modified by a recoverable operation.

Each journal entry contains:

- The destination physical block address.
- The complete replacement block contents.

Multiple modifications to the same physical block are combined into
one final replacement.

Both metadata and data blocks are journaled initially.

This simplifies recovery for packed pages, where multiple logical
blocks may share the same physical block.

## Architecture

```mermaid
flowchart TD
    A[Filesystem operation] --> B[Transaction]
    B --> C[Staged physical blocks]
    C --> D[Persistent journal]
    D --> E[Durable commit record]
    E --> F[Apply physical blocks]
    F --> G[Block device]
    G --> H[Clear journal]

    I[Filesystem open] --> J[Inspect journal]
    J --> K{Committed transaction?}
    K -->|Yes| F
    K -->|No| L[Ignore incomplete transaction]
```

## Staging

Filesystem operations execute against a transactional block device.

Reads first consult the staged block contents. If the requested block
has not been modified, the read is forwarded to the underlying device.

Writes update staged block contents without immediately modifying the
destination physical block.

This provides read-after-write consistency within a transaction.

The transaction layer does not interpret filesystem metadata,
allocation tables, inodes or block encodings.

It operates exclusively on physical block addresses and contents.

## Journal layout

A dedicated region of the filesystem image is reserved for the journal.

The region contains:

- A journal control block.
- Transaction entry descriptors.
- Transaction payload blocks.

The journal control block describes the current transaction state,
entry count and integrity information.

Entry descriptors identify destination physical blocks.

Payload blocks contain complete replacement block contents.

The exact binary layout and journal capacity are defined by the
persistent journal implementation.

Journal blocks cannot be allocated as ordinary filesystem blocks.

Transactions cannot target journal blocks.

## Transaction lifecycle

A transaction progresses through the following stages.

### 1. Prepare

Collect all modified physical blocks in bounded staging storage.

The destination blocks remain unchanged.

If staging capacity is exhausted, abort the transaction before
committing any changes.

### 2. Persist journal payload

Write the transaction descriptors and replacement block contents
to the reserved journal region.

Flush the block device.

At this point, the transaction payload is durable, but the transaction
is not committed.

### 3. Commit

Write a commit record describing the completed journal payload.

Flush the block device.

After a successful flush, the transaction is durable.

The journal must remain available until all destination blocks have
been successfully applied and flushed.

### 4. Apply

Copy each journal payload block to its destination physical block.

Flush the block device.

The operation is idempotent because replay writes complete block
contents rather than applying incremental changes.

### 5. Clear

Clear the journal commit record.

Flush the block device.

The journal can now be reused.

## Durability ordering

The following ordering must be preserved:

```text
write journal payload
flush
write commit record
flush
apply destination blocks
flush
clear commit record
flush
```

The commit record must not become durable before the journal payload.

The journal must not be cleared before all destination blocks are
durable.

An operation is acknowledged as successful only after the transaction
has completed its required durability steps.

## Recovery

Recovery runs when opening an existing filesystem image, before
ordinary filesystem metadata is interpreted.

The filesystem must first obtain and validate the immutable layout
information required to locate the journal.

Recovery inspects the journal control block.

### Empty journal

No transaction requires recovery.

Open the filesystem normally.

### Incomplete transaction

The journal contains no valid committed transaction.

Discard the incomplete transaction.

Destination blocks remain unchanged because applying destination
blocks is prohibited before the commit record becomes durable.

### Committed transaction

Validate the journal descriptors, payload checksums and destination
addresses.

Replay every replacement block.

Flush the block device.

Clear the journal and flush again.

### Invalid committed transaction

If a committed transaction cannot be validated, refuse to open the
filesystem.

Do not silently discard a committed transaction or attempt to guess
its intended contents.

## Recovery guarantees

| Interruption point | Recovery behavior |
|---|---|
| During staging | Previous state remains |
| During journal payload writes | Previous state remains |
| Before durable commit | Previous or committed state |
| After durable commit | Replay transaction |
| During destination writes | Replay transaction |
| After destination flush | Replay is harmless |
| During journal clearing | Replay or open normally |

These guarantees depend on the stated block device failure model.

Recovery may itself be interrupted.

Repeated recovery attempts must produce the same final state.

## Error handling

Before a commit record is written, a failed transaction can be
abandoned without changing destination blocks.

After a commit record write has been attempted, its durability may
be uncertain.

A write or flush error does not prove that the corresponding data
failed to reach persistent storage.

The filesystem must not begin another transaction when the outcome
of a previous commit is uncertain.

Instead, the filesystem enters a recovery-required state.

The journal is inspected and recovered before further modifications
are permitted.

## Allocation and reclamation

Allocation metadata participates in the same transaction as the
physical blocks and inode mappings that depend on it.

For block relocation, a transaction includes all affected blocks:

- Allocation metadata for the replacement representation.
- Replacement physical data.
- Updated inode mapping.
- Reclamation metadata for the previous representation.
- Modified packed pages, where applicable.

After recovery, the filesystem must not expose mappings to freed
blocks or permanently lose blocks allocated by an incomplete
transaction.

## Transaction boundaries

The initial implementation uses one active transaction at a time.

Operations that modify persistent state must execute within an
explicit transaction boundary.

These include:

- File and directory creation.
- File writes.
- File truncation.
- File and directory removal.
- Directory entry updates.
- Physical representation relocation.

Nested filesystem operations participate in the existing transaction
instead of creating independent transactions.

Large writes may require multiple bounded transactions.

The filesystem must document which operations are atomic and which
operations can complete partially.

Optimization may relocate multiple blocks using separate transactions.

Each completed relocation must preserve filesystem consistency.

## Bounded memory

The transaction layer uses caller-provided staging storage.

It does not require heap allocation.

Transaction capacity is limited by both the available staging storage
and the reserved journal capacity.

An operation that cannot fit within a transaction must either:

- Be rejected before persistent modifications begin.
- Be divided into independently recoverable operations.

The journal must never silently discard staged changes.

## Access observation

Access statistics are not persistent filesystem metadata.

Read observations may be recorded immediately.

Write observations should reflect successfully committed logical
modifications.

Aborted transactions must not be treated as successful writes.

Access history is not reconstructed during journal recovery.

## On-disk compatibility

Introducing a reserved journal region changes the filesystem layout.

The on-disk format version must be incremented when the persistent
journal is introduced.

Older filesystem images must be rejected unless an explicit
migration mechanism is implemented.

The initial implementation does not provide automatic migration.

## Testing

Transaction correctness is verified using an in-memory block device
and a fault-injecting block device.

Tests interrupt operations at individual write and flush boundaries.

After each simulated interruption, the filesystem is reopened and
recovered.

Tests verify:

- File contents and sizes.
- Directory entries.
- Allocation consistency.
- Physical block ownership.
- Packed-page consistency.
- Journal integrity.
- Recovery idempotence.
- Correct handling of exhausted transaction capacity.

The fault-injecting device distinguishes volatile writes from durable
writes so that flush ordering can be tested.

Testing must include interruptions during recovery itself.

## Trade-offs

Full-block journaling introduces write amplification.

A modified physical block is written to the journal and subsequently
written to its final destination.

This is an intentional initial trade-off in favor of a simple and
verifiable recovery model.

Future work may investigate:

- Metadata-only journaling.
- Copy-on-write transactions.
- Group commit.
- More efficient journal representations.
- Asynchronous checkpointing.
- Device-specific durability strategies.