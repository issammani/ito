//! Observation of logical filesystem accesses.

use crate::access::AccessKind;
use crate::inode::InodeId;
use crate::locality::LocalityTracker;
use crate::tracking::{AccessTracker, BlockKey};

/// Observes logical filesystem operations.
///
/// Observers do not participate in physical storage decisions.
pub trait AccessObserver {
    /// Records an access to a logical block.
    fn record(&mut self, key: BlockKey, kind: AccessKind);

    /// Discards access history associated with an inode.
    fn remove_inode(&mut self, inode: InodeId);

    /// Begins a transaction.
    fn begin_transaction(&mut self) {}

    /// Returns whether pending observations can be committed.
    fn transaction_valid(&self) -> bool {
        true
    }

    /// Publishes committed observations.
    fn commit_transaction(&mut self) {}

    /// Discards pending observations.
    fn abort_transaction(&mut self) {}
}

/// An observer that does not retain access history.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTracking;

impl AccessObserver for NoTracking {
    #[inline]
    fn record(&mut self, _key: BlockKey, _kind: AccessKind) {}

    #[inline]
    fn remove_inode(&mut self, _inode: InodeId) {}
}

impl AccessObserver for AccessTracker<'_> {
    fn record(&mut self, key: BlockKey, kind: AccessKind) {
        AccessTracker::record(self, key, kind);
    }

    fn remove_inode(&mut self, inode: InodeId) {
        AccessTracker::remove_inode(self, inode);
    }
}

impl AccessObserver for LocalityTracker<'_> {
    fn record(&mut self, key: BlockKey, _kind: AccessKind) {
        LocalityTracker::record(self, key);
    }

    fn remove_inode(&mut self, inode: InodeId) {
        LocalityTracker::remove_inode(self, inode);
    }
}

/// Combines two independent access observers.
pub struct CombinedObserver<A, B> {
    first: A,
    second: B,
}

impl<A, B> CombinedObserver<A, B> {
    /// Creates a combined observer.
    pub const fn new(first: A, second: B) -> Self {
        Self { first, second }
    }

    /// Returns the first observer.
    pub const fn first(&self) -> &A {
        &self.first
    }

    /// Returns the second observer.
    pub const fn second(&self) -> &B {
        &self.second
    }

    /// Returns mutable access to the first observer.
    pub fn first_mut(&mut self) -> &mut A {
        &mut self.first
    }

    /// Returns mutable access to the second observer.
    pub fn second_mut(&mut self) -> &mut B {
        &mut self.second
    }

    /// Consumes the combined observer and returns its components.
    pub fn into_parts(self) -> (A, B) {
        (self.first, self.second)
    }
}

impl<A: AccessObserver, B: AccessObserver> AccessObserver for CombinedObserver<A, B> {
    fn record(&mut self, key: BlockKey, kind: AccessKind) {
        self.first.record(key, kind);
        self.second.record(key, kind);
    }

    fn remove_inode(&mut self, inode: InodeId) {
        self.first.remove_inode(inode);
        self.second.remove_inode(inode);
    }

    fn begin_transaction(&mut self) {
        self.first.begin_transaction();
        self.second.begin_transaction();
    }

    fn transaction_valid(&self) -> bool {
        self.first.transaction_valid() && self.second.transaction_valid()
    }

    fn commit_transaction(&mut self) {
        self.first.commit_transaction();
        self.second.commit_transaction();
    }

    fn abort_transaction(&mut self) {
        self.first.abort_transaction();
        self.second.abort_transaction();
    }
}

/// A pending logical filesystem observation.
#[derive(Debug, Clone, Copy)]
pub enum Observation {
    Access(BlockKey, AccessKind),
    Remove(InodeId),
}

/// Buffers observations until their filesystem transaction commits.
pub struct TransactionObserver<'a, T> {
    observer: T,
    buffer: &'a mut [Option<Observation>],
    len: usize,
    active: bool,
    overflow: bool,
}

impl<'a, T: AccessObserver> TransactionObserver<'a, T> {
    /// Creates a transactional observer with caller-provided storage.
    pub fn new(observer: T, buffer: &'a mut [Option<Observation>]) -> Self {
        Self {
            observer,
            buffer,
            len: 0,
            active: false,
            overflow: false,
        }
    }

    /// Returns the underlying observer.
    pub const fn inner(&self) -> &T {
        &self.observer
    }

    fn observe(&mut self, observation: Observation) {
        if !self.active {
            self.publish(observation);
            return;
        }

        if let Some(slot) = self.buffer.get_mut(self.len) {
            *slot = Some(observation);
            self.len += 1;
        } else {
            self.overflow = true;
        }
    }

    fn publish(&mut self, observation: Observation) {
        match observation {
            Observation::Access(key, kind) => {
                self.observer.record(key, kind);
            }
            Observation::Remove(inode) => {
                self.observer.remove_inode(inode);
            }
        }
    }

    fn reset(&mut self) {
        self.len = 0;
        self.active = false;
        self.overflow = false;
    }
}

impl<T: AccessObserver> AccessObserver for TransactionObserver<'_, T> {
    fn record(&mut self, key: BlockKey, kind: AccessKind) {
        self.observe(Observation::Access(key, kind));
    }

    fn remove_inode(&mut self, inode: InodeId) {
        self.observe(Observation::Remove(inode));
    }

    fn begin_transaction(&mut self) {
        self.len = 0;
        self.active = true;
        self.overflow = false;
    }

    fn transaction_valid(&self) -> bool {
        !self.overflow
    }

    fn commit_transaction(&mut self) {
        if !self.overflow {
            for index in 0..self.len {
                if let Some(observation) = self.buffer[index] {
                    self.publish(observation);
                }
            }
        }

        self.reset();
    }

    fn abort_transaction(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locality::{BlockPair, LocalityEntry};
    use crate::tracking::AccessEntry;

    #[test]
    fn no_tracking_is_zero_sized() {
        assert_eq!(size_of::<NoTracking>(), 0);
    }

    #[test]
    fn no_tracking_accepts_notifications() {
        let mut observer = NoTracking;

        observer.record(BlockKey::new(3, 0), AccessKind::Read);
        observer.remove_inode(3);
    }

    #[test]
    fn tracker_observes_accesses() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        AccessObserver::record(&mut tracker, key, AccessKind::Read);
        AccessObserver::record(&mut tracker, key, AccessKind::Write);

        let stats = tracker.get(key).unwrap();

        assert_eq!(stats.reads(), 1);
        assert_eq!(stats.writes(), 1);
    }

    #[test]
    fn tracker_observes_inode_removal() {
        let mut entries = [AccessEntry::new(); 4];
        let mut tracker = AccessTracker::new(&mut entries);
        let key = BlockKey::new(3, 0);

        AccessObserver::record(&mut tracker, key, AccessKind::Read);
        AccessObserver::remove_inode(&mut tracker, 3);

        assert!(tracker.is_empty());
    }

    #[test]
    fn combined_observer_records_both_histories() {
        let mut access_entries = [AccessEntry::new(); 4];
        let mut coaccess_entries = [LocalityEntry::new(); 4];

        let mut observer = CombinedObserver::new(
            AccessTracker::new(&mut access_entries),
            LocalityTracker::new(&mut coaccess_entries),
        );

        let a = BlockKey::new(3, 0);
        let b = BlockKey::new(3, 1);

        observer.record(a, AccessKind::Read);
        observer.record(b, AccessKind::Write);

        assert_eq!(observer.first().get(a).unwrap().reads(), 1);
        assert_eq!(observer.first().get(b).unwrap().writes(), 1);

        let pair = BlockPair::new(a, b).unwrap();

        assert_eq!(observer.second().get(pair).unwrap().count(), 1);
    }

    #[test]
    fn combined_observer_removes_both_histories() {
        let mut access_entries = [AccessEntry::new(); 4];
        let mut coaccess_entries = [LocalityEntry::new(); 4];

        let mut observer = CombinedObserver::new(
            AccessTracker::new(&mut access_entries),
            LocalityTracker::new(&mut coaccess_entries),
        );

        observer.record(BlockKey::new(3, 0), AccessKind::Read);
        observer.record(BlockKey::new(3, 1), AccessKind::Write);
        observer.remove_inode(3);

        assert!(observer.first().is_empty());
        assert!(observer.second().is_empty());
    }

    #[test]
    fn combining_disabled_observers_is_zero_sized() {
        assert_eq!(size_of::<CombinedObserver<NoTracking, NoTracking>>(), 0);
    }

    #[test]
    fn observations_are_published_after_commit() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 4];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        let key = BlockKey::new(3, 0);

        observer.begin_transaction();
        observer.record(key, AccessKind::Write);

        assert!(observer.inner().is_empty());

        observer.commit_transaction();

        assert_eq!(observer.inner().get(key).unwrap().writes(), 1);
    }

    #[test]
    fn aborted_observations_are_discarded() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 4];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        observer.begin_transaction();
        observer.record(BlockKey::new(3, 0), AccessKind::Write);
        observer.abort_transaction();

        assert!(observer.inner().is_empty());
    }

    #[test]
    fn aborted_removal_preserves_history() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 4];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        let key = BlockKey::new(3, 0);

        observer.record(key, AccessKind::Read);
        observer.begin_transaction();
        observer.remove_inode(3);
        observer.abort_transaction();

        assert_eq!(observer.inner().get(key).unwrap().reads(), 1);
    }

    #[test]
    fn committed_removal_clears_history() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 4];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        observer.record(BlockKey::new(3, 0), AccessKind::Read);
        observer.begin_transaction();
        observer.remove_inode(3);
        observer.commit_transaction();

        assert!(observer.inner().is_empty());
    }

    #[test]
    fn preserves_observation_order() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 4];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        let key = BlockKey::new(3, 0);

        observer.record(key, AccessKind::Read);

        observer.begin_transaction();
        observer.record(key, AccessKind::Write);
        observer.remove_inode(3);
        observer.record(key, AccessKind::Write);
        observer.commit_transaction();

        let stats = observer.inner().get(key).unwrap();

        assert_eq!(stats.reads(), 0);
        assert_eq!(stats.writes(), 1);
    }

    #[test]
    fn overflow_invalidates_pending_observations() {
        let mut entries = [AccessEntry::new(); 4];
        let mut buffer = [None; 1];
        let mut observer = TransactionObserver::new(AccessTracker::new(&mut entries), &mut buffer);

        observer.begin_transaction();
        observer.record(BlockKey::new(3, 0), AccessKind::Write);
        observer.remove_inode(3);

        assert!(!observer.transaction_valid());

        observer.abort_transaction();

        assert!(observer.transaction_valid());
        assert!(observer.inner().is_empty());
    }
}
