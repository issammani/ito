//! Observation of logical filesystem accesses.

use crate::access::AccessKind;
use crate::inode::InodeId;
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
