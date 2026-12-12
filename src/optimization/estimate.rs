//! Resource estimates for logical block representations.

use crate::block::BLOCK_SIZE;
use crate::cost::{CostEstimate, RelocationCost};
use crate::encoding::Encoding;
use crate::packed::{PAYLOAD_CAPACITY, UNIT_SIZE};

const ZERO_ACCESS_WORK: u64 = 1;
const RAW_ACCESS_WORK: u64 = 2;
const RLE_ACCESS_WORK: u64 = 8;

/// Estimated resource consumption of a block representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepresentationEstimate {
    encoding: Encoding,
    storage_bytes: u64,
    access_work: u64,
}

impl RepresentationEstimate {
    /// Estimates a representation using its encoded payload size.
    ///
    /// Packed storage estimates account for allocation granularity
    /// but do not include shared page metadata or unused capacity.
    pub fn new(encoding: Encoding, size: usize) -> Self {
        match encoding {
            Encoding::Zero => Self {
                encoding,
                storage_bytes: 0,
                access_work: ZERO_ACCESS_WORK,
            },
            Encoding::Raw => Self {
                encoding,
                storage_bytes: BLOCK_SIZE as u64,
                access_work: RAW_ACCESS_WORK,
            },
            Encoding::Rle if size > 0 && size <= PAYLOAD_CAPACITY => Self {
                encoding,
                storage_bytes: (size.div_ceil(UNIT_SIZE) * UNIT_SIZE) as u64,
                access_work: RLE_ACCESS_WORK,
            },
            Encoding::Rle => Self::new(Encoding::Raw, BLOCK_SIZE),
        }
    }

    /// Returns the estimated encoding.
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Returns the estimated allocated storage footprint.
    pub const fn storage_bytes(&self) -> u64 {
        self.storage_bytes
    }

    /// Returns the estimated work per logical access.
    pub const fn access_work(&self) -> u64 {
        self.access_work
    }

    /// Estimates recurring costs over a future access horizon.
    pub const fn cost(&self, accesses: u64) -> CostEstimate {
        CostEstimate::new(
            self.storage_bytes,
            self.access_work.saturating_mul(accesses),
            0,
        )
    }

    /// Estimates the one-time cost of changing representations.
    ///
    /// Physical data transfers occur at block granularity,
    /// including accesses to packed pages.
    pub fn relocation_to(&self, target: Self) -> RelocationCost {
        if self.encoding == target.encoding {
            return RelocationCost::default();
        }

        let bytes_read = if self.encoding == Encoding::Zero {
            0
        } else {
            BLOCK_SIZE as u64
        };

        let bytes_written = if target.encoding == Encoding::Zero {
            0
        } else {
            BLOCK_SIZE as u64
        };

        RelocationCost::new(
            bytes_read,
            bytes_written,
            self.access_work.saturating_add(target.access_work),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_zero_representation() {
        let estimate = RepresentationEstimate::new(Encoding::Zero, 0);

        assert_eq!(estimate.encoding(), Encoding::Zero);
        assert_eq!(estimate.storage_bytes(), 0);
        assert_eq!(estimate.access_work(), ZERO_ACCESS_WORK);
    }

    #[test]
    fn estimates_raw_representation() {
        let estimate = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

        assert_eq!(estimate.storage_bytes(), BLOCK_SIZE as u64);
        assert_eq!(estimate.access_work(), RAW_ACCESS_WORK);
    }

    #[test]
    fn rounds_compressed_storage_to_allocation_units() {
        let estimate = RepresentationEstimate::new(Encoding::Rle, UNIT_SIZE + 2);

        assert_eq!(estimate.encoding(), Encoding::Rle);
        assert_eq!(estimate.storage_bytes(), (UNIT_SIZE * 2) as u64);
    }

    #[test]
    fn supports_maximum_packed_payload() {
        let estimate = RepresentationEstimate::new(Encoding::Rle, PAYLOAD_CAPACITY);

        assert_eq!(estimate.encoding(), Encoding::Rle);
        assert_eq!(estimate.storage_bytes(), PAYLOAD_CAPACITY as u64);
    }

    #[test]
    fn falls_back_to_raw_for_oversized_payload() {
        let estimate = RepresentationEstimate::new(Encoding::Rle, PAYLOAD_CAPACITY + 2);

        assert_eq!(estimate.encoding(), Encoding::Raw);
        assert_eq!(estimate.storage_bytes(), BLOCK_SIZE as u64);
    }

    #[test]
    fn falls_back_to_raw_for_empty_compressed_payload() {
        let estimate = RepresentationEstimate::new(Encoding::Rle, 0);

        assert_eq!(estimate.encoding(), Encoding::Raw);
    }

    #[test]
    fn estimates_future_access_cost() {
        let estimate = RepresentationEstimate::new(Encoding::Rle, 128);

        assert_eq!(
            estimate.cost(10),
            CostEstimate::new(128, RLE_ACCESS_WORK * 10, 0),
        );
    }

    #[test]
    fn access_cost_saturates() {
        let estimate = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

        assert_eq!(estimate.cost(u64::MAX).access_work(), u64::MAX,);
    }

    #[test]
    fn estimates_relocation_at_block_granularity() {
        let compressed = RepresentationEstimate::new(Encoding::Rle, 128);
        let raw = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

        let cost = compressed.relocation_to(raw);

        assert_eq!(cost.bytes_read(), BLOCK_SIZE as u64);
        assert_eq!(cost.bytes_written(), BLOCK_SIZE as u64);
        assert_eq!(cost.processing_work(), RLE_ACCESS_WORK + RAW_ACCESS_WORK);
    }

    #[test]
    fn zero_representation_requires_no_data_transfer() {
        let zero = RepresentationEstimate::new(Encoding::Zero, 0);
        let raw = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

        assert_eq!(zero.relocation_to(raw).bytes_read(), 0);
        assert_eq!(raw.relocation_to(zero).bytes_written(), 0);
    }

    #[test]
    fn unchanged_encoding_has_no_relocation_cost() {
        let raw = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

        assert_eq!(raw.relocation_to(raw), RelocationCost::default());
    }
}
