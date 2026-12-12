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
}
