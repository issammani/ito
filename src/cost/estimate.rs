//! Estimated storage and relocation costs.

/// Estimated resource consumption of a storage layout.
///
/// Estimates must cover the same workload and observation
/// horizon when comparing alternative layouts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CostEstimate {
    storage_bytes: u64,
    access_work: u64,
    locality_work: u64,
}

impl CostEstimate {
    /// Creates a storage cost estimate.
    pub const fn new(storage_bytes: u64, access_work: u64, locality_work: u64) -> Self {
        Self {
            storage_bytes,
            access_work,
            locality_work,
        }
    }

    /// Returns the estimated physical storage footprint.
    pub const fn storage_bytes(&self) -> u64 {
        self.storage_bytes
    }

    /// Returns the estimated access work.
    pub const fn access_work(&self) -> u64 {
        self.access_work
    }

    /// Returns the estimated locality-related work.
    pub const fn locality_work(&self) -> u64 {
        self.locality_work
    }

    /// Combines independent cost estimates.
    pub const fn combine(&self, other: Self) -> Self {
        Self {
            storage_bytes: self.storage_bytes.saturating_add(other.storage_bytes),
            access_work: self.access_work.saturating_add(other.access_work),
            locality_work: self.locality_work.saturating_add(other.locality_work),
        }
    }
}

/// Estimated one-time work required to change a storage layout.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RelocationCost {
    bytes_read: u64,
    bytes_written: u64,
    processing_work: u64,
}

impl RelocationCost {
    /// Creates a relocation cost estimate.
    pub const fn new(bytes_read: u64, bytes_written: u64, processing_work: u64) -> Self {
        Self {
            bytes_read,
            bytes_written,
            processing_work,
        }
    }

    /// Returns the number of bytes read during relocation.
    pub const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    /// Returns the number of bytes written during relocation.
    pub const fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Returns the estimated processing work.
    pub const fn processing_work(&self) -> u64 {
        self.processing_work
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_storage_estimate() {
        let estimate = CostEstimate::new(4096, 20, 10);

        assert_eq!(estimate.storage_bytes(), 4096);
        assert_eq!(estimate.access_work(), 20);
        assert_eq!(estimate.locality_work(), 10);
    }

    #[test]
    fn defaults_to_zero_storage_cost() {
        assert_eq!(CostEstimate::default(), CostEstimate::new(0, 0, 0),);
    }

    #[test]
    fn combines_storage_estimates() {
        let first = CostEstimate::new(4096, 20, 10);
        let second = CostEstimate::new(512, 40, 5);

        assert_eq!(first.combine(second), CostEstimate::new(4608, 60, 15),);
    }

    #[test]
    fn combined_estimate_saturates() {
        let first = CostEstimate::new(u64::MAX, u64::MAX, u64::MAX);

        let second = CostEstimate::new(1, 1, 1);

        assert_eq!(first.combine(second), first);
    }

    #[test]
    fn creates_relocation_estimate() {
        let estimate = RelocationCost::new(512, 4096, 20);

        assert_eq!(estimate.bytes_read(), 512);
        assert_eq!(estimate.bytes_written(), 4096);
        assert_eq!(estimate.processing_work(), 20);
    }

    #[test]
    fn defaults_to_zero_relocation_cost() {
        assert_eq!(RelocationCost::default(), RelocationCost::new(0, 0, 0),);
    }
}
