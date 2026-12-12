//! Absolute filesystem path resolution.

use crate::block::BlockDevice;
use crate::directory::DirectoryEntry;
use crate::error::FilesystemError;
use crate::inode::{InodeId, InodeKind};

use crate::observer::AccessObserver;

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Resolves an absolute path to an inode.
    ///
    /// All components are validated before traversal begins.
    /// Repeated separators and current-directory components
    /// are supported. Parent-directory components are rejected.
    pub fn resolve(&mut self, path: &str) -> Result<InodeId, FilesystemError<D::Error>> {
        Self::validate_path(path)?;

        let mut id = self.root();

        for component in path.split('/').filter(|part| !part.is_empty()) {
            if component == "." {
                self.require_directory(id)?;
                continue;
            }

            let next = self.lookup(id, component)?;

            // Reject references to the root or current directory.
            if next == self.root() || next == id {
                return Err(FilesystemError::InvalidDirectory);
            }

            // Ensure the target references a readable, allocated inode.
            self.inode(next)?;

            id = next;
        }

        if path.ends_with('/') {
            self.require_directory(id)?;
        }

        Ok(id)
    }

    /// Creates a filesystem object at an absolute path.
    pub fn create_path(
        &mut self,
        path: &str,
        kind: InodeKind,
    ) -> Result<InodeId, FilesystemError<D::Error>> {
        Self::validate_path(path)?;

        if path.ends_with('/') && kind != InodeKind::Directory {
            return Err(FilesystemError::NotADirectory);
        }

        let (parent, name) = self.resolve_parent(path)?;

        self.create_entry(parent, name, kind)
    }

    /// Removes a file or empty directory at an absolute path.
    pub fn remove_path(&mut self, path: &str) -> Result<(), FilesystemError<D::Error>> {
        Self::validate_path(path)?;

        if path
            .split('/')
            .all(|component| component.is_empty() || component == ".")
        {
            return Err(FilesystemError::RemoveRoot);
        }

        let (parent, name) = self.resolve_parent(path)?;

        if path.ends_with('/') {
            let id = self.lookup(parent, name)?;
            self.require_directory(id)?;
        }

        self.remove_entry(parent, name)
    }

    /// Validates every path component before accessing storage.
    ///
    /// Paths are interpreted literally without decoding or
    /// normalization of parent-directory components.
    fn validate_path(path: &str) -> Result<(), FilesystemError<D::Error>> {
        if !path.starts_with('/') {
            return Err(FilesystemError::InvalidName);
        }

        for component in path.split('/') {
            if component.is_empty() || component == "." {
                continue;
            }

            if !DirectoryEntry::valid_name(component) {
                return Err(FilesystemError::InvalidName);
            }
        }

        Ok(())
    }

    /// Resolves the parent directory and final path component.
    ///
    /// The caller must validate the complete path first.
    fn resolve_parent<'a>(
        &mut self,
        path: &'a str,
    ) -> Result<(InodeId, &'a str), FilesystemError<D::Error>> {
        let path = path.trim_end_matches('/');

        let (parent, name) = path.rsplit_once('/').ok_or(FilesystemError::InvalidName)?;

        if !DirectoryEntry::valid_name(name) {
            return Err(FilesystemError::InvalidName);
        }

        let parent = if parent.is_empty() {
            self.root()
        } else {
            self.resolve(parent)?
        };

        self.require_directory(parent)?;

        Ok((parent, name))
    }

    /// Ensures an inode represents a directory.
    fn require_directory(&mut self, id: InodeId) -> Result<(), FilesystemError<D::Error>> {
        if self.inode(id)?.kind() != InodeKind::Directory {
            return Err(FilesystemError::NotADirectory);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::directory::MAX_NAME_LENGTH;
    use crate::memory::MemoryDevice;

    #[test]
    fn resolves_root() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        assert_eq!(fs.resolve("/"), Ok(fs.root()));
        assert_eq!(fs.resolve("///"), Ok(fs.root()));
        assert_eq!(fs.resolve("/./"), Ok(fs.root()));
    }

    #[test]
    fn resolves_nested_path() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        fs.create_path("/docs", InodeKind::Directory).unwrap();
        let id = fs.create_path("/docs/file", InodeKind::File).unwrap();

        assert_eq!(fs.resolve("/docs/file"), Ok(id));
        assert_eq!(fs.resolve("//docs///file"), Ok(id));
        assert_eq!(fs.resolve("/./docs/./file"), Ok(id));
    }

    #[test]
    fn rejects_invalid_paths() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for path in ["", "file", "../file", "/..", "/a\0b"] {
            assert_eq!(fs.resolve(path), Err(FilesystemError::InvalidName));
        }
    }

    #[test]
    fn rejects_missing_components() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        assert_eq!(fs.resolve("/missing/file"), Err(FilesystemError::NotFound));

        assert_eq!(
            fs.create_path("/missing/file", InodeKind::File),
            Err(FilesystemError::NotFound)
        );
    }

    #[test]
    fn rejects_traversal_through_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        fs.create_path("/file", InodeKind::File).unwrap();

        for path in ["/file/child", "/file/.", "/file/"] {
            assert_eq!(fs.resolve(path), Err(FilesystemError::NotADirectory));
        }
    }

    #[test]
    fn creates_objects_by_path() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let directory = fs.create_path("/docs/", InodeKind::Directory).unwrap();
        let file = fs.create_path("/docs/file", InodeKind::File).unwrap();

        assert_eq!(fs.resolve("/docs/"), Ok(directory));
        assert_eq!(fs.resolve("/docs/file"), Ok(file));

        assert_eq!(
            fs.create_path("/docs/file", InodeKind::File),
            Err(FilesystemError::AlreadyExists)
        );
    }

    #[test]
    fn rejects_invalid_creation_paths() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for path in ["/", "/.", "/..", "file"] {
            assert_eq!(
                fs.create_path(path, InodeKind::Directory),
                Err(FilesystemError::InvalidName)
            );
        }

        assert_eq!(
            fs.create_path("/file/", InodeKind::File),
            Err(FilesystemError::NotADirectory)
        );
    }

    #[test]
    fn removes_objects_by_path() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        fs.create_path("/docs", InodeKind::Directory).unwrap();
        fs.create_path("/docs/file", InodeKind::File).unwrap();

        assert_eq!(
            fs.remove_path("/docs"),
            Err(FilesystemError::DirectoryNotEmpty)
        );

        fs.remove_path("/docs/file").unwrap();
        fs.remove_path("/docs/").unwrap();

        assert_eq!(fs.resolve("/docs"), Err(FilesystemError::NotFound));
        assert_eq!(fs.entry_count(fs.root()), Ok(0));
    }

    #[test]
    fn protects_root_and_file_paths() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create_path("/file", InodeKind::File).unwrap();

        assert_eq!(fs.remove_path("/"), Err(FilesystemError::RemoveRoot));
        assert_eq!(fs.remove_path("///"), Err(FilesystemError::RemoveRoot));
        assert_eq!(
            fs.remove_path("/file/"),
            Err(FilesystemError::NotADirectory)
        );
        assert_eq!(fs.resolve("/file"), Ok(id));
    }

    #[test]
    fn rejects_parent_directory_traversal() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        fs.create_path("/docs", InodeKind::Directory).unwrap();
        let secret = fs.create_path("/secret", InodeKind::File).unwrap();

        for path in [
            "/../secret",
            "/../../secret",
            "/docs/../secret",
            "/docs//..//secret",
            "/docs/./../secret",
            "/missing/../secret",
            "/secret/..",
        ] {
            assert_eq!(fs.resolve(path), Err(FilesystemError::InvalidName));
            assert_eq!(
                fs.create_path(path, InodeKind::File),
                Err(FilesystemError::InvalidName)
            );
            assert_eq!(fs.remove_path(path), Err(FilesystemError::InvalidName));
        }

        assert_eq!(fs.resolve("/secret"), Ok(secret));
        assert_eq!(fs.entry_count(fs.root()), Ok(2));
    }

    #[test]
    fn validates_entire_path_before_lookup() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for path in ["/missing/..", "/missing/a\0b"] {
            assert_eq!(fs.resolve(path), Err(FilesystemError::InvalidName));
            assert_eq!(
                fs.create_path(path, InodeKind::File),
                Err(FilesystemError::InvalidName)
            );
            assert_eq!(fs.remove_path(path), Err(FilesystemError::InvalidName));
        }
    }

    #[test]
    fn rejects_oversized_components() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut bytes = [b'a'; MAX_NAME_LENGTH + 2];
        bytes[0] = b'/';

        let path = core::str::from_utf8(&bytes).unwrap();

        assert_eq!(fs.resolve(path), Err(FilesystemError::InvalidName));
        assert_eq!(
            fs.create_path(path, InodeKind::File),
            Err(FilesystemError::InvalidName)
        );
        assert_eq!(fs.remove_path(path), Err(FilesystemError::InvalidName));
        assert_eq!(fs.entry_count(fs.root()), Ok(0));
    }

    #[test]
    fn treats_encoded_components_literally() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for path in ["/%2e%2e", "/%2f", "/%00", "/%252e%252e"] {
            let id = fs.create_path(path, InodeKind::File).unwrap();

            assert_eq!(fs.resolve(path), Ok(id));

            fs.remove_path(path).unwrap();
        }

        assert_eq!(fs.entry_count(fs.root()), Ok(0));
    }

    #[test]
    fn protects_equivalent_root_paths() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for path in ["/.", "/./", "//.//", "/././"] {
            assert_eq!(fs.resolve(path), Ok(fs.root()));
            assert_eq!(fs.remove_path(path), Err(FilesystemError::RemoveRoot));
        }
    }

    #[test]
    fn rejects_dangling_directory_reference() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let id = fs.create_path("/file", InodeKind::File).unwrap();

        // Simulate an inconsistent directory reference.
        fs.remove(id).unwrap();

        assert_eq!(fs.resolve("/file"), Err(FilesystemError::NotFound));
    }
}
