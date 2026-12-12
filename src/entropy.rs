//! Statistical analysis of logical blocks.

use crate::block::{BLOCK_SIZE, Block};

/// Number of possible byte values.
const SYMBOL_COUNT: usize = u8::MAX as usize + 1;

/// Number of fractional bits in an entropy value.
const FRACTION_BITS: u32 = 10;

/// Fixed-point scale used for entropy values.
pub const ENTROPY_SCALE: u32 = 1 << FRACTION_BITS;

/// Maximum byte entropy in fixed-point units.
pub const MAX_ENTROPY: u32 = u8::BITS * ENTROPY_SCALE;

/// Frequency distribution of bytes within a logical block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    counts: [u32; SYMBOL_COUNT],
}

impl Histogram {
    /// Computes the frequency distribution of a logical block.
    pub fn from_block(block: &Block) -> Self {
        let mut counts = [0; SYMBOL_COUNT];

        for &byte in block {
            counts[byte as usize] += 1;
        }

        Self { counts }
    }

    /// Returns the number of occurrences of a byte.
    pub fn count(&self, byte: u8) -> u32 {
        self.counts[byte as usize]
    }

    /// Returns the number of distinct byte values.
    pub fn distinct(&self) -> usize {
        self.counts.iter().filter(|&&count| count != 0).count()
    }

    /// Returns whether every byte in the block is zero.
    pub fn is_zero(&self) -> bool {
        self.count(0) == BLOCK_SIZE as u32
    }

    /// Estimates Shannon entropy in fixed-point bits per byte.
    ///
    /// Divide the result by `ENTROPY_SCALE` to obtain bits per byte.
    pub fn entropy(&self) -> u32 {
        let total = BLOCK_SIZE as u32;
        let log_total = log2_fixed(total);
        let mut weighted = 0u64;

        for &count in &self.counts {
            if count == 0 {
                continue;
            }

            weighted += u64::from(count) * u64::from(log2_fixed(count));
        }

        let average = (weighted / u64::from(total)) as u32;

        (log_total - average).min(MAX_ENTROPY)
    }
}

/// Computes the fixed-point binary logarithm of a positive integer.
///
/// The integer part is obtained from the most significant set bit.
/// Fractional bits are extracted through repeated squaring.
fn log2_fixed(value: u32) -> u32 {
    debug_assert!(value > 0);

    const NORMALIZATION_BITS: u32 = u32::BITS - 1;
    const ONE: u64 = 1 << NORMALIZATION_BITS;
    const TWO: u64 = ONE << 1;

    let integer = value.ilog2();
    let mut result = integer << FRACTION_BITS;

    // Normalize the value to the interval [1, 2).
    let mut normalized = u64::from(value) << (NORMALIZATION_BITS - integer);

    for bit in (0..FRACTION_BITS).rev() {
        normalized = (normalized * normalized) >> NORMALIZATION_BITS;

        if normalized >= TWO {
            normalized >>= 1;
            result |= 1 << bit;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_byte_frequencies() {
        let mut block = [0; BLOCK_SIZE];

        block[0] = 42;
        block[1] = 42;
        block[2] = 255;

        let histogram = Histogram::from_block(&block);

        assert_eq!(histogram.count(0), BLOCK_SIZE as u32 - 3);
        assert_eq!(histogram.count(42), 2);
        assert_eq!(histogram.count(255), 1);
        assert_eq!(histogram.count(1), 0);
    }

    #[test]
    fn counts_distinct_values() {
        let mut block = [0; BLOCK_SIZE];

        block[0] = 1;
        block[1] = 2;
        block[2] = 3;

        let histogram = Histogram::from_block(&block);

        assert_eq!(histogram.distinct(), 4);
    }

    #[test]
    fn detects_zero_block() {
        let block = [0; BLOCK_SIZE];
        let histogram = Histogram::from_block(&block);

        assert!(histogram.is_zero());
        assert_eq!(histogram.distinct(), 1);
        assert_eq!(histogram.entropy(), 0);
    }

    #[test]
    fn distinguishes_constant_nonzero_block() {
        let block = [42; BLOCK_SIZE];
        let histogram = Histogram::from_block(&block);

        assert!(!histogram.is_zero());
        assert_eq!(histogram.distinct(), 1);
        assert_eq!(histogram.entropy(), 0);
    }

    #[test]
    fn detects_single_nonzero_byte() {
        let mut block = [0; BLOCK_SIZE];

        block[BLOCK_SIZE - 1] = 1;

        let histogram = Histogram::from_block(&block);

        assert!(!histogram.is_zero());
        assert_eq!(histogram.distinct(), 2);
        assert!(histogram.entropy() > 0);
    }

    #[test]
    fn estimates_binary_entropy() {
        let mut block = [0; BLOCK_SIZE];

        block[BLOCK_SIZE / 2..].fill(1);

        let histogram = Histogram::from_block(&block);

        assert_eq!(histogram.entropy(), ENTROPY_SCALE);
    }

    #[test]
    fn estimates_four_symbol_entropy() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = (index % 4) as u8;
        }

        let histogram = Histogram::from_block(&block);

        assert_eq!(histogram.entropy(), 2 * ENTROPY_SCALE);
    }

    #[test]
    fn estimates_maximum_entropy() {
        let mut block = [0; BLOCK_SIZE];

        for (index, byte) in block.iter_mut().enumerate() {
            *byte = index as u8;
        }

        let histogram = Histogram::from_block(&block);

        assert_eq!(histogram.distinct(), SYMBOL_COUNT);
        assert_eq!(histogram.entropy(), MAX_ENTROPY);
    }

    #[test]
    fn estimates_uneven_distribution() {
        let mut block = [0; BLOCK_SIZE];

        block[..BLOCK_SIZE / 4].fill(1);

        let histogram = Histogram::from_block(&block);

        // H(0.75, 0.25) is approximately 0.811278 bits.
        let expected = 831;

        assert!(histogram.entropy().abs_diff(expected) <= 2);
    }

    #[test]
    fn entropy_is_independent_of_byte_order() {
        let mut alternating = [0; BLOCK_SIZE];
        let mut grouped = [0; BLOCK_SIZE];

        for (index, byte) in alternating.iter_mut().enumerate() {
            *byte = (index % 2) as u8;
        }

        grouped[BLOCK_SIZE / 2..].fill(1);

        let first = Histogram::from_block(&alternating);
        let second = Histogram::from_block(&grouped);

        assert_eq!(first, second);
        assert_eq!(first.entropy(), second.entropy());
    }

    #[test]
    fn logarithm_handles_powers_of_two() {
        for exponent in 0..u32::BITS {
            assert_eq!(log2_fixed(1 << exponent), exponent * ENTROPY_SCALE);
        }
    }

    #[test]
    fn logarithm_handles_fractional_values() {
        // log2(3) is approximately 1.584963.
        assert_eq!(log2_fixed(3), 1623);

        // log2(10) is approximately 3.321928.
        assert_eq!(log2_fixed(10), 3401);
    }

    #[test]
    fn logarithm_is_monotonic() {
        let mut previous = 0;

        for value in 1..=BLOCK_SIZE as u32 {
            let current = log2_fixed(value);

            assert!(current >= previous);

            previous = current;
        }
    }

    #[test]
    fn logarithm_handles_maximum_integer() {
        assert_eq!(log2_fixed(u32::MAX), u32::BITS * ENTROPY_SCALE - 1);
    }
}
