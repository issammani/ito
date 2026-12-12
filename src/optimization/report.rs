//! Results of an adaptive storage optimization pass.

/// Summary of a completed file optimization pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OptimizationReport {
    examined: usize,
    unobserved: usize,
    unchanged: usize,
    relocated: usize,
    out_of_space: usize,
    estimated_benefit: u128,
}

impl OptimizationReport {
    /// Creates an empty optimization report.
    pub const fn new() -> Self {
        Self {
            examined: 0,
            unobserved: 0,
            unchanged: 0,
            relocated: 0,
            out_of_space: 0,
            estimated_benefit: 0,
        }
    }

    /// Returns the number of logical blocks examined.
    pub const fn examined(&self) -> usize {
        self.examined
    }

    /// Returns the number of blocks without access history.
    pub const fn unobserved(&self) -> usize {
        self.unobserved
    }

    /// Returns the number of blocks retained without changes.
    pub const fn unchanged(&self) -> usize {
        self.unchanged
    }

    /// Returns the number of successfully relocated blocks.
    pub const fn relocated(&self) -> usize {
        self.relocated
    }

    /// Returns the number of relocations skipped due to insufficient space.
    pub const fn out_of_space(&self) -> usize {
        self.out_of_space
    }

    /// Returns the total estimated benefit of completed relocations.
    pub const fn estimated_benefit(&self) -> u128 {
        self.estimated_benefit
    }

    pub(crate) fn record_unobserved(&mut self) {
        self.examined += 1;
        self.unobserved += 1;
    }

    pub(crate) fn record_unchanged(&mut self) {
        self.examined += 1;
        self.unchanged += 1;
    }

    pub(crate) fn record_relocated(&mut self, benefit: u128) {
        self.examined += 1;
        self.relocated += 1;
        self.estimated_benefit = self.estimated_benefit.saturating_add(benefit);
    }

    pub(crate) fn record_out_of_space(&mut self) {
        self.examined += 1;
        self.out_of_space += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_empty_report() {
        let report = OptimizationReport::new();

        assert_eq!(report, OptimizationReport::default());
        assert_eq!(report.examined(), 0);
        assert_eq!(report.estimated_benefit(), 0);
    }

    #[test]
    fn records_all_outcomes() {
        let mut report = OptimizationReport::new();

        report.record_unobserved();
        report.record_unchanged();
        report.record_relocated(100);
        report.record_out_of_space();
        report.record_relocated(200);

        assert_eq!(report.examined(), 5);
        assert_eq!(report.unobserved(), 1);
        assert_eq!(report.unchanged(), 1);
        assert_eq!(report.relocated(), 2);
        assert_eq!(report.out_of_space(), 1);
        assert_eq!(report.estimated_benefit(), 300);
    }

    #[test]
    fn estimated_benefit_saturates() {
        let mut report = OptimizationReport::new();

        report.record_relocated(u128::MAX);
        report.record_relocated(1);

        assert_eq!(report.estimated_benefit(), u128::MAX);
        assert_eq!(report.relocated(), 2);
    }
}
