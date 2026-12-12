//! Logical block encoding and decoding.

use core::fmt;

use crate::block::Block;

mod adaptive;
mod raw;
mod rle;
mod zero;

pub use adaptive::{Adaptive, Analysis, Representation};
pub use raw::Raw;
pub use rle::Rle;
pub use zero::Zero;

/// Identifies the physical representation of a logical block.
///
/// Encoding identifiers are stable and must not be reassigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Encoding {
    /// Unmodified block contents.
    Raw = 0,
    /// A block containing only zeros.
    Zero = 1,
    /// Run-length encoded block contents.
    Rle = 2,
}

impl Encoding {
    /// Decodes a stored encoding identifier.
    pub const fn from_id(id: u8) -> Option<Self> {
        match id {
            0 => Some(Self::Raw),
            1 => Some(Self::Zero),
            2 => Some(Self::Rle),
            _ => None,
        }
    }

    /// Returns the stable encoding identifier.
    pub const fn id(self) -> u8 {
        self as u8
    }
}

/// Error returned by a block encoding operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodingError {
    /// The output buffer cannot hold the encoded block.
    BufferTooSmall,
    /// The encoded representation is invalid.
    InvalidData,
    /// The encoding cannot represent the supplied block.
    UnsupportedData,
}

impl fmt::Display for EncodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferTooSmall => f.write_str("Encoding buffer is too small"),
            Self::InvalidData => f.write_str("Invalid encoded block"),
            Self::UnsupportedData => f.write_str("Unsupported block contents"),
        }
    }
}

impl core::error::Error for EncodingError {}

/// A lossless representation of a logical block.
///
/// Implementations must reconstruct the original block exactly.
pub trait BlockEncoding {
    /// Identifies this encoding.
    const ENCODING: Encoding;

    /// Encodes a logical block into the supplied buffer.
    ///
    /// Returns the number of encoded bytes written.
    fn encode(block: &Block, output: &mut [u8]) -> Result<usize, EncodingError>;

    /// Reconstructs a logical block from encoded bytes.
    ///
    /// The input must contain exactly one encoded representation.
    /// Successful decoding must initialize the entire output block.
    fn decode(input: &[u8], block: &mut Block) -> Result<(), EncodingError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_identifiers_are_stable() {
        assert_eq!(Encoding::Raw.id(), 0);
        assert_eq!(Encoding::Zero.id(), 1);
        assert_eq!(Encoding::Rle.id(), 2);
    }

    #[test]
    fn round_trips_encoding_identifiers() {
        for encoding in [Encoding::Raw, Encoding::Zero, Encoding::Rle] {
            assert_eq!(Encoding::from_id(encoding.id()), Some(encoding));
        }
    }

    #[test]
    fn rejects_unknown_encoding_identifiers() {
        for id in 3..=u8::MAX {
            assert_eq!(Encoding::from_id(id), None);
        }
    }
}
