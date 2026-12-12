//! Packed physical storage for encoded logical blocks.

use crate::block::BLOCK_SIZE;

mod allocation;
mod page;
mod storage;
mod table;

pub use allocation::{Allocation, PackedError};
pub use page::PackedPage;

/// Signature identifying a packed physical page.
const MAGIC: [u8; 4] = *b"ITOP";

/// Size of a packed page allocation unit.
pub const UNIT_SIZE: usize = 64;

/// Size of the packed page metadata.
pub const HEADER_SIZE: usize = 128;

/// Number of bytes available for encoded payloads.
pub const PAYLOAD_CAPACITY: usize = BLOCK_SIZE - HEADER_SIZE;

/// Number of allocation units within a packed page.
pub const UNIT_COUNT: usize = PAYLOAD_CAPACITY / UNIT_SIZE;
