//! Named filesystem objects and directory traversal.

use crate::block::BlockDevice;
use crate::directory::{DirectoryEntry, ENTRY_SIZE};
use crate::error::{AllocatorError, FilesystemError};
use crate::inode::{Inode, InodeId, InodeKind, MAX_FILE_SIZE};

use crate::observer::AccessObserver;

use super::Filesystem;

const ENTRY_BYTES: u64 = ENTRY_SIZE as u64;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Creates a named object inside a directory.
    pub fn create_entry(
        &mut self,
        parent: InodeId,
        name: &str,
        kind: InodeKind,
    ) -> Result<InodeId, FilesystemError<D::Error>> {
        let mut directory = self.directory_inode(parent)?;

        if !DirectoryEntry::valid_name(name) {
            return Err(FilesystemError::InvalidName);
        }

        if self.find_entry(&directory, name)?.is_some() {
            return Err(FilesystemError::AlreadyExists);
        }

        let offset = directory.size();

        if offset + ENTRY_BYTES > MAX_FILE_SIZE {
            return Err(FilesystemError::FileTooLarge);
        }

        let id = self.create(kind)?;
        let entry = DirectoryEntry::new(id, name).ok_or(FilesystemError::InvalidName)?;

        match self.write_data(parent, &mut directory, offset, &entry.encode()) {
            Ok(_) => Ok(id),
            Err(error) => {
                // An allocation failure occurs before the entry is written.
                // Directory entries never cross physical block boundaries.
                if matches!(
                    error,
                    FilesystemError::Allocator(AllocatorError::OutOfSpace)
                ) {
                    self.remove(id)?;
                }

                // Retain the inode on ambiguous storage failures.
                Err(error)
            }
        }
    }

    /// Looks up a named object inside a directory.
    pub fn lookup(
        &mut self,
        parent: InodeId,
        name: &str,
    ) -> Result<InodeId, FilesystemError<D::Error>> {
        let directory = self.directory_inode(parent)?;

        self.find_entry(&directory, name)?
            .map(|(_, entry)| entry.id())
            .ok_or(FilesystemError::NotFound)
    }

    /// Returns the number of entries in a directory.
    pub fn entry_count(&mut self, id: InodeId) -> Result<usize, FilesystemError<D::Error>> {
        let directory = self.directory_inode(id)?;

        Ok((directory.size() / ENTRY_BYTES) as usize)
    }

    /// Reads a directory entry by its index.
    ///
    /// Returns `None` when the index is outside the directory.
    pub fn entry(
        &mut self,
        id: InodeId,
        index: usize,
    ) -> Result<Option<DirectoryEntry>, FilesystemError<D::Error>> {
        let directory = self.directory_inode(id)?;

        if index as u64 >= directory.size() / ENTRY_BYTES {
            return Ok(None);
        }

        let offset = index as u64 * ENTRY_BYTES;

        Ok(Some(self.read_entry(&directory, offset)?))
    }

    /// Removes a named file or empty directory.
    ///
    /// Directory entry ordering is not preserved.
    pub fn remove_entry(
        &mut self,
        parent: InodeId,
        name: &str,
    ) -> Result<(), FilesystemError<D::Error>> {
        let mut directory = self.directory_inode(parent)?;

        let (offset, entry) = self
            .find_entry(&directory, name)?
            .ok_or(FilesystemError::NotFound)?;

        let id = entry.id();

        if id == self.root {
            return Err(FilesystemError::RemoveRoot);
        }

        if id == parent {
            return Err(FilesystemError::InvalidDirectory);
        }

        let child = self.inode(id)?;

        if child.kind() == InodeKind::Directory && child.size() != 0 {
            return Err(FilesystemError::DirectoryNotEmpty);
        }

        self.validate_references(id, &child)?;

        let last = directory.size() - ENTRY_BYTES;

        if offset != last {
            let replacement = self.read_entry(&directory, last)?;

            self.write_data(parent, &mut directory, offset, &replacement.encode())?;
        }

        self.shrink_data(parent, &mut directory, last)?;
        self.remove(id)?;

        Ok(())
    }

    /// Reads and validates a directory inode.
    fn directory_inode(&mut self, id: InodeId) -> Result<Inode, FilesystemError<D::Error>> {
        let inode = self.inode(id)?;

        if inode.kind() != InodeKind::Directory {
            return Err(FilesystemError::NotADirectory);
        }

        if !inode.size().is_multiple_of(ENTRY_BYTES) {
            return Err(FilesystemError::InvalidDirectory);
        }

        self.validate_references(id, &inode)?;

        Ok(inode)
    }

    /// Finds an entry and its byte offset.
    fn find_entry(
        &mut self,
        directory: &Inode,
        name: &str,
    ) -> Result<Option<(u64, DirectoryEntry)>, FilesystemError<D::Error>> {
        let mut offset = 0;

        while offset < directory.size() {
            let entry = self.read_entry(directory, offset)?;

            if entry.name() == name {
                return Ok(Some((offset, entry)));
            }

            offset += ENTRY_BYTES;
        }

        Ok(None)
    }

    /// Reads and decodes a stored directory entry.
    fn read_entry(
        &mut self,
        directory: &Inode,
        offset: u64,
    ) -> Result<DirectoryEntry, FilesystemError<D::Error>> {
        let mut bytes = [0; ENTRY_SIZE];

        if self.read_data(None, directory, offset, &mut bytes)? != ENTRY_SIZE {
            return Err(FilesystemError::InvalidDirectory);
        }

        DirectoryEntry::decode(&bytes).ok_or(FilesystemError::InvalidDirectory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::memory::MemoryDevice;

    #[test]
    fn creates_named_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let id = fs.create_entry(root, "file", InodeKind::File).unwrap();

        assert_eq!(fs.lookup(root, "file"), Ok(id));
        assert_eq!(fs.entry_count(root), Ok(1));
        assert_eq!(fs.inode(id).unwrap().kind(), InodeKind::File);
    }

    #[test]
    fn creates_nested_directory() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let parent = fs
            .create_entry(fs.root(), "docs", InodeKind::Directory)
            .unwrap();

        let file = fs.create_entry(parent, "notes", InodeKind::File).unwrap();

        assert_eq!(fs.lookup(parent, "notes"), Ok(file));
        assert_eq!(
            fs.lookup(fs.root(), "notes"),
            Err(FilesystemError::NotFound)
        );
    }

    #[test]
    fn rejects_invalid_entries() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();
        let id = fs.create_entry(root, "file", InodeKind::File).unwrap();

        assert_eq!(
            fs.create_entry(root, "file", InodeKind::File),
            Err(FilesystemError::AlreadyExists)
        );
        assert_eq!(
            fs.create_entry(root, "a/b", InodeKind::File),
            Err(FilesystemError::InvalidName)
        );
        assert_eq!(
            fs.create_entry(id, "child", InodeKind::File),
            Err(FilesystemError::NotADirectory)
        );
        assert_eq!(fs.entry_count(root), Ok(1));
    }

    #[test]
    fn enumerates_entries() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let first = fs.create_entry(root, "first", InodeKind::File).unwrap();
        let second = fs.create_entry(root, "second", InodeKind::File).unwrap();

        assert_eq!(fs.entry(root, 0).unwrap().unwrap().id(), first);
        assert_eq!(fs.entry(root, 1).unwrap().unwrap().id(), second);
        assert_eq!(fs.entry(root, 2), Ok(None));
    }

    #[test]
    fn removes_and_compacts_entries() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let first = fs.create_entry(root, "first", InodeKind::File).unwrap();
        let second = fs.create_entry(root, "second", InodeKind::File).unwrap();

        fs.remove_entry(root, "first").unwrap();

        assert_eq!(fs.lookup(root, "first"), Err(FilesystemError::NotFound));
        assert_eq!(fs.inode(first), Err(FilesystemError::NotFound));
        assert_eq!(fs.lookup(root, "second"), Ok(second));
        assert_eq!(fs.entry_count(root), Ok(1));
        assert_eq!(fs.entry(root, 0).unwrap().unwrap().id(), second);
    }

    #[test]
    fn rejects_nonempty_directory_removal() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let parent = fs.create_entry(root, "docs", InodeKind::Directory).unwrap();
        fs.create_entry(parent, "file", InodeKind::File).unwrap();

        assert_eq!(
            fs.remove_entry(root, "docs"),
            Err(FilesystemError::DirectoryNotEmpty)
        );

        fs.remove_entry(parent, "file").unwrap();
        fs.remove_entry(root, "docs").unwrap();

        assert_eq!(fs.entry_count(root), Ok(0));
    }

    #[test]
    fn reclaims_empty_directory_storage() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        fs.create_entry(root, "file", InodeKind::File).unwrap();
        fs.remove_entry(root, "file").unwrap();

        assert_eq!(fs.inode(root).unwrap().size(), 0);
        assert_eq!(fs.inode(root).unwrap().block(0), None);

        fs.create_entry(root, "another", InodeKind::File).unwrap();
    }

    #[test]
    fn persists_directory_entries() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let id = fs.create_entry(root, "file", InodeKind::File).unwrap();

        fs.write(id, 0, b"ito").unwrap();
        fs.flush().unwrap();

        let mut fs = Filesystem::open(fs.into_device()).unwrap();
        let mut output = [0; 3];

        assert_eq!(fs.lookup(root, "file"), Ok(id));

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"ito");
    }

    #[test]
    fn reclaims_inode_when_directory_is_out_of_space() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        for _ in 0..4 {
            assert_eq!(
                fs.create_entry(root, "file", InodeKind::File),
                Err(FilesystemError::Allocator(AllocatorError::OutOfSpace))
            );

            assert_eq!(fs.entry_count(root), Ok(0));
        }

        // The only available block must still be free.
        let id = fs.create(InodeKind::File).unwrap();

        assert_eq!(fs.inode(id).unwrap().size(), 0);
    }

    #[test]
    fn reclaims_storage_across_repeated_operations() {
        let mut blocks = [[0; BLOCK_SIZE]; 6];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        for _ in 0..32 {
            let id = fs.create_path("/file", InodeKind::File).unwrap();

            fs.write(id, 0, b"ito").unwrap();
            fs.remove_path("/file").unwrap();

            assert_eq!(fs.entry_count(fs.root()), Ok(0));
        }
    }

    #[test]
    fn compacts_directory_across_block_boundaries() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        let names = [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q",
        ];

        for name in names {
            fs.create_entry(root, name, InodeKind::File).unwrap();
        }

        let inode = fs.inode(root).unwrap();
        let trailing = inode.block(1).unwrap();
        let last = fs.lookup(root, "q").unwrap();

        fs.remove_entry(root, "a").unwrap();

        let inode = fs.inode(root).unwrap();

        assert_eq!(inode.size(), BLOCK_SIZE as u64);
        assert_eq!(inode.block(1), None);
        assert_eq!(fs.entry_count(root), Ok(16));
        assert_eq!(fs.lookup(root, "q"), Ok(last));
        assert_eq!(fs.entry(root, 0).unwrap().unwrap().id(), last);

        assert!(!fs.allocator.is_allocated(&mut fs.device, trailing).unwrap());
    }

    #[cfg(feature = "std")]
    #[test]
    fn persists_filesystem_on_disk() {
        use crate::file::FileDevice;
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let path =
            std::env::temp_dir().join(std::format!("ito-{}-{timestamp}.img", std::process::id()));

        {
            let device = FileDevice::create(&path, 32).unwrap();
            let mut fs = Filesystem::format(device).unwrap();

            fs.create_path("/docs", InodeKind::Directory).unwrap();

            let id = fs.create_path("/docs/file", InodeKind::File).unwrap();

            fs.write(id, 0, b"hello").unwrap();
            fs.write(id, BLOCK_SIZE as u64 * 2, b"ito").unwrap();
            fs.flush().unwrap();
        }

        {
            let device = FileDevice::open(&path).unwrap();
            let mut fs = Filesystem::open(device).unwrap();
            let id = fs.resolve("/docs/file").unwrap();

            let mut output = [0; 5];

            assert_eq!(fs.read(id, 0, &mut output).unwrap(), 5);
            assert_eq!(&output, b"hello");

            assert_eq!(fs.read(id, BLOCK_SIZE as u64, &mut output).unwrap(), 5);
            assert_eq!(output, [0; 5]);

            assert_eq!(fs.read(id, BLOCK_SIZE as u64 * 2, &mut output).unwrap(), 3);
            assert_eq!(&output[..3], b"ito");

            fs.remove_path("/docs/file").unwrap();
            fs.remove_path("/docs").unwrap();
            fs.flush().unwrap();
        }

        {
            let device = FileDevice::open(&path).unwrap();
            let mut fs = Filesystem::open(device).unwrap();

            assert_eq!(fs.entry_count(fs.root()).unwrap(), 0);
        }

        fs::remove_file(path).unwrap();
    }
}
