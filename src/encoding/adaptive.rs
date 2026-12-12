//! Adaptive selection of logical block representations.

use crate::block::{BLOCK_SIZE, Block};
use crate::entropy::Histogram;

use super::{BlockEncoding, Encoding, EncodingError, Raw, Rle, Zero};

/// Describes the selected representation of a logical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Representation {
    encoding: Encoding,
    size: usize,
}

impl Representation {
    /// Returns the selected encoding.
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Returns the encoded payload size in bytes.
    pub const fn size(&self) -> usize {
        self.size
    }

    /// Returns the number of bytes saved by encoding.
    pub const fn saved_bytes(&self) -> usize {
        BLOCK_SIZE - self.size
    }
}

/// Statistical properties of a logical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Analysis {
    entropy: u32,
    distinct: usize,
    representation: Representation,
}

impl Analysis {
    /// Returns the fixed-point Shannon entropy.
    ///
    /// Divide by `crate::entropy::ENTROPY_SCALE`
    /// to obtain bits per byte.
    pub const fn entropy(&self) -> u32 {
        self.entropy
    }

    /// Returns the number of distinct byte values.
    pub const fn distinct(&self) -> usize {
        self.distinct
    }

    /// Returns the preferred block representation.
    pub const fn representation(&self) -> Representation {
        self.representation
    }
}

/// Selects the smallest supported representation of a logical block.
///
/// Raw encoding is preferred when compression provides no reduction
/// in payload size.
pub struct Adaptive;

impl Adaptive {
    /// Selects an encoding without producing an encoded payload.
    pub fn select(block: &Block) -> Representation {
        if block.iter().all(|&byte| byte == 0) {
            return Representation {
                encoding: Encoding::Zero,
                size: 0,
            };
        }

        let size = Rle::encoded_size(block);

        if size < BLOCK_SIZE {
            Representation {
                encoding: Encoding::Rle,
                size,
            }
        } else {
            Representation {
                encoding: Encoding::Raw,
                size: BLOCK_SIZE,
            }
        }
    }

    /// Analyzes the statistical properties and representation of a block.
    pub fn analyze(block: &Block) -> Analysis {
        let histogram = Histogram::from_block(block);

        Analysis {
            entropy: histogram.entropy(),
            distinct: histogram.distinct(),
            representation: Self::select(block),
        }
    }

    /// Encodes a block using its preferred representation.
    ///
    /// The returned representation describes the encoded payload.
    pub fn encode(block: &Block, output: &mut [u8]) -> Result<Representation, EncodingError> {
        let representation = Self::select(block);

        let size = match representation.encoding {
            Encoding::Raw => Raw::encode(block, output)?,
            Encoding::Zero => Zero::encode(block, output)?,
            Encoding::Rle => Rle::encode(block, output)?,
        };

        debug_assert_eq!(size, representation.size);

        Ok(representation)
    }

    /// Reconstructs a logical block from its encoded representation.
    pub fn decode(
        encoding: Encoding,
        input: &[u8],
        block: &mut Block,
    ) -> Result<(), EncodingError> {
        match encoding {
            Encoding::Raw => Raw::decode(input, block),
            Encoding::Zero => Zero::decode(input, block),
            Encoding::Rle => Rle::decode(input, block),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entropy::{ENTROPY_SCALE, MAX_ENTROPY};

    #[test]
    fn selects_zero_encoding() {
        let block = [0; BLOCK_SIZE];
        let representation = Adaptive::select(&block);

        assert_eq!(representation.encoding(), Encoding::Zero);
        assert_eq!(representation.size(), 0);
        assert_eq!(representation.saved_bytes(), BLOCK_SIZE);
    }

    #[test]
    fn selects_rle_for_constant_block() {
        let block = [42; BLOCK_SIZE];
        let representation = Adaptive::select(&block);

        assert_eq!(representation.encoding(), Encoding::Rle);
        assert_eq!(representation.size(), 32);
        assert_eq!(representation.saved_bytes(), BLOCK_SIZE - 32);
    }

    #[test]
    fn selects_raw_for_alternating_bytes() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = (index % 2) as u8;
        }

        let representation = Adaptive::select(&block);

        assert_eq!(representation.encoding(), Encoding::Raw);
        assert_eq!(representation.size(), BLOCK_SIZE);
        assert_eq!(representation.saved_bytes(), 0);
    }

    #[test]
    fn prefers_raw_when_sizes_are_equal() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = ((index / 2) % 2) as u8;
        }

        assert_eq!(Rle::encoded_size(&block), BLOCK_SIZE);
        assert_eq!(Adaptive::select(&block).encoding(), Encoding::Raw);
    }

    #[test]
    fn compresses_high_entropy_blocks_when_beneficial() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = (index / 16) as u8;
        }

        let analysis = Adaptive::analyze(&block);

        assert_eq!(analysis.entropy(), MAX_ENTROPY);
        assert_eq!(analysis.distinct(), 256);
        assert_eq!(analysis.representation().encoding(), Encoding::Rle);
        assert_eq!(analysis.representation().size(), 512);
    }

    #[test]
    fn distinguishes_blocks_with_equal_entropy() {
        let mut alternating = [0; BLOCK_SIZE];
        let mut grouped = [0; BLOCK_SIZE];

        for (index, byte) in alternating.iter_mut().enumerate() {
            *byte = (index % 2) as u8;
        }

        grouped[BLOCK_SIZE / 2..].fill(1);

        let first = Adaptive::analyze(&alternating);
        let second = Adaptive::analyze(&grouped);

        assert_eq!(first.entropy(), ENTROPY_SCALE);
        assert_eq!(first.entropy(), second.entropy());
        assert_eq!(first.distinct(), second.distinct());

        assert_eq!(first.representation().encoding(), Encoding::Raw);
        assert_eq!(second.representation().encoding(), Encoding::Rle);
    }

    #[test]
    fn round_trips_zero_block() {
        let original = [0; BLOCK_SIZE];
        let mut decoded = [42; BLOCK_SIZE];

        let representation = Adaptive::encode(&original, &mut []).unwrap();

        Adaptive::decode(representation.encoding(), &[], &mut decoded).unwrap();

        assert_eq!(representation.encoding(), Encoding::Zero);
        assert_eq!(decoded, original);
    }

    #[test]
    fn round_trips_compressed_block() {
        let original = [42; BLOCK_SIZE];
        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let representation = Adaptive::encode(&original, &mut encoded).unwrap();

        Adaptive::decode(
            representation.encoding(),
            &encoded[..representation.size()],
            &mut decoded,
        )
        .unwrap();

        assert_eq!(representation.encoding(), Encoding::Rle);
        assert_eq!(decoded, original);
    }

    #[test]
    fn round_trips_raw_block() {
        let mut original = [0; BLOCK_SIZE];

        for (index, byte) in original.iter_mut().enumerate() {
            *byte = index as u8;
        }

        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let representation = Adaptive::encode(&original, &mut encoded).unwrap();

        Adaptive::decode(
            representation.encoding(),
            &encoded[..representation.size()],
            &mut decoded,
        )
        .unwrap();

        assert_eq!(representation.encoding(), Encoding::Raw);
        assert_eq!(decoded, original);
    }

    #[test]
    fn never_expands_payload() {
        let mut block = [0; BLOCK_SIZE];

        for run_length in [1, 2, 4, 8, 16, 32, 64, 128, 256] {
            for (index, byte) in block.iter_mut().enumerate() {
                *byte = (index / run_length) as u8;
            }

            let representation = Adaptive::select(&block);

            assert!(representation.size() <= BLOCK_SIZE);
        }
    }

    #[test]
    fn rejects_small_output_buffer() {
        let block = [42; BLOCK_SIZE];
        let mut output = [7; 31];

        assert_eq!(
            Adaptive::encode(&block, &mut output),
            Err(EncodingError::BufferTooSmall)
        );

        assert_eq!(output, [7; 31]);
    }

    #[test]
    fn rejects_invalid_encoded_payloads() {
        let mut block = [42; BLOCK_SIZE];

        for (encoding, input) in [
            (Encoding::Raw, &[0][..]),
            (Encoding::Zero, &[0][..]),
            (Encoding::Rle, &[0][..]),
        ] {
            assert_eq!(
                Adaptive::decode(encoding, input, &mut block),
                Err(EncodingError::InvalidData)
            );

            assert_eq!(block, [42; BLOCK_SIZE]);
        }
    }
}
