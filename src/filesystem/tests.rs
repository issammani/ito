use super::*;
use crate::block::BLOCK_SIZE;
use crate::error::{AllocatorError, SuperblockError};
use crate::inode::InodeKind;
use crate::memory::MemoryDevice;

#[test]
fn formats_filesystem() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    assert_eq!(filesystem.block_count(), 8);
    assert_eq!(filesystem.root(), 2);
}

#[test]
fn creates_root_directory() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let root = filesystem.inode(filesystem.root()).unwrap();

    assert_eq!(root.kind(), InodeKind::Directory);
    assert_eq!(root.size(), 0);
}

#[test]
fn opens_existing_filesystem() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();
    let root = filesystem.inode(filesystem.root()).unwrap();

    assert_eq!(root.kind(), InodeKind::Directory);
    assert_eq!(filesystem.block_count(), 8);
}

#[test]
fn rejects_unformatted_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];

    assert!(matches!(
        Filesystem::open(MemoryDevice::new(&mut blocks)),
        Err(FilesystemError::Superblock(SuperblockError::InvalidMagic))
    ));
}

#[test]
fn rejects_small_device() {
    let mut blocks = [[0; BLOCK_SIZE]; 2];

    assert!(matches!(
        Filesystem::format(MemoryDevice::new(&mut blocks)),
        Err(FilesystemError::Allocator(AllocatorError::DeviceTooSmall))
    ));
}

#[test]
fn rejects_invalid_root() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
    let root = filesystem.root();
    let mut device = filesystem.into_device();

    Inode::new(InodeKind::File)
        .write(&mut device, root)
        .unwrap();

    assert!(matches!(
        Filesystem::open(device),
        Err(FilesystemError::InvalidRoot)
    ));
}

#[test]
fn creates_file() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();
    let inode = filesystem.inode(id).unwrap();

    assert_eq!(inode.kind(), InodeKind::File);
    assert_eq!(inode.size(), 0);
}

#[test]
fn creates_directory() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::Directory).unwrap();
    let inode = filesystem.inode(id).unwrap();

    assert_eq!(inode.kind(), InodeKind::Directory);
    assert_eq!(inode.size(), 0);
}

#[test]
fn creates_distinct_inodes() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let first = filesystem.create(InodeKind::File).unwrap();
    let second = filesystem.create(InodeKind::File).unwrap();

    assert_ne!(first, second);
    assert_ne!(first, filesystem.root());
    assert_ne!(second, filesystem.root());
}

#[test]
fn removes_file() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    filesystem.remove(id).unwrap();

    assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
}

#[test]
fn removes_empty_directory() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::Directory).unwrap();

    filesystem.remove(id).unwrap();

    assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
}

#[test]
fn reuses_removed_inode() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    filesystem.remove(id).unwrap();

    assert_eq!(filesystem.create(InodeKind::File).unwrap(), id);
}

#[test]
fn rejects_root_removal() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    assert_eq!(
        filesystem.remove(filesystem.root()),
        Err(FilesystemError::RemoveRoot)
    );
}

#[test]
fn rejects_nonempty_directory_removal() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::Directory).unwrap();
    let mut inode = filesystem.inode(id).unwrap();

    inode.set_size(1).unwrap();
    inode.write(&mut filesystem.device, id).unwrap();

    assert_eq!(
        filesystem.remove(id),
        Err(FilesystemError::DirectoryNotEmpty)
    );
}

#[test]
fn rejects_missing_inode() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    for id in [0, 1, 3, 8, u64::MAX] {
        assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
    }
}

#[test]
fn rejects_double_removal() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    filesystem.remove(id).unwrap();

    assert_eq!(filesystem.remove(id), Err(FilesystemError::NotFound));
}

#[test]
fn reports_out_of_space() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    filesystem.create(InodeKind::File).unwrap();

    assert_eq!(
        filesystem.create(InodeKind::File),
        Err(FilesystemError::Allocator(AllocatorError::OutOfSpace))
    );
}

#[test]
fn releases_inode_data_blocks() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    let data = filesystem
        .allocator
        .allocate(&mut filesystem.device)
        .unwrap();

    let mut inode = filesystem.inode(id).unwrap();

    inode.set_block(0, Some(data)).unwrap();
    inode.set_size(1).unwrap();
    inode.write(&mut filesystem.device, id).unwrap();

    filesystem.remove(id).unwrap();

    assert!(
        !filesystem
            .allocator
            .is_allocated(&mut filesystem.device, data)
            .unwrap()
    );
}

#[test]
fn rejects_duplicate_block_references() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    let data = filesystem
        .allocator
        .allocate(&mut filesystem.device)
        .unwrap();

    let mut inode = filesystem.inode(id).unwrap();

    inode.set_block(0, Some(data)).unwrap();
    inode.set_block(1, Some(data)).unwrap();
    inode.write(&mut filesystem.device, id).unwrap();

    assert_eq!(
        filesystem.remove(id),
        Err(FilesystemError::InvalidReference)
    );

    assert!(
        filesystem
            .allocator
            .is_allocated(&mut filesystem.device, data)
            .unwrap()
    );
}

#[test]
fn inode_persists_after_reopening() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    filesystem.flush().unwrap();

    let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();

    assert_eq!(filesystem.inode(id).unwrap().kind(), InodeKind::File);
}

#[test]
fn removal_persists_after_reopening() {
    let mut blocks = [[0; BLOCK_SIZE]; 8];
    let mut filesystem = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

    let id = filesystem.create(InodeKind::File).unwrap();

    filesystem.remove(id).unwrap();
    filesystem.flush().unwrap();

    let mut filesystem = Filesystem::open(filesystem.into_device()).unwrap();

    assert_eq!(filesystem.inode(id), Err(FilesystemError::NotFound));
}
