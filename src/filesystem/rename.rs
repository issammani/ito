//! Renaming and moving named filesystem objects.

use crate::block::BlockDevice;
use crate::directory::{DirectoryEntry, ENTRY_SIZE};
use crate::error::FilesystemError;
use crate::inode::{InodeId, InodeKind, MAX_FILE_SIZE};
use crate::observer::AccessObserver;

use super::Filesystem;

const ENTRY_BYTES: u64 = ENTRY_SIZE as u64;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Renames an entry within its parent directory.
    ///
    /// The inode and its contents remain unchanged.
    /// Existing destination entries are not replaced.
    ///
    /// Journaled filesystems must execute this operation within
    /// a transaction.
    pub fn rename_entry(
        &mut self,
        parent: InodeId,
        name: &str,
        new_name: &str,
    ) -> Result<(), FilesystemError<D::Error>> {
        self.move_entry(parent, name, parent, new_name)
    }

    /// Moves a named object to another directory.
    ///
    /// Regular files can move between directories. Directories
    /// can currently only be renamed within their existing parent.
    ///
    /// Existing destination entries are not replaced.
    ///
    /// Journaled filesystems must execute this operation within
    /// a transaction.
    pub fn move_entry(
        &mut self,
        parent: InodeId,
        name: &str,
        destination: InodeId,
        new_name: &str,
    ) -> Result<(), FilesystemError<D::Error>> {
        if !DirectoryEntry::valid_name(new_name) {
            return Err(FilesystemError::InvalidName);
        }

        let id = self.lookup(parent, name)?;

        if id == self.root {
            return Err(FilesystemError::RemoveRoot);
        }

        if id == parent {
            return Err(FilesystemError::InvalidDirectory);
        }

        let child = self.inode(id)?;

        self.validate_references(id, &child)?;

        if parent == destination && name == new_name {
            return Ok(());
        }

        let mut source = self.inode(parent)?;
        let mut target = self.inode(destination)?;

        if target.kind() != InodeKind::Directory {
            return Err(FilesystemError::NotADirectory);
        }

        if !target.size().is_multiple_of(ENTRY_BYTES) {
            return Err(FilesystemError::InvalidDirectory);
        }

        self.validate_references(destination, &target)?;

        match self.lookup(destination, new_name) {
            Ok(_) => return Err(FilesystemError::AlreadyExists),
            Err(FilesystemError::NotFound) => {}
            Err(error) => return Err(error),
        }

        let replacement = DirectoryEntry::new(id, new_name).ok_or(FilesystemError::InvalidName)?;

        let count = self.entry_count(parent)?;
        let mut index = 0;

        while index < count {
            let entry = self
                .entry(parent, index)?
                .ok_or(FilesystemError::InvalidDirectory)?;

            if entry.name() == name {
                break;
            }

            index += 1;
        }

        if index == count {
            return Err(FilesystemError::NotFound);
        }

        let offset = index as u64 * ENTRY_BYTES;

        if parent == destination {
            self.write_data(parent, &mut source, offset, &replacement.encode())?;

            return Ok(());
        }

        if child.kind() == InodeKind::Directory {
            return Err(FilesystemError::InvalidDirectory);
        }

        let target_offset = target.size();

        if target_offset + ENTRY_BYTES > MAX_FILE_SIZE {
            return Err(FilesystemError::FileTooLarge);
        }

        let last = source.size() - ENTRY_BYTES;

        let trailing = self
            .entry(parent, count - 1)?
            .ok_or(FilesystemError::InvalidDirectory)?;

        self.write_data(
            destination,
            &mut target,
            target_offset,
            &replacement.encode(),
        )?;

        if offset != last {
            self.write_data(parent, &mut source, offset, &trailing.encode())?;
        }

        self.shrink_data(parent, &mut source, last)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BLOCK_SIZE;
    use crate::memory::MemoryDevice;
    use crate::transaction::StagedBlock;

    #[test]
    fn renames_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let id = fs.create_entry(root, "old", InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();
        fs.rename_entry(root, "old", "new").unwrap();

        assert_eq!(fs.lookup(root, "old"), Err(FilesystemError::NotFound));

        assert_eq!(fs.lookup(root, "new"), Ok(id));
        assert_eq!(fs.entry_count(root), Ok(1));

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn renames_nonempty_directory() {
        let mut blocks = [[0; BLOCK_SIZE]; 12];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let directory = fs.create_entry(root, "old", InodeKind::Directory).unwrap();

        let child = fs.create_entry(directory, "file", InodeKind::File).unwrap();

        fs.rename_entry(root, "old", "new").unwrap();

        assert_eq!(fs.lookup(root, "new"), Ok(directory));
        assert_eq!(fs.lookup(directory, "file"), Ok(child));
        assert_eq!(fs.resolve("/new/file"), Ok(child));

        assert_eq!(fs.resolve("/old/file"), Err(FilesystemError::NotFound));
    }

    #[test]
    fn renaming_to_same_name_is_noop() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let id = fs.create_entry(root, "file", InodeKind::File).unwrap();

        fs.rename_entry(root, "file", "file").unwrap();

        assert_eq!(fs.lookup(root, "file"), Ok(id));
        assert_eq!(fs.entry_count(root), Ok(1));
    }

    #[test]
    fn rejects_existing_destination() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let first = fs.create_entry(root, "first", InodeKind::File).unwrap();

        let second = fs.create_entry(root, "second", InodeKind::File).unwrap();

        assert_eq!(
            fs.rename_entry(root, "first", "second"),
            Err(FilesystemError::AlreadyExists)
        );

        assert_eq!(fs.lookup(root, "first"), Ok(first));
        assert_eq!(fs.lookup(root, "second"), Ok(second));
        assert_eq!(fs.entry_count(root), Ok(2));
    }

    #[test]
    fn rejects_invalid_destination_names() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let id = fs.create_entry(root, "file", InodeKind::File).unwrap();

        for name in ["", ".", "..", "a/b", "a\0b"] {
            assert_eq!(
                fs.rename_entry(root, "file", name),
                Err(FilesystemError::InvalidName)
            );
        }

        assert_eq!(fs.lookup(root, "file"), Ok(id));
    }

    #[test]
    fn rejects_missing_source() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        assert_eq!(
            fs.rename_entry(root, "missing", "new"),
            Err(FilesystemError::NotFound)
        );

        assert_eq!(fs.entry_count(root), Ok(0));
    }

    #[test]
    fn moves_file_between_directories() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let source = fs
            .create_entry(root, "source", InodeKind::Directory)
            .unwrap();

        let destination = fs
            .create_entry(root, "target", InodeKind::Directory)
            .unwrap();

        let id = fs.create_entry(source, "file", InodeKind::File).unwrap();

        fs.write(id, 0, b"hello").unwrap();

        fs.move_entry(source, "file", destination, "renamed")
            .unwrap();

        assert_eq!(fs.entry_count(source), Ok(0));
        assert_eq!(fs.entry_count(destination), Ok(1));

        assert_eq!(fs.lookup(source, "file"), Err(FilesystemError::NotFound));

        assert_eq!(fs.lookup(destination, "renamed"), Ok(id));

        let mut output = [0; 5];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello");
    }

    #[test]
    fn moving_preserves_other_source_entries() {
        let mut blocks = [[0; BLOCK_SIZE]; 16];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let destination = fs
            .create_entry(root, "target", InodeKind::Directory)
            .unwrap();

        let first = fs.create_entry(root, "first", InodeKind::File).unwrap();

        let second = fs.create_entry(root, "second", InodeKind::File).unwrap();

        fs.move_entry(root, "first", destination, "first").unwrap();

        assert_eq!(fs.lookup(root, "second"), Ok(second));
        assert_eq!(fs.lookup(destination, "first"), Ok(first));
        assert_eq!(fs.entry_count(root), Ok(2));
        assert_eq!(fs.entry_count(destination), Ok(1));
    }

    #[test]
    fn rejects_moving_directory_into_descendant() {
        let mut blocks = [[0; BLOCK_SIZE]; 12];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let parent = fs
            .create_entry(root, "parent", InodeKind::Directory)
            .unwrap();

        let child = fs
            .create_entry(parent, "child", InodeKind::Directory)
            .unwrap();

        assert_eq!(
            fs.move_entry(root, "parent", child, "parent"),
            Err(FilesystemError::InvalidDirectory)
        );

        assert_eq!(fs.lookup(root, "parent"), Ok(parent));
        assert_eq!(fs.lookup(parent, "child"), Ok(child));
    }

    #[test]
    fn rejects_moving_into_regular_file() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let root = fs.root();

        let first = fs.create_entry(root, "first", InodeKind::File).unwrap();

        let second = fs.create_entry(root, "second", InodeKind::File).unwrap();

        assert_eq!(
            fs.move_entry(root, "first", second, "first"),
            Err(FilesystemError::NotADirectory)
        );

        assert_eq!(fs.lookup(root, "first"), Ok(first));
    }

    #[test]
    fn commits_rename_transaction() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut slots = [const { StagedBlock::new() }; 8];

        let mut fs =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let root = fs.root();

        let id = fs
            .transaction(|fs| fs.create_entry(root, "old", InodeKind::File))
            .unwrap();

        fs.transaction(|fs| fs.rename_entry(root, "old", "new"))
            .unwrap();

        assert_eq!(fs.lookup(root, "new"), Ok(id));

        assert!(matches!(
            fs.lookup(root, "old"),
            Err(FilesystemError::NotFound)
        ));
    }

    #[test]
    fn aborted_move_preserves_source() {
        let mut blocks = [[0; BLOCK_SIZE]; 32];
        let mut slots = [const { StagedBlock::new() }; 8];

        let mut fs =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let root = fs.root();

        let (id, destination) = fs
            .transaction(|fs| {
                let destination = fs.create_entry(root, "target", InodeKind::Directory)?;

                let id = fs.create_entry(root, "file", InodeKind::File)?;

                Ok((id, destination))
            })
            .unwrap();

        let result: Result<(), _> = fs.transaction(|fs| {
            fs.move_entry(root, "file", destination, "file")?;

            Err(FilesystemError::InvalidName)
        });

        assert!(result.is_err());
        assert_eq!(fs.lookup(root, "file").unwrap(), id);
        assert_eq!(fs.entry_count(destination).unwrap(), 0);
    }
}
