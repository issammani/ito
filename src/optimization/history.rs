//! Access history used by storage optimization.

use crate::classification::{ClassificationPolicy, Temperature};
use crate::observer::{AccessObserver, CombinedObserver, NoTracking, TransactionObserver};
use crate::tracking::{AccessTracker, BlockKey};

/// Provides access history for storage optimization decisions.
pub trait AccessHistory {
    /// Returns the temperature of a logical block.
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

impl<T: AccessHistory + AccessObserver> AccessHistory for TransactionObserver<'_, T> {
    fn temperature(&self, key: BlockKey, policy: &ClassificationPolicy) -> Temperature {
        self.inner().temperature(key, policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::AccessKind;
    use crate::tracking::AccessEntry;

    #[test]
    fn disabled_tracking_is_unobserved() {
        let policy = ClassificationPolicy::default();
        let key = BlockKey::new(3, 0);

        assert_eq!(
            NoTracking.temperature(key, &policy),
            Temperature::Unobserved
        );
    }

    #[test]
    fn missing_history_is_unobserved() {
        let mut entries = [AccessEntry::new(); 4];
        let tracker = AccessTracker::new(&mut entries);
        let policy = ClassificationPolicy::default();

        assert_eq!(
            tracker.temperature(BlockKey::new(3, 0), &policy),
            Temperature::Unobserved
        );
    }

    #[test]
    fn tracker_provides_temperature() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let policy = ClassificationPolicy::default();
        let key = BlockKey::new(3, 0);

        for _ in 0..8 {
            tracker.record(key, AccessKind::Read);
        }

        assert_eq!(tracker.temperature(key, &policy), Temperature::Hot);
    }

    #[test]
    fn combined_observer_delegates_to_first() {
        let mut entries = [AccessEntry::new(); 4];
        let tracker = AccessTracker::new(&mut entries);
        let policy = ClassificationPolicy::default();
        let key = BlockKey::new(3, 0);

        let mut observer = CombinedObserver::new(tracker, NoTracking);

        for _ in 0..8 {
            observer.record(key, AccessKind::Read);
        }

        assert_eq!(observer.temperature(key, &policy), Temperature::Hot);
    }

    #[test]
    fn transactional_history_excludes_pending_observations() {
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 8];
        let policy = ClassificationPolicy::default();
        let key = BlockKey::new(3, 0);

        let mut observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        observer.begin_transaction();

        for _ in 0..8 {
            observer.record(key, AccessKind::Read);
        }

        assert_eq!(observer.temperature(key, &policy), Temperature::Unobserved);

        observer.commit_transaction();

        assert_eq!(observer.temperature(key, &policy), Temperature::Hot);
    }

    #[test]
    fn aborted_observations_do_not_change_temperature() {
        let mut entries = [AccessEntry::new(); 4];
        let mut observations = [None; 8];
        let policy = ClassificationPolicy::default();
        let key = BlockKey::new(3, 0);

        let mut observer =
            TransactionObserver::new(AccessTracker::new(&mut entries), &mut observations);

        observer.record(key, AccessKind::Read);

        let original = observer.temperature(key, &policy);

        observer.begin_transaction();

        for _ in 0..8 {
            observer.record(key, AccessKind::Read);
        }

        observer.abort_transaction();

        assert_eq!(observer.temperature(key, &policy), original);
    }
}
