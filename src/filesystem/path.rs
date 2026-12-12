//! Absolute filesystem path resolution.

use crate::block::BlockDevice;
use crate::directory::DirectoryEntry;
use crate::error::FilesystemError;
use crate::inode::{InodeId, InodeKind};

use super::Filesystem;

impl<D: BlockDevice> Filesystem<D> {
    /// Resolves an absolute path to an inode.
    ///
    /// Repeated separators and current-directory components
    /// are supported. Parent-directory components are not.
    pub fn resolve(&mut self, path: &str) -> Result<InodeId, FilesystemError<D::Error>> {
        if !path.starts_with('/') {
            return Err(FilesystemError::InvalidName);
        }

        let mut id = self.root();

        for component in path.split('/').filter(|part| !part.is_empty()) {
            if component == "." {
                self.require_directory(id)?;
                continue;
            }

            if !DirectoryEntry::valid_name(component) {
                return Err(FilesystemError::InvalidName);
            }

            id = self.lookup(id, component)?;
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
        if path.ends_with('/') && kind != InodeKind::Directory {
            return Err(FilesystemError::NotADirectory);
        }

        let (parent, name) = self.resolve_parent(path)?;

        self.create_entry(parent, name, kind)
    }

    /// Removes a file or empty directory at an absolute path.
    pub fn remove_path(&mut self, path: &str) -> Result<(), FilesystemError<D::Error>> {
        if path.starts_with('/') && path.trim_matches('/').is_empty() {
            return Err(FilesystemError::RemoveRoot);
        }

        let (parent, name) = self.resolve_parent(path)?;

        if path.ends_with('/') {
            let id = self.lookup(parent, name)?;
            self.require_directory(id)?;
        }

        self.remove_entry(parent, name)
    }

    /// Resolves the parent directory and final path component.
    fn resolve_parent<'a>(
        &mut self,
        path: &'a str,
    ) -> Result<(InodeId, &'a str), FilesystemError<D::Error>> {
        if !path.starts_with('/') {
            return Err(FilesystemError::InvalidName);
        }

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
}
