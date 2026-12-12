//! Weighted evaluation of alternative storage layouts.

use super::{CostEstimate, RelocationCost};

/// Relative importance of storage and execution costs.
///
/// Weights express policy preferences, not physical units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostWeights {
    pub storage: u32,
    pub access: u32,
    pub locality: u32,
    pub read: u32,
    pub write: u32,
    pub processing: u32,
}

impl Default for CostWeights {
    fn default() -> Self {
        Self {
            storage: 1,
            access: 1,
            locality: 1,
            read: 1,
            write: 1,
            processing: 1,
        }
    }
}

/// Evaluates storage layouts using weighted resource estimates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CostModel {
    weights: CostWeights,
}

impl CostModel {
    /// Creates a cost model with custom weights.
    pub const fn new(weights: CostWeights) -> Self {
        Self { weights }
    }

    /// Returns the configured cost weights.
    pub const fn weights(&self) -> &CostWeights {
        &self.weights
    }

    /// Evaluates the recurring cost of a storage layout.
    pub fn score(&self, estimate: CostEstimate) -> u128 {
        let storage = weighted(estimate.storage_bytes(), self.weights.storage);

        let access = weighted(estimate.access_work(), self.weights.access);

        let locality = weighted(estimate.locality_work(), self.weights.locality);

        storage.saturating_add(access).saturating_add(locality)
    }

    /// Evaluates the one-time cost of changing a storage layout.
    pub fn relocation_score(&self, estimate: RelocationCost) -> u128 {
        let read = weighted(estimate.bytes_read(), self.weights.read);

        let write = weighted(estimate.bytes_written(), self.weights.write);

        let processing = weighted(estimate.processing_work(), self.weights.processing);

        read.saturating_add(write).saturating_add(processing)
    }

    /// Returns the net benefit of adopting a candidate layout.
    ///
    /// Returns zero when the candidate provides no improvement
    /// after accounting for relocation costs.
    pub fn benefit(
        &self,
        current: CostEstimate,
        candidate: CostEstimate,
        relocation: RelocationCost,
    ) -> u128 {
        let current = self.score(current);

        let candidate = self
            .score(candidate)
            .saturating_add(self.relocation_score(relocation));

        current.saturating_sub(candidate)
    }

    /// Returns whether a candidate provides a positive net benefit.
    pub fn should_relocate(
        &self,
        current: CostEstimate,
        candidate: CostEstimate,
        relocation: RelocationCost,
    ) -> bool {
        self.benefit(current, candidate, relocation) > 0
    }
}

fn weighted(value: u64, weight: u32) -> u128 {
    u128::from(value) * u128::from(weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_storage_cost() {
        let model = CostModel::default();
        let estimate = CostEstimate::new(4096, 20, 10);

        assert_eq!(model.score(estimate), 4126);
    }

    #[test]
    fn applies_custom_weights() {
        let model = CostModel::new(CostWeights {
            storage: 2,
            access: 3,
            locality: 4,
            ..CostWeights::default()
        });

        let estimate = CostEstimate::new(100, 20, 10);

        assert_eq!(model.score(estimate), 300);
    }

    #[test]
    fn evaluates_relocation_cost() {
        let model = CostModel::new(CostWeights {
            read: 1,
            write: 2,
            processing: 3,
            ..CostWeights::default()
        });

        let relocation = RelocationCost::new(100, 200, 10);

        assert_eq!(model.relocation_score(relocation), 530);
    }

    #[test]
    fn prefers_smaller_cold_representation() {
        let model = CostModel::default();

        let raw = CostEstimate::new(4096, 10, 0);
        let compressed = CostEstimate::new(512, 40, 0);

        assert!(model.score(compressed) < model.score(raw));
    }

    #[test]
    fn prefers_cheaper_frequent_access() {
        let model = CostModel::default();

        let raw = CostEstimate::new(4096, 2000, 0);
        let compressed = CostEstimate::new(512, 8000, 0);

        assert!(model.score(raw) < model.score(compressed));
    }

    #[test]
    fn prefers_lower_locality_cost() {
        let model = CostModel::default();

        let scattered = CostEstimate::new(4096, 100, 500);
        let clustered = CostEstimate::new(4096, 100, 50);

        assert!(model.score(clustered) < model.score(scattered));
    }

    #[test]
    fn calculates_positive_net_benefit() {
        let model = CostModel::default();

        let current = CostEstimate::new(1000, 0, 0);
        let candidate = CostEstimate::new(400, 0, 0);
        let relocation = RelocationCost::new(100, 100, 0);

        assert_eq!(model.benefit(current, candidate, relocation), 400,);

        assert!(model.should_relocate(current, candidate, relocation,));
    }

    #[test]
    fn rejects_expensive_relocation() {
        let model = CostModel::default();

        let current = CostEstimate::new(1000, 0, 0);
        let candidate = CostEstimate::new(900, 0, 0);
        let relocation = RelocationCost::new(100, 100, 0);

        assert!(!model.should_relocate(current, candidate, relocation,));
    }

    #[test]
    fn rejects_equal_cost() {
        let model = CostModel::default();

        let current = CostEstimate::new(1000, 0, 0);
        let candidate = CostEstimate::new(800, 0, 0);
        let relocation = RelocationCost::new(100, 100, 0);

        assert_eq!(model.benefit(current, candidate, relocation), 0,);

        assert!(!model.should_relocate(current, candidate, relocation,));
    }

    #[test]
    fn supports_disabling_cost_components() {
        let model = CostModel::new(CostWeights {
            storage: 0,
            locality: 0,
            ..CostWeights::default()
        });

        let estimate = CostEstimate::new(4096, 20, 100);

        assert_eq!(model.score(estimate), 20);
    }

    #[test]
    fn supports_large_estimates() {
        let model = CostModel::new(CostWeights {
            storage: u32::MAX,
            access: u32::MAX,
            locality: u32::MAX,
            read: u32::MAX,
            write: u32::MAX,
            processing: u32::MAX,
        });

        let estimate = CostEstimate::new(u64::MAX, u64::MAX, u64::MAX);

        let relocation = RelocationCost::new(u64::MAX, u64::MAX, u64::MAX);

        let expected = u128::from(u64::MAX) * u128::from(u32::MAX) * 3;

        assert_eq!(model.score(estimate), expected);
        assert_eq!(model.relocation_score(relocation), expected);
    }
}
