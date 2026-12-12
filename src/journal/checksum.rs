//! CRC32C checksums for journal integrity.

/// Reflected Castagnoli polynomial.
const POLYNOMIAL: u32 = 0x82F6_3B78;

const TABLE_SIZE: usize = 256;

const TABLE: [u32; TABLE_SIZE] = generate_table();

/// Generates the CRC32C lookup table at compile time.
const fn generate_table() -> [u32; TABLE_SIZE] {
    let mut table = [0; TABLE_SIZE];
    let mut index = 0;

    while index < TABLE_SIZE {
        let mut value = index as u32;
        let mut bit = 0;

        while bit < u8::BITS {
            value = if value & 1 != 0 {
                (value >> 1) ^ POLYNOMIAL
            } else {
                value >> 1
            };

            bit += 1;
        }

        table[index] = value;
        index += 1;
    }

    table
}

/// Computes a CRC32C checksum.
///
/// Used to detect accidental corruption in journal metadata
/// and payload blocks. This is not a cryptographic checksum.
pub fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;

    for &byte in bytes {
        let index = ((crc as u8) ^ byte) as usize;
        crc = (crc >> 8) ^ TABLE[index];
    }

    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;

    #[test]
    fn empty_input() {
        assert_eq!(checksum(b""), 0);
    }

    #[test]
    fn standard_check_value() {
        assert_eq!(checksum(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn zero_block() {
        let block = [0; BLOCK_SIZE];

        assert_eq!(checksum(&block), 0x98F9_4189);
    }

    #[test]
    fn deterministic_checksum() {
        let block = [42; BLOCK_SIZE];

        assert_eq!(checksum(&block), checksum(&block));
    }

    #[test]
    fn detects_modified_byte() {
        let original = [42; BLOCK_SIZE];
        let mut modified = original;

        modified[BLOCK_SIZE / 2] ^= 1;

        assert_ne!(checksum(&original), checksum(&modified));
    }

    #[test]
    fn detects_modified_block_boundary() {
        let original = [0; BLOCK_SIZE];
        let mut modified = original;

        modified[BLOCK_SIZE - 1] = 1;

        assert_ne!(checksum(&original), checksum(&modified));
    }

    #[test]
    fn detects_different_lengths() {
        assert_ne!(checksum(b"ito"), checksum(b"ito\0"));
    }

    #[test]
    fn detects_reordered_bytes() {
        assert_ne!(checksum(b"ito"), checksum(b"oti"));
    }
}
