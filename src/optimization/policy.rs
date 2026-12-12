//! Decisions about alternative block representations.

use crate::classification::Temperature;
use crate::cost::CostModel;
use crate::encoding::Encoding;

use super::RepresentationEstimate;

const DEFAULT_COLD_ACCESSES: u64 = 1;
const DEFAULT_WARM_ACCESSES: u64 = 64;
const DEFAULT_HOT_ACCESSES: u64 = 4096;

/// Decision produced by the optimization policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizationDecision {
    /// Preserve the existing representation.
    Keep,

    /// Adopt an alternative representation.
    Relocate { encoding: Encoding, benefit: u128 },
}

/// Policy for evaluating alternative block representations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptimizationPolicy {
    model: CostModel,
    cold_accesses: u64,
    warm_accesses: u64,
    hot_accesses: u64,
}

impl OptimizationPolicy {
    /// Creates a policy with configurable future access estimates.
    pub const fn new(
        model: CostModel,
        cold_accesses: u64,
        warm_accesses: u64,
        hot_accesses: u64,
    ) -> Self {
        Self {
            model,
            cold_accesses,
            warm_accesses,
            hot_accesses,
        }
    }

    /// Returns the underlying cost model.
    pub const fn model(&self) -> &CostModel {
        &self.model
    }

    /// Returns the expected future access count.
    ///
    /// Unobserved blocks are excluded from optimization.
    pub const fn expected_accesses(&self, temperature: Temperature) -> Option<u64> {
        match temperature {
            Temperature::Unobserved => None,
            Temperature::Cold => Some(self.cold_accesses),
            Temperature::Warm => Some(self.warm_accesses),
            Temperature::Hot => Some(self.hot_accesses),
        }
    }

    /// Evaluates an alternative representation.
    pub fn evaluate(
        &self,
        temperature: Temperature,
        current: RepresentationEstimate,
        candidate: RepresentationEstimate,
    ) -> OptimizationDecision {
        let Some(accesses) = self.expected_accesses(temperature) else {
            return OptimizationDecision::Keep;
        };

        if current.encoding() == candidate.encoding() {
            return OptimizationDecision::Keep;
        }

        let benefit = self.model.benefit(
            current.cost(accesses),
            candidate.cost(accesses),
            current.relocation_to(candidate),
        );

        if benefit == 0 {
            OptimizationDecision::Keep
        } else {
            OptimizationDecision::Relocate {
                encoding: candidate.encoding(),
                benefit,
            }
        }
    }
}

impl Default for OptimizationPolicy {
    fn default() -> Self {
        Self::new(
            CostModel::default(),
            DEFAULT_COLD_ACCESSES,
            DEFAULT_WARM_ACCESSES,
            DEFAULT_HOT_ACCESSES,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::cost::CostWeights;

    fn raw() -> RepresentationEstimate {
        RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE)
    }

    fn compressed() -> RepresentationEstimate {
        RepresentationEstimate::new(Encoding::Rle, 128)
    }

    #[test]
    fn provides_default_access_estimates() {
        let policy = OptimizationPolicy::default();

        assert_eq!(policy.expected_accesses(Temperature::Unobserved), None);
        assert_eq!(policy.expected_accesses(Temperature::Cold), Some(1));
        assert_eq!(policy.expected_accesses(Temperature::Warm), Some(64));
        assert_eq!(policy.expected_accesses(Temperature::Hot), Some(4096));
    }

    #[test]
    fn supports_custom_access_estimates() {
        let policy = OptimizationPolicy::new(CostModel::default(), 2, 16, 256);

        assert_eq!(policy.expected_accesses(Temperature::Cold), Some(2));
        assert_eq!(policy.expected_accesses(Temperature::Warm), Some(16));
        assert_eq!(policy.expected_accesses(Temperature::Hot), Some(256));
    }

    #[test]
    fn preserves_unobserved_blocks() {
        let policy = OptimizationPolicy::default();

        assert_eq!(
            policy.evaluate(Temperature::Unobserved, compressed(), raw()),
            OptimizationDecision::Keep,
        );
    }

    #[test]
    fn preserves_unchanged_representations() {
        let policy = OptimizationPolicy::default();

        assert_eq!(
            policy.evaluate(Temperature::Hot, raw(), raw()),
            OptimizationDecision::Keep,
        );
    }

    #[test]
    fn promotes_frequently_accessed_compressed_blocks() {
        let policy = OptimizationPolicy::default();

        assert_eq!(
            policy.evaluate(Temperature::Hot, compressed(), raw()),
            OptimizationDecision::Relocate {
                encoding: Encoding::Raw,
                benefit: 12406,
            },
        );
    }

    #[test]
    fn preserves_recent_infrequently_accessed_compressed_blocks() {
        let policy = OptimizationPolicy::default();

        assert_eq!(
            policy.evaluate(Temperature::Warm, compressed(), raw()),
            OptimizationDecision::Keep,
        );
    }

    #[test]
    fn rejects_relocation_when_cost_exceeds_savings() {
        let policy = OptimizationPolicy::default();

        assert_eq!(
            policy.evaluate(Temperature::Cold, raw(), compressed()),
            OptimizationDecision::Keep,
        );
    }

    #[test]
    fn compresses_cold_blocks_under_storage_pressure() {
        let model = CostModel::new(CostWeights {
            storage: 4,
            ..CostWeights::default()
        });

        let policy = OptimizationPolicy::new(model, 1, 64, 4096);

        assert!(matches!(
            policy.evaluate(Temperature::Cold, raw(), compressed()),
            OptimizationDecision::Relocate {
                encoding: Encoding::Rle,
                ..
            },
        ));
    }

    #[test]
    fn preserves_zero_blocks() {
        let policy = OptimizationPolicy::default();
        let zero = RepresentationEstimate::new(Encoding::Zero, 0);

        assert_eq!(
            policy.evaluate(Temperature::Hot, zero, raw()),
            OptimizationDecision::Keep,
        );
    }

    #[test]
    fn reclaims_raw_zero_blocks_under_storage_pressure() {
        let model = CostModel::new(CostWeights {
            storage: 4,
            ..CostWeights::default()
        });

        let policy = OptimizationPolicy::new(model, 1, 64, 4096);
        let zero = RepresentationEstimate::new(Encoding::Zero, 0);

        assert!(matches!(
            policy.evaluate(Temperature::Cold, raw(), zero),
            OptimizationDecision::Relocate {
                encoding: Encoding::Zero,
                ..
            },
        ));
    }
}
