//! Run-length block encoding.

use crate::block::{BLOCK_SIZE, Block};

use super::{BlockEncoding, Encoding, EncodingError};

/// Number of bytes used to represent a run.
const RUN_SIZE: usize = 2;

/// Maximum number of bytes represented by a run.
const MAX_RUN_LENGTH: usize = u8::MAX as usize + 1;

/// Compresses consecutive occurrences of identical bytes.
///
/// Each run is represented by its length minus one,
/// followed by the repeated byte value.
pub struct Rle;

impl Rle {
    /// Returns the number of bytes required to encode a block.
    pub fn encoded_size(block: &Block) -> usize {
        Self::runs(block).count() * RUN_SIZE
    }

    /// Iterates over the runs in a logical block.
    fn runs(block: &Block) -> impl Iterator<Item = (u8, u8)> + '_ {
        let mut offset = 0;

        core::iter::from_fn(move || {
            let &value = block.get(offset)?;
            let mut length = 1;

            while length < MAX_RUN_LENGTH && block.get(offset + length) == Some(&value) {
                length += 1;
            }

            offset += length;

            Some(((length - 1) as u8, value))
        })
    }

    /// Validates that an encoded payload represents one logical block.
    fn validate(input: &[u8]) -> Result<(), EncodingError> {
        if input.is_empty()
            || !input.len().is_multiple_of(RUN_SIZE)
            || input.len() > BLOCK_SIZE * RUN_SIZE
        {
            return Err(EncodingError::InvalidData);
        }

        let mut length = 0;

        for run in input.chunks_exact(RUN_SIZE) {
            length += usize::from(run[0]) + 1;

            if length > BLOCK_SIZE {
                return Err(EncodingError::InvalidData);
            }
        }

        if length != BLOCK_SIZE {
            return Err(EncodingError::InvalidData);
        }

        Ok(())
    }
}

impl BlockEncoding for Rle {
    const ENCODING: Encoding = Encoding::Rle;

    fn encode(block: &Block, output: &mut [u8]) -> Result<usize, EncodingError> {
        let size = Self::encoded_size(block);

        let destination = output
            .get_mut(..size)
            .ok_or(EncodingError::BufferTooSmall)?;

        for (run, (length, value)) in destination
            .chunks_exact_mut(RUN_SIZE)
            .zip(Self::runs(block))
        {
            run[0] = length;
            run[1] = value;
        }

        Ok(size)
    }

    fn decode(input: &[u8], block: &mut Block) -> Result<(), EncodingError> {
        Self::validate(input)?;

        let mut offset = 0;

        for run in input.chunks_exact(RUN_SIZE) {
            let length = usize::from(run[0]) + 1;
            let end = offset + length;

            block[offset..end].fill(run[1]);

            offset = end;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_encoding() {
        assert_eq!(Rle::ENCODING, Encoding::Rle);
    }

    #[test]
    fn compresses_constant_block() {
        let block = [42; BLOCK_SIZE];
        let mut output = [0; BLOCK_SIZE];

        let length = Rle::encode(&block, &mut output).unwrap();

        assert_eq!(length, 32);
        assert_eq!(Rle::encoded_size(&block), length);

        for run in output[..length].chunks_exact(RUN_SIZE) {
            assert_eq!(run, &[255, 42]);
        }
    }

    #[test]
    fn round_trips_constant_block() {
        let original = [42; BLOCK_SIZE];
        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let length = Rle::encode(&original, &mut encoded).unwrap();

        Rle::decode(&encoded[..length], &mut decoded).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn round_trips_multiple_values() {
        let mut original = [0; BLOCK_SIZE];

        original[..1024].fill(42);
        original[1024..2048].fill(17);
        original[2048..3072].fill(255);

        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let length = Rle::encode(&original, &mut encoded).unwrap();

        assert_eq!(length, 32);

        Rle::decode(&encoded[..length], &mut decoded).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn splits_runs_at_maximum_length() {
        let mut block = [0; BLOCK_SIZE];

        block[..MAX_RUN_LENGTH + 1].fill(42);

        let mut encoded = [0; BLOCK_SIZE];

        Rle::encode(&block, &mut encoded).unwrap();

        assert_eq!(&encoded[..4], &[255, 42, 0, 42]);
    }

    #[test]
    fn supports_single_byte_runs() {
        let mut block = [0; BLOCK_SIZE];

        block[0] = 42;
        block[1] = 17;

        let mut encoded = [0; BLOCK_SIZE];

        Rle::encode(&block, &mut encoded).unwrap();

        assert_eq!(&encoded[..4], &[0, 42, 0, 17]);
    }

    #[test]
    fn measures_worst_case_expansion() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = (index % 2) as u8;
        }

        assert_eq!(Rle::encoded_size(&block), BLOCK_SIZE * RUN_SIZE);
    }

    #[test]
    fn round_trips_incompressible_block() {
        let mut original = [0; BLOCK_SIZE];

        for (index, byte) in original.iter_mut().enumerate() {
            *byte = index as u8;
        }

        let mut encoded = [0; BLOCK_SIZE * RUN_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let length = Rle::encode(&original, &mut encoded).unwrap();

        assert_eq!(length, BLOCK_SIZE * RUN_SIZE);

        Rle::decode(&encoded[..length], &mut decoded).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn rejects_small_output_buffer() {
        let block = [42; BLOCK_SIZE];
        let mut output = [7; 31];

        assert_eq!(
            Rle::encode(&block, &mut output),
            Err(EncodingError::BufferTooSmall)
        );

        assert_eq!(output, [7; 31]);
    }

    #[test]
    fn preserves_unused_output_bytes() {
        let block = [42; BLOCK_SIZE];
        let mut output = [7; BLOCK_SIZE];

        let length = Rle::encode(&block, &mut output).unwrap();

        assert!(output[length..].iter().all(|&byte| byte == 7));
    }

    #[test]
    fn rejects_empty_payload() {
        let mut block = [42; BLOCK_SIZE];

        assert_eq!(
            Rle::decode(&[], &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_incomplete_run() {
        let mut block = [42; BLOCK_SIZE];

        assert_eq!(
            Rle::decode(&[255, 0, 255], &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_truncated_block() {
        let mut block = [42; BLOCK_SIZE];

        assert_eq!(
            Rle::decode(&[255, 0], &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_expansion_beyond_block_size() {
        let mut block = [42; BLOCK_SIZE];
        let input = [255; 34];

        assert_eq!(
            Rle::decode(&input, &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_oversized_payload() {
        let mut block = [42; BLOCK_SIZE];
        let input = [0; BLOCK_SIZE * RUN_SIZE + RUN_SIZE];

        assert_eq!(
            Rle::decode(&input, &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_trailing_runs() {
        let original = [0; BLOCK_SIZE];
        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [42; BLOCK_SIZE];

        let length = Rle::encode(&original, &mut encoded).unwrap();

        assert_eq!(
            Rle::decode(&encoded[..length + RUN_SIZE], &mut decoded),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(decoded, [42; BLOCK_SIZE]);
    }
}
