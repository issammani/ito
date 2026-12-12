//! Mount-local inode identities.

use std::collections::HashMap;

use ito::inode::InodeId;

pub(super) const ROOT_INODE: u64 = 1;

pub(super) struct IdentityMap {
    next: u64,
    physical: HashMap<u64, InodeId>,
    virtual_ids: HashMap<InodeId, u64>,
}

impl IdentityMap {
    pub(super) fn new(root: InodeId) -> Self {
        Self {
            next: ROOT_INODE + 1,
            physical: HashMap::from([(ROOT_INODE, root)]),
            virtual_ids: HashMap::from([(root, ROOT_INODE)]),
        }
    }

    /// Resolves a kernel-facing inode identifier.
    pub(super) fn resolve(&self, id: u64) -> Result<InodeId, i32> {
        self.physical.get(&id).copied().ok_or(libc::ESTALE)
    }

    /// Returns a stable identity for a live physical inode.
    pub(super) fn identify(&mut self, id: InodeId) -> u64 {
        if let Some(&identity) = self.virtual_ids.get(&id) {
            return identity;
        }

        let identity = self.next;

        self.next = self
            .next
            .checked_add(1)
            .expect("FUSE inode identity space exhausted");

        self.physical.insert(identity, id);
        self.virtual_ids.insert(id, identity);

        identity
    }

    /// Invalidates an identity after successful physical deletion.
    pub(super) fn invalidate(&mut self, id: InodeId) {
        if let Some(identity) = self.virtual_ids.remove(&id) {
            self.physical.remove(&identity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_root_inode() {
        let mut identities = IdentityMap::new(42);

        assert_eq!(identities.resolve(ROOT_INODE), Ok(42));
        assert_eq!(identities.identify(42), ROOT_INODE);
    }

    #[test]
    fn preserves_live_identity() {
        let mut identities = IdentityMap::new(2);

        let first = identities.identify(10);
        let second = identities.identify(10);

        assert_eq!(first, second);
        assert_eq!(identities.resolve(first), Ok(10));
    }

    #[test]
    fn distinguishes_physical_inodes() {
        let mut identities = IdentityMap::new(2);

        let first = identities.identify(10);
        let second = identities.identify(11);

        assert_ne!(first, second);
        assert_eq!(identities.resolve(first), Ok(10));
        assert_eq!(identities.resolve(second), Ok(11));
    }

    #[test]
    fn rejects_unknown_identity() {
        let identities = IdentityMap::new(2);

        assert_eq!(identities.resolve(99), Err(libc::ESTALE));
    }

    #[test]
    fn invalidates_deleted_inode() {
        let mut identities = IdentityMap::new(2);

        let identity = identities.identify(10);

        identities.invalidate(10);

        assert_eq!(identities.resolve(identity), Err(libc::ESTALE));
    }

    #[test]
    fn reused_inode_receives_new_identity() {
        let mut identities = IdentityMap::new(2);

        let old = identities.identify(10);

        identities.invalidate(10);

        let new = identities.identify(10);

        assert_ne!(old, new);
        assert_eq!(identities.resolve(old), Err(libc::ESTALE));
        assert_eq!(identities.resolve(new), Ok(10));
    }

    #[test]
    fn invalidating_unknown_inode_is_harmless() {
        let mut identities = IdentityMap::new(2);

        identities.invalidate(99);

        assert_eq!(identities.resolve(ROOT_INODE), Ok(2));
    }
}
