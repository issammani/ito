//! Packed allocation descriptors and errors.

use core::fmt;

use super::UNIT_SIZE;

/// Error returned by a packed storage operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedError {
    /// The packed page contains invalid metadata.
    InvalidPage,
    /// The supplied payload has an invalid size.
    InvalidSize,
    /// No sufficiently large contiguous region is available.
    OutOfSpace,
    /// The supplied reference does not identify an allocation.
    InvalidReference,
}

impl fmt::Display for PackedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPage => f.write_str("Invalid packed page"),
            Self::InvalidSize => f.write_str("Invalid payload size"),
            Self::OutOfSpace => f.write_str("Packed page is full"),
            Self::InvalidReference => f.write_str("Invalid packed allocation reference"),
        }
    }
}

impl core::error::Error for PackedError {}

/// Identifies an allocated payload within a packed page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub(super) offset: u16,
    pub(super) length: u16,
}

impl Allocation {
    /// Returns the payload offset within the physical block.
    pub const fn offset(&self) -> u16 {
        self.offset
    }

    /// Returns the exact payload length.
    pub const fn length(&self) -> u16 {
        self.length
    }

    /// Returns the number of bytes occupied by the allocation.
    pub const fn allocated_size(&self) -> usize {
        (self.length as usize).div_ceil(UNIT_SIZE) * UNIT_SIZE
    }
}
