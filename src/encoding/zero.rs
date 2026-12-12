//! Zero-filled block encoding.

use crate::block::Block;

use super::{BlockEncoding, Encoding, EncodingError};

/// Represents an entirely zero-filled block without a payload.
pub struct Zero;

impl BlockEncoding for Zero {
    const ENCODING: Encoding = Encoding::Zero;

    fn encode(block: &Block, _output: &mut [u8]) -> Result<usize, EncodingError> {
        if block.iter().any(|&byte| byte != 0) {
            return Err(EncodingError::UnsupportedData);
        }

        Ok(0)
    }

    fn decode(input: &[u8], block: &mut Block) -> Result<(), EncodingError> {
        if !input.is_empty() {
            return Err(EncodingError::InvalidData);
        }

        block.fill(0);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;

    #[test]
    fn identifies_encoding() {
        assert_eq!(Zero::ENCODING, Encoding::Zero);
    }

    #[test]
    fn encodes_without_payload() {
        let block = [0; BLOCK_SIZE];

        assert_eq!(Zero::encode(&block, &mut []), Ok(0));
    }

    #[test]
    fn round_trips_block() {
        let original = [0; BLOCK_SIZE];
        let mut decoded = [42; BLOCK_SIZE];

        let length = Zero::encode(&original, &mut []).unwrap();

        assert_eq!(length, 0);

        Zero::decode(&[], &mut decoded).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn preserves_output_buffer() {
        let block = [0; BLOCK_SIZE];
        let mut output = [42; BLOCK_SIZE];

        assert_eq!(Zero::encode(&block, &mut output), Ok(0));
        assert_eq!(output, [42; BLOCK_SIZE]);
    }

    #[test]
    fn rejects_nonzero_blocks() {
        let mut block = [0; BLOCK_SIZE];

        for index in [0, BLOCK_SIZE / 2, BLOCK_SIZE - 1] {
            block[index] = 1;

            assert_eq!(
                Zero::encode(&block, &mut []),
                Err(EncodingError::UnsupportedData)
            );

            block[index] = 0;
        }
    }

    #[test]
    fn rejects_nonempty_payload() {
        let mut block = [42; BLOCK_SIZE];

        assert_eq!(
            Zero::decode(&[0], &mut block),
            Err(EncodingError::InvalidData)
        );

        assert_eq!(block, [42; BLOCK_SIZE]);
    }
}
