//! Transactional filesystem mutations.

use std::ffi::OsStr;

use ito::block::BlockDevice;
use ito::inode::{InodeId, InodeKind};

use super::{Adapter, errno};

impl<D: BlockDevice> Adapter<'_, D> {
    pub(super) fn create_node(
        &mut self,
        parent: InodeId,
        name: &OsStr,
        kind: InodeKind,
    ) -> Result<InodeId, i32> {
        let name = name.to_str().ok_or(libc::EINVAL)?;

        self.filesystem
            .transaction(|fs| fs.create_entry(parent, name, kind))
            .map_err(errno)
    }

    pub(super) fn resize_file(&mut self, id: InodeId, size: u64) -> Result<(), i32> {
        self.filesystem
            .transaction(|fs| fs.truncate(id, size))
            .map_err(errno)
    }

    pub(super) fn write_file(
        &mut self,
        id: InodeId,
        offset: u64,
        data: &[u8],
        flags: i32,
    ) -> Result<usize, i32> {
        self.filesystem
            .transaction(|fs| {
                let offset = if flags & libc::O_APPEND != 0 {
                    fs.inode(id)?.size()
                } else {
                    offset
                };

                fs.write(id, offset, data)
            })
            .map_err(errno)
    }

    pub(super) fn remove_node(
        &mut self,
        parent: InodeId,
        name: &OsStr,
        kind: InodeKind,
    ) -> Result<(), i32> {
        let name = name.to_str().ok_or(libc::EINVAL)?;

        let id = self.filesystem.lookup(parent, name).map_err(errno)?;

        let inode = self.filesystem.inode(id).map_err(errno)?;

        if inode.kind() != kind {
            return Err(match kind {
                InodeKind::File => libc::EISDIR,
                InodeKind::Directory => libc::ENOTDIR,
            });
        }

        if self.is_busy(id) {
            return Err(libc::EBUSY);
        }

        self.filesystem
            .transaction(|fs| {
                fs.remove_entry(parent, name)?;
                Ok(())
            })
            .map_err(errno)?;

        self.identities.invalidate(id);

        Ok(())
    }

    pub(super) fn rename_node(
        &mut self,
        parent: InodeId,
        name: &OsStr,
        destination: InodeId,
        new_name: &OsStr,
        flags: u32,
    ) -> Result<(), i32> {
        // Only ordinary rename and RENAME_NOREPLACE
        // are supported.
        if flags & !1 != 0 {
            return Err(libc::EOPNOTSUPP);
        }

        let name = name.to_str().ok_or(libc::EINVAL)?;
        let new_name = new_name.to_str().ok_or(libc::EINVAL)?;

        self.filesystem
            .transaction(|fs| fs.move_entry(parent, name, destination, new_name))
            .map_err(errno)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{decrement, increment};

    use ito::block::{BLOCK_SIZE, Block};
    use ito::filesystem::Filesystem;
    use ito::memory::MemoryDevice;
    use ito::transaction::StagedBlock;

    fn setup<'a>(
        blocks: &'a mut [Block],
        slots: &'a mut [StagedBlock],
    ) -> Adapter<'a, MemoryDevice<'a>> {
        let filesystem =
            Filesystem::format_journaled(MemoryDevice::new(blocks), slots.len(), slots).unwrap();

        Adapter::new(filesystem)
    }

    #[test]
    fn creates_regular_file() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        assert_eq!(adapter.filesystem.lookup(root, "file").unwrap(), id);

        assert_eq!(
            adapter.filesystem.inode(id).unwrap().kind(),
            InodeKind::File
        );
    }

    #[test]
    fn creates_directory() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("directory"), InodeKind::Directory)
            .unwrap();

        assert_eq!(
            adapter.filesystem.inode(id).unwrap().kind(),
            InodeKind::Directory
        );
    }

    #[test]
    fn rejects_duplicate_creation() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        assert_eq!(
            adapter.create_node(root, OsStr::new("file"), InodeKind::File,),
            Err(libc::EEXIST)
        );

        assert_eq!(adapter.filesystem.entry_count(root).unwrap(), 1);
    }

    #[test]
    fn writes_file_contents() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        assert_eq!(adapter.write_file(id, 0, b"Hello, Ito!", 0), Ok(11));

        let mut output = [0; 11];

        adapter.filesystem.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"Hello, Ito!");
    }

    #[test]
    fn appends_file_contents() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        adapter.write_file(id, 0, b"hello", 0).unwrap();

        adapter
            .write_file(id, 0, b" world", libc::O_APPEND)
            .unwrap();

        let mut output = [0; 11];

        adapter.filesystem.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"hello world");
    }

    #[test]
    fn truncates_file() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        adapter.write_file(id, 0, b"hello", 0).unwrap();
        adapter.resize_file(id, 2).unwrap();

        assert_eq!(adapter.filesystem.inode(id).unwrap().size(), 2);

        let mut output = [0; 2];

        adapter.filesystem.read(id, 0, &mut output).unwrap();

        assert_eq!(&output, b"he");
    }

    #[test]
    fn removes_regular_file() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        adapter
            .remove_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        assert_eq!(adapter.filesystem.entry_count(root).unwrap(), 0);
    }

    #[test]
    fn rejects_removing_open_file() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        increment(&mut adapter.handles, id);

        assert_eq!(
            adapter.remove_node(root, OsStr::new("file"), InodeKind::File,),
            Err(libc::EBUSY)
        );

        decrement(&mut adapter.handles, id, 1);

        assert_eq!(
            adapter.remove_node(root, OsStr::new("file"), InodeKind::File,),
            Ok(())
        );
    }

    #[test]
    fn removes_referenced_inode_without_reusing_identity() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let old = adapter
            .create_node(root, OsStr::new("old"), InodeKind::File)
            .unwrap();

        let old_identity = adapter.identify_inode(old);

        adapter
            .remove_node(root, OsStr::new("old"), InodeKind::File)
            .unwrap();

        assert_eq!(adapter.to_ito(old_identity), Err(libc::ESTALE));

        let new = adapter
            .create_node(root, OsStr::new("new"), InodeKind::File)
            .unwrap();

        let new_identity = adapter.identify_inode(new);

        assert_ne!(old_identity, new_identity);
        assert_eq!(adapter.to_ito(new_identity), Ok(new));
        assert_eq!(adapter.to_ito(old_identity), Err(libc::ESTALE));
    }

    #[test]
    fn rejects_removing_nonempty_directory() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let directory = adapter
            .create_node(root, OsStr::new("directory"), InodeKind::Directory)
            .unwrap();

        adapter
            .create_node(directory, OsStr::new("file"), InodeKind::File)
            .unwrap();

        assert_eq!(
            adapter.remove_node(root, OsStr::new("directory"), InodeKind::Directory,),
            Err(libc::ENOTEMPTY)
        );
    }

    #[test]
    fn renames_file() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let id = adapter
            .create_node(root, OsStr::new("old"), InodeKind::File)
            .unwrap();

        adapter
            .rename_node(root, OsStr::new("old"), root, OsStr::new("new"), 0)
            .unwrap();

        assert_eq!(adapter.filesystem.lookup(root, "new").unwrap(), id);

        assert!(adapter.filesystem.lookup(root, "old").is_err());
    }

    #[test]
    fn moves_file_between_directories() {
        let mut blocks = vec![[0; BLOCK_SIZE]; 64];
        let mut slots = [const { StagedBlock::new() }; 16];

        let mut adapter = setup(&mut blocks, &mut slots);
        let root = adapter.filesystem.root();

        let directory = adapter
            .create_node(root, OsStr::new("directory"), InodeKind::Directory)
            .unwrap();

        let id = adapter
            .create_node(root, OsStr::new("file"), InodeKind::File)
            .unwrap();

        adapter
            .rename_node(root, OsStr::new("file"), directory, OsStr::new("file"), 0)
            .unwrap();

        assert_eq!(adapter.filesystem.lookup(directory, "file").unwrap(), id);

        assert!(adapter.filesystem.lookup(root, "file").is_err());
    }
}
