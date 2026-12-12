//! Classification of logical blocks based on access history.

use crate::access::{AccessClock, AccessStats};

const DEFAULT_HOT_MIN_ACCESSES: u64 = 8;
const DEFAULT_MAX_IDLE_ACCESSES: u64 = 128;

/// Access temperature of a logical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Temperature {
    /// No access history is available.
    Unobserved,

    /// The block has been inactive for a long time.
    Cold,

    /// The block has been accessed recently.
    Warm,

    /// The block has been accessed frequently and recently.
    Hot,
}

/// Configurable policy for classifying logical block accesses.
///
/// Classification uses logical access time instead of wall-clock time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassificationPolicy {
    hot_min_accesses: u64,
    max_idle_accesses: u64,
}

impl ClassificationPolicy {
    /// Creates a classification policy with custom thresholds.
    ///
    /// A block is hot when its access count reaches the minimum
    /// and its age does not exceed the maximum idle threshold.
    pub const fn new(hot_min_accesses: u64, max_idle_accesses: u64) -> Self {
        Self {
            hot_min_accesses,
            max_idle_accesses,
        }
    }

    /// Returns the minimum access count required to be hot.
    pub const fn hot_min_accesses(&self) -> u64 {
        self.hot_min_accesses
    }

    /// Returns the maximum permitted idle age.
    pub const fn max_idle_accesses(&self) -> u64 {
        self.max_idle_accesses
    }

    /// Classifies a block using its available access history.
    pub fn classify(&self, stats: Option<&AccessStats>, clock: &AccessClock) -> Temperature {
        let Some(stats) = stats else {
            return Temperature::Unobserved;
        };

        let Some(age) = stats.age(clock) else {
            return Temperature::Unobserved;
        };

        if age > self.max_idle_accesses {
            Temperature::Cold
        } else if stats.accesses() >= self.hot_min_accesses {
            Temperature::Hot
        } else {
            Temperature::Warm
        }
    }
}

impl Default for ClassificationPolicy {
    fn default() -> Self {
        Self::new(DEFAULT_HOT_MIN_ACCESSES, DEFAULT_MAX_IDLE_ACCESSES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::AccessKind;

    #[test]
    fn uses_default_thresholds() {
        let policy = ClassificationPolicy::default();

        assert_eq!(policy.hot_min_accesses(), 8);
        assert_eq!(policy.max_idle_accesses(), 128);
    }

    #[test]
    fn supports_custom_thresholds() {
        let policy = ClassificationPolicy::new(4, 16);

        assert_eq!(policy.hot_min_accesses(), 4);
        assert_eq!(policy.max_idle_accesses(), 16);
    }

    #[test]
    fn classifies_missing_history_as_unobserved() {
        let policy = ClassificationPolicy::default();
        let clock = AccessClock::new();

        assert_eq!(policy.classify(None, &clock), Temperature::Unobserved,);
    }

    #[test]
    fn classifies_empty_history_as_unobserved() {
        let policy = ClassificationPolicy::default();
        let stats = AccessStats::new();
        let clock = AccessClock::new();

        assert_eq!(
            policy.classify(Some(&stats), &clock),
            Temperature::Unobserved,
        );
    }

    #[test]
    fn classifies_recent_access_as_warm() {
        let policy = ClassificationPolicy::new(4, 8);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Warm,);
    }

    #[test]
    fn becomes_hot_at_access_threshold() {
        let policy = ClassificationPolicy::new(4, 8);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        for _ in 0..3 {
            stats.record(AccessKind::Read, &mut clock);
        }

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Warm,);

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Hot,);
    }

    #[test]
    fn counts_reads_and_writes() {
        let policy = ClassificationPolicy::new(4, 8);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        for _ in 0..2 {
            stats.record(AccessKind::Read, &mut clock);
            stats.record(AccessKind::Write, &mut clock);
        }

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Hot,);
    }

    #[test]
    fn becomes_cold_after_idle_threshold() {
        let policy = ClassificationPolicy::new(1, 4);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);

        for _ in 0..4 {
            clock.advance();
        }

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Hot,);

        clock.advance();

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Cold,);
    }

    #[test]
    fn cold_block_becomes_hot_again() {
        let policy = ClassificationPolicy::new(2, 1);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Read, &mut clock);

        clock.advance();
        clock.advance();

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Cold,);

        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Hot,);
    }

    #[test]
    fn supports_zero_thresholds() {
        let policy = ClassificationPolicy::new(0, 0);
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        assert_eq!(
            policy.classify(Some(&stats), &clock),
            Temperature::Unobserved,
        );

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Hot,);

        clock.advance();

        assert_eq!(policy.classify(Some(&stats), &clock), Temperature::Cold,);
    }
}
