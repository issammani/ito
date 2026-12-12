//! Translation between FUSE requests and Ito operations.

mod identity;
mod mutation;

use identity::IdentityMap;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::time::{Duration, UNIX_EPOCH};

use fuser::{
    FileAttr, FileType, Filesystem, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty,
    ReplyEntry, ReplyOpen, ReplyStatfs, ReplyWrite, Request, TimeOrNow,
};

use ito::block::{BLOCK_SIZE, BlockDevice};
use ito::error::{AllocatorError, FilesystemError};
use ito::filesystem::JournaledFilesystem;
use ito::inode::{InodeId, InodeKind};
use ito::transaction::TransactionError;

const TTL: Duration = Duration::ZERO;

pub struct Adapter<'a, D: BlockDevice> {
    filesystem: JournaledFilesystem<'a, D>,
    identities: IdentityMap,
    handles: HashMap<InodeId, u64>,
}

impl<'a, D: BlockDevice> Adapter<'a, D> {
    pub fn new(filesystem: JournaledFilesystem<'a, D>) -> Self {
        let identities = IdentityMap::new(filesystem.root());

        Self {
            filesystem,
            identities,
            handles: HashMap::new(),
        }
    }

    fn to_ito(&self, inode: u64) -> Result<InodeId, i32> {
        self.identities.resolve(inode)
    }

    fn identify_inode(&mut self, inode: InodeId) -> u64 {
        self.identities.identify(inode)
    }

    fn attributes(&mut self, id: InodeId, request: &Request<'_>) -> Result<FileAttr, i32> {
        let inode = self.filesystem.inode(id).map_err(errno)?;
        let kind = file_type(inode.kind());

        Ok(FileAttr {
            ino: self.identify_inode(id),
            size: inode.size(),
            blocks: inode.size().div_ceil(512),
            atime: UNIX_EPOCH,
            mtime: UNIX_EPOCH,
            ctime: UNIX_EPOCH,
            crtime: UNIX_EPOCH,
            kind,
            perm: match kind {
                FileType::Directory => 0o755,
                _ => 0o644,
            },
            nlink: match kind {
                FileType::Directory => 2,
                _ => 1,
            },
            uid: request.uid(),
            gid: request.gid(),
            rdev: 0,
            blksize: BLOCK_SIZE as u32,
            flags: 0,
        })
    }

    fn parent_of(&mut self, id: InodeId) -> Result<InodeId, i32> {
        let root = self.filesystem.root();

        if id == root {
            return Ok(root);
        }

        let mut pending = vec![root];
        let mut visited = HashSet::new();

        while let Some(directory) = pending.pop() {
            if !visited.insert(directory) {
                continue;
            }

            let count = self.filesystem.entry_count(directory).map_err(errno)?;

            for index in 0..count {
                let entry = self
                    .filesystem
                    .entry(directory, index)
                    .map_err(errno)?
                    .ok_or(libc::EIO)?;

                let child = entry.id();

                if child == id {
                    return Ok(directory);
                }

                let inode = self.filesystem.inode(child).map_err(errno)?;

                if inode.kind() == InodeKind::Directory {
                    pending.push(child);
                }
            }
        }

        Err(libc::ENOENT)
    }

    fn is_busy(&self, id: InodeId) -> bool {
        self.handles.contains_key(&id)
    }
}

fn increment(counts: &mut HashMap<InodeId, u64>, id: InodeId) {
    let count = counts.entry(id).or_default();
    *count = count.saturating_add(1);
}

fn decrement(counts: &mut HashMap<InodeId, u64>, id: InodeId, amount: u64) {
    if let Some(count) = counts.get_mut(&id) {
        *count = count.saturating_sub(amount);

        if *count == 0 {
            counts.remove(&id);
        }
    }
}

fn file_type(kind: InodeKind) -> FileType {
    match kind {
        InodeKind::File => FileType::RegularFile,
        InodeKind::Directory => FileType::Directory,
    }
}

fn errno<E>(error: FilesystemError<TransactionError<E>>) -> i32 {
    match error {
        FilesystemError::NotFound => libc::ENOENT,
        FilesystemError::AlreadyExists => libc::EEXIST,
        FilesystemError::NotADirectory => libc::ENOTDIR,
        FilesystemError::NotAFile => libc::EISDIR,
        FilesystemError::InvalidName => libc::EINVAL,
        FilesystemError::FileTooLarge => libc::EFBIG,
        FilesystemError::DirectoryNotEmpty => libc::ENOTEMPTY,
        FilesystemError::RemoveRoot => libc::EBUSY,
        FilesystemError::InvalidDirectory => libc::EINVAL,
        FilesystemError::Allocator(AllocatorError::OutOfSpace) => libc::ENOSPC,
        FilesystemError::Device(TransactionError::CapacityExceeded) => libc::E2BIG,
        _ => libc::EIO,
    }
}

impl<D: BlockDevice> Filesystem for Adapter<'_, D> {
    fn lookup(&mut self, request: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str() else {
            reply.error(libc::EINVAL);
            return;
        };

        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        let id = match name {
            "." => parent,
            ".." => match self.parent_of(parent) {
                Ok(id) => id,
                Err(error) => {
                    reply.error(error);
                    return;
                }
            },
            _ => match self.filesystem.lookup(parent, name) {
                Ok(id) => id,
                Err(error) => {
                    reply.error(errno(error));
                    return;
                }
            },
        };

        match self.attributes(id, request) {
            Ok(attributes) => {
                reply.entry(&TTL, &attributes, 0);
            }
            Err(error) => reply.error(error),
        }
    }

    fn getattr(
        &mut self,
        request: &Request<'_>,
        inode: u64,
        _handle: Option<u64>,
        reply: ReplyAttr,
    ) {
        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.attributes(id, request) {
            Ok(attributes) => reply.attr(&TTL, &attributes),
            Err(error) => reply.error(error),
        }
    }

    fn setattr(
        &mut self,
        request: &Request<'_>,
        inode: u64,
        mode: Option<u32>,
        uid: Option<u32>,
        gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<std::time::SystemTime>,
        _handle: Option<u64>,
        _crtime: Option<std::time::SystemTime>,
        _chgtime: Option<std::time::SystemTime>,
        _bkuptime: Option<std::time::SystemTime>,
        flags: Option<u32>,
        reply: ReplyAttr,
    ) {
        if mode.is_some() || uid.is_some() || gid.is_some() || flags.is_some() {
            reply.error(libc::EOPNOTSUPP);
            return;
        }

        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        if let Some(size) = size
            && let Err(error) = self.resize_file(id, size)
        {
            reply.error(error);
            return;
        }

        match self.attributes(id, request) {
            Ok(attributes) => reply.attr(&TTL, &attributes),
            Err(error) => reply.error(error),
        }
    }

    fn open(&mut self, _request: &Request<'_>, inode: u64, flags: i32, reply: ReplyOpen) {
        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.filesystem.inode(id) {
            Ok(inode) if inode.kind() == InodeKind::File => {}
            Ok(_) => {
                reply.error(libc::EISDIR);
                return;
            }
            Err(error) => {
                reply.error(errno(error));
                return;
            }
        }

        if flags & libc::O_TRUNC != 0
            && let Err(error) = self.resize_file(id, 0)
        {
            reply.error(error);
            return;
        }

        increment(&mut self.handles, id);
        reply.opened(self.identify_inode(id), 0);
    }

    fn release(
        &mut self,
        _request: &Request<'_>,
        inode: u64,
        _handle: u64,
        _flags: i32,
        _lock_owner: Option<u64>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };
        decrement(&mut self.handles, id, 1);
        reply.ok();
    }

    fn read(
        &mut self,
        _request: &Request<'_>,
        inode: u64,
        _handle: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyData,
    ) {
        let Ok(offset) = u64::try_from(offset) else {
            reply.error(libc::EINVAL);
            return;
        };

        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };
        let mut output = vec![0; size as usize];

        match self.filesystem.read(id, offset, &mut output) {
            Ok(count) => reply.data(&output[..count]),
            Err(error) => reply.error(errno(error)),
        }
    }

    fn write(
        &mut self,
        _request: &Request<'_>,
        inode: u64,
        _handle: u64,
        offset: i64,
        data: &[u8],
        _write_flags: u32,
        flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyWrite,
    ) {
        let Ok(offset) = u64::try_from(offset) else {
            reply.error(libc::EINVAL);
            return;
        };

        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.write_file(id, offset, data, flags) {
            Ok(count) => reply.written(count as u32),
            Err(error) => reply.error(error),
        }
    }

    fn create(
        &mut self,
        request: &Request<'_>,
        parent: u64,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _flags: i32,
        reply: ReplyCreate,
    ) {
        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        let id = match self.create_node(parent, name, InodeKind::File) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.attributes(id, request) {
            Ok(attributes) => {
                increment(&mut self.handles, id);
                reply.created(&TTL, &attributes, 0, attributes.ino, 0);
            }
            Err(error) => reply.error(error),
        }
    }

    fn mkdir(
        &mut self,
        request: &Request<'_>,
        parent: u64,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        reply: ReplyEntry,
    ) {
        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        let id = match self.create_node(parent, name, InodeKind::Directory) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.attributes(id, request) {
            Ok(attributes) => {
                reply.entry(&TTL, &attributes, 0);
            }
            Err(error) => reply.error(error),
        }
    }

    fn unlink(&mut self, _request: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.remove_node(parent, name, InodeKind::File) {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(error),
        }
    }

    fn rmdir(&mut self, _request: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.remove_node(parent, name, InodeKind::Directory) {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(error),
        }
    }

    fn rename(
        &mut self,
        _request: &Request<'_>,
        parent: u64,
        name: &OsStr,
        new_parent: u64,
        new_name: &OsStr,
        flags: u32,
        reply: ReplyEmpty,
    ) {
        let parent = match self.to_ito(parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };
        let destination = match self.to_ito(new_parent) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.rename_node(parent, name, destination, new_name, flags) {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(error),
        }
    }

    fn opendir(&mut self, _request: &Request<'_>, inode: u64, _flags: i32, reply: ReplyOpen) {
        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        match self.filesystem.inode(id) {
            Ok(inode) if inode.kind() == InodeKind::Directory => {
                increment(&mut self.handles, id);
                reply.opened(self.identify_inode(id), 0);
            }
            Ok(_) => reply.error(libc::ENOTDIR),
            Err(error) => reply.error(errno(error)),
        }
    }

    fn releasedir(
        &mut self,
        _request: &Request<'_>,
        inode: u64,
        _handle: u64,
        _flags: i32,
        reply: ReplyEmpty,
    ) {
        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };
        decrement(&mut self.handles, id, 1);
        reply.ok();
    }

    fn readdir(
        &mut self,
        _request: &Request<'_>,
        inode: u64,
        _handle: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let Ok(offset) = usize::try_from(offset) else {
            reply.error(libc::EINVAL);
            return;
        };

        let id = match self.to_ito(inode) {
            Ok(id) => id,
            Err(error) => {
                reply.error(error);
                return;
            }
        };

        let count = match self.filesystem.entry_count(id) {
            Ok(count) => count,
            Err(error) => {
                reply.error(errno(error));
                return;
            }
        };

        if offset == 0 && reply.add(inode, 1, FileType::Directory, ".") {
            reply.ok();
            return;
        }

        if offset <= 1 {
            let parent = match self.parent_of(id) {
                Ok(parent) => self.identify_inode(parent),
                Err(error) => {
                    reply.error(error);
                    return;
                }
            };

            if reply.add(parent, 2, FileType::Directory, "..") {
                reply.ok();
                return;
            }
        }

        for index in offset.saturating_sub(2)..count {
            let entry = match self.filesystem.entry(id, index) {
                Ok(Some(entry)) => entry,
                Ok(None) => {
                    reply.error(libc::EIO);
                    return;
                }
                Err(error) => {
                    reply.error(errno(error));
                    return;
                }
            };

            let child = match self.filesystem.inode(entry.id()) {
                Ok(child) => child,
                Err(error) => {
                    reply.error(errno(error));
                    return;
                }
            };

            if reply.add(
                self.identify_inode(entry.id()),
                (index + 3) as i64,
                file_type(child.kind()),
                entry.name(),
            ) {
                break;
            }
        }

        reply.ok();
    }

    fn flush(
        &mut self,
        _request: &Request<'_>,
        _inode: u64,
        _handle: u64,
        _lock_owner: u64,
        reply: ReplyEmpty,
    ) {
        match self.filesystem.flush() {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(errno(error)),
        }
    }

    fn fsync(
        &mut self,
        _request: &Request<'_>,
        _inode: u64,
        _handle: u64,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        match self.filesystem.flush() {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(errno(error)),
        }
    }

    fn fsyncdir(
        &mut self,
        _request: &Request<'_>,
        _inode: u64,
        _handle: u64,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        match self.filesystem.flush() {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(errno(error)),
        }
    }

    fn statfs(&mut self, _request: &Request<'_>, _inode: u64, reply: ReplyStatfs) {
        match self.filesystem.statistics() {
            Ok(statistics) => reply.statfs(
                statistics.total_blocks(),
                statistics.free_blocks(),
                statistics.free_blocks(),
                statistics.inode_blocks() + statistics.free_blocks(),
                statistics.free_blocks(),
                BLOCK_SIZE as u32,
                247,
                BLOCK_SIZE as u32,
            ),
            Err(error) => reply.error(errno(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::identity::ROOT_INODE;
    use super::*;
    use ito::block::Block;
    use ito::filesystem::Filesystem;
    use ito::memory::MemoryDevice;
    use ito::transaction::StagedBlock;

    #[test]
    fn translates_root_inode() {
        let mut blocks: Vec<Block> = vec![[0; BLOCK_SIZE]; 32];

        let mut slots = [const { StagedBlock::new() }; 8];

        let filesystem =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let root = filesystem.root();
        let mut adapter = Adapter::new(filesystem);

        assert_eq!(adapter.to_ito(ROOT_INODE), Ok(root));
        assert_eq!(adapter.identify_inode(root), ROOT_INODE);
    }

    #[test]
    fn translates_file_types() {
        assert_eq!(file_type(InodeKind::File), FileType::RegularFile);

        assert_eq!(file_type(InodeKind::Directory), FileType::Directory);
    }

    #[test]
    fn translates_filesystem_errors() {
        type Error = FilesystemError<TransactionError<()>>;

        assert_eq!(errno(Error::NotFound), libc::ENOENT);
        assert_eq!(errno(Error::NotADirectory), libc::ENOTDIR);
        assert_eq!(errno(Error::NotAFile), libc::EISDIR);
        assert_eq!(errno(Error::FileTooLarge), libc::EFBIG);

        assert_eq!(
            errno(Error::Allocator(AllocatorError::OutOfSpace)),
            libc::ENOSPC
        );

        assert_eq!(
            errno(Error::Device(TransactionError::CapacityExceeded)),
            libc::E2BIG
        );
    }

    #[test]
    fn resolves_directory_parent() {
        let mut blocks: Vec<Block> = vec![[0; BLOCK_SIZE]; 32];

        let mut slots = [const { StagedBlock::new() }; 8];

        let mut filesystem =
            Filesystem::format_journaled(MemoryDevice::new(&mut blocks), 8, &mut slots).unwrap();

        let root = filesystem.root();

        let (parent, child) = filesystem
            .transaction(|fs| {
                let parent = fs.create_entry(root, "parent", InodeKind::Directory)?;

                let child = fs.create_entry(parent, "child", InodeKind::Directory)?;

                Ok((parent, child))
            })
            .unwrap();

        let mut adapter = Adapter::new(filesystem);

        assert_eq!(adapter.parent_of(root), Ok(root));
        assert_eq!(adapter.parent_of(parent), Ok(root));
        assert_eq!(adapter.parent_of(child), Ok(parent));
    }

    #[test]
    fn reference_counts_are_removed_at_zero() {
        let mut counts = HashMap::new();

        increment(&mut counts, 5);
        increment(&mut counts, 5);

        assert_eq!(counts.get(&5), Some(&2));

        decrement(&mut counts, 5, 1);

        assert_eq!(counts.get(&5), Some(&1));

        decrement(&mut counts, 5, 1);

        assert!(!counts.contains_key(&5));
    }

    #[test]
    fn forgetting_multiple_references() {
        let mut counts = HashMap::new();

        increment(&mut counts, 5);
        increment(&mut counts, 5);
        increment(&mut counts, 5);

        decrement(&mut counts, 5, 3);

        assert!(counts.is_empty());
    }
}
