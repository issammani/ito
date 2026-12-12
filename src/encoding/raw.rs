//! Uncompressed block encoding.

use crate::block::{BLOCK_SIZE, Block};

use super::{BlockEncoding, Encoding, EncodingError};

/// Stores logical blocks without compression.
pub struct Raw;

impl BlockEncoding for Raw {
    const ENCODING: Encoding = Encoding::Raw;

    fn encode(block: &Block, output: &mut [u8]) -> Result<usize, EncodingError> {
        let destination = output
            .get_mut(..BLOCK_SIZE)
            .ok_or(EncodingError::BufferTooSmall)?;

        destination.copy_from_slice(block);

        Ok(BLOCK_SIZE)
    }

    fn decode(input: &[u8], block: &mut Block) -> Result<(), EncodingError> {
        if input.len() != BLOCK_SIZE {
            return Err(EncodingError::InvalidData);
        }

        block.copy_from_slice(input);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_encoding() {
        assert_eq!(Raw::ENCODING, Encoding::Raw);
    }

    #[test]
    fn round_trips_block() {
        let mut original = [0; BLOCK_SIZE];

        for (index, byte) in original.iter_mut().enumerate() {
            *byte = index as u8;
        }

        let mut encoded = [0; BLOCK_SIZE];
        let mut decoded = [0; BLOCK_SIZE];

        let length = Raw::encode(&original, &mut encoded).unwrap();

        assert_eq!(length, BLOCK_SIZE);

        Raw::decode(&encoded[..length], &mut decoded).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn supports_larger_output_buffer() {
        let block = [42; BLOCK_SIZE];
        let mut output = [0; BLOCK_SIZE + 8];

        assert_eq!(Raw::encode(&block, &mut output), Ok(BLOCK_SIZE));
        assert_eq!(&output[..BLOCK_SIZE], &block);
        assert_eq!(&output[BLOCK_SIZE..], &[0; 8]);
    }

    #[test]
    fn rejects_small_output_buffer() {
        let block = [42; BLOCK_SIZE];
        let mut output = [7; BLOCK_SIZE - 1];

        assert_eq!(
            Raw::encode(&block, &mut output),
            Err(EncodingError::BufferTooSmall)
        );

        assert_eq!(output, [7; BLOCK_SIZE - 1]);
    }

    #[test]
    fn rejects_truncated_input() {
        let input = [42; BLOCK_SIZE - 1];
        let mut block = [7; BLOCK_SIZE];

        assert_eq!(
            Raw::decode(&input, &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [7; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_oversized_input() {
        let input = [42; BLOCK_SIZE + 1];
        let mut block = [7; BLOCK_SIZE];

        assert_eq!(
            Raw::decode(&input, &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [7; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_empty_input() {
        let mut block = [7; BLOCK_SIZE];

        assert_eq!(
            Raw::decode(&[], &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [7; BLOCK_SIZE]);
    }
}
