//! Translation between FUSE requests and Ito operations.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::time::{Duration, UNIX_EPOCH};

use fuser::{
    FileAttr, FileType, Filesystem, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry, ReplyOpen,
    ReplyStatfs, Request,
};

use ito::block::{BLOCK_SIZE, BlockDevice};
use ito::error::FilesystemError;
use ito::filesystem::JournaledFilesystem;
use ito::inode::{InodeId, InodeKind};
use ito::transaction::TransactionError;

const ROOT_INODE: u64 = 1;
const TTL: Duration = Duration::ZERO;

pub struct Adapter<'a, D: BlockDevice> {
    filesystem: JournaledFilesystem<'a, D>,
}

impl<'a, D: BlockDevice> Adapter<'a, D> {
    pub fn new(filesystem: JournaledFilesystem<'a, D>) -> Self {
        Self { filesystem }
    }

    fn to_ito(&self, inode: u64) -> InodeId {
        if inode == ROOT_INODE {
            self.filesystem.root()
        } else {
            inode
        }
    }

    fn to_fuse(&self, inode: InodeId) -> u64 {
        if inode == self.filesystem.root() {
            ROOT_INODE
        } else {
            inode
        }
    }

    fn attributes(&mut self, id: InodeId, request: &Request<'_>) -> Result<FileAttr, i32> {
        let inode = self.filesystem.inode(id).map_err(errno)?;
        let kind = file_type(inode.kind());

        Ok(FileAttr {
            ino: self.to_fuse(id),
            size: inode.size(),
            blocks: inode.size().div_ceil(512),
            atime: UNIX_EPOCH,
            mtime: UNIX_EPOCH,
            ctime: UNIX_EPOCH,
            crtime: UNIX_EPOCH,
            kind,
            perm: match kind {
                FileType::Directory => 0o555,
                _ => 0o444,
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
        _ => libc::EIO,
    }
}

impl<D: BlockDevice> Filesystem for Adapter<'_, D> {
    fn lookup(&mut self, request: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str() else {
            reply.error(libc::EINVAL);
            return;
        };

        let parent = self.to_ito(parent);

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
            Ok(attributes) => reply.entry(&TTL, &attributes, 0),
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
        let id = self.to_ito(inode);

        match self.attributes(id, request) {
            Ok(attributes) => reply.attr(&TTL, &attributes),
            Err(error) => reply.error(error),
        }
    }

    fn open(&mut self, _request: &Request<'_>, inode: u64, flags: i32, reply: ReplyOpen) {
        if flags & libc::O_ACCMODE != libc::O_RDONLY {
            reply.error(libc::EROFS);
            return;
        }

        let id = self.to_ito(inode);

        match self.filesystem.inode(id) {
            Ok(inode) if inode.kind() == InodeKind::File => {
                reply.opened(0, 0);
            }
            Ok(_) => reply.error(libc::EISDIR),
            Err(error) => reply.error(errno(error)),
        }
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

        let id = self.to_ito(inode);
        let mut output = vec![0; size as usize];

        match self.filesystem.read(id, offset, &mut output) {
            Ok(count) => reply.data(&output[..count]),
            Err(error) => reply.error(errno(error)),
        }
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

        let id = self.to_ito(inode);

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
                Ok(parent) => self.to_fuse(parent),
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
                self.to_fuse(entry.id()),
                (index + 3) as i64,
                file_type(child.kind()),
                entry.name(),
            ) {
                break;
            }
        }

        reply.ok();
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
        let adapter = Adapter::new(filesystem);

        assert_eq!(adapter.to_ito(ROOT_INODE), root);
        assert_eq!(adapter.to_fuse(root), ROOT_INODE);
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
}
