//! Read-only access history for storage optimization.

use crate::classification::{ClassificationPolicy, Temperature};
use crate::observer::{CombinedObserver, NoTracking};
use crate::tracking::{AccessTracker, BlockKey};

/// Provides logical block temperature information.
pub trait AccessHistory {
    /// Classifies a logical block using its recorded access history.
    fn temperature(&self, key: BlockKey, policy: &ClassificationPolicy) -> Temperature;
}

impl AccessHistory for NoTracking {
    fn temperature(&self, _key: BlockKey, _policy: &ClassificationPolicy) -> Temperature {
        Temperature::Unobserved
    }
}

impl AccessHistory for AccessTracker<'_> {
    fn temperature(&self, key: BlockKey, policy: &ClassificationPolicy) -> Temperature {
        policy.classify(self.get(key), self.clock())
    }
}

impl<A: AccessHistory, B> AccessHistory for CombinedObserver<A, B> {
    fn temperature(&self, key: BlockKey, policy: &ClassificationPolicy) -> Temperature {
        self.first().temperature(key, policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::AccessKind;
    use crate::locality::{LocalityEntry, LocalityTracker};
    use crate::tracking::AccessEntry;

    const KEY: BlockKey = BlockKey::new(3, 0);

    #[test]
    fn disabled_tracking_provides_no_history() {
        let policy = ClassificationPolicy::default();

        assert_eq!(
            NoTracking.temperature(KEY, &policy),
            Temperature::Unobserved,
        );
    }

    #[test]
    fn missing_history_is_unobserved() {
        let mut entries = [AccessEntry::new(); 4];
        let tracker = AccessTracker::new(&mut entries);
        let policy = ClassificationPolicy::default();

        assert_eq!(tracker.temperature(KEY, &policy), Temperature::Unobserved,);
    }

    #[test]
    fn classifies_recorded_accesses() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let policy = ClassificationPolicy::default();

        tracker.record(KEY, AccessKind::Read);

        assert_eq!(tracker.temperature(KEY, &policy), Temperature::Warm,);

        for _ in 0..7 {
            tracker.record(KEY, AccessKind::Read);
        }

        assert_eq!(tracker.temperature(KEY, &policy), Temperature::Hot,);
    }

    #[test]
    fn combined_observer_exposes_access_history() {
        let mut access_entries = [AccessEntry::new(); 4];
        let mut locality_entries = [LocalityEntry::new(); 4];

        let mut observer = CombinedObserver::new(
            AccessTracker::new(&mut access_entries),
            LocalityTracker::new(&mut locality_entries),
        );

        observer.first_mut().record(KEY, AccessKind::Read);

        assert_eq!(
            observer.temperature(KEY, &ClassificationPolicy::default()),
            Temperature::Warm,
        );
    }
}
