//! Errors returned by Ito operations.

use core::fmt;

/// Error returned by an in-memory block device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryError {
    /// The requested block is outside the device.
    OutOfBounds,
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfBounds => f.write_str("Block address is out of bounds"),
        }
    }
}

impl core::error::Error for MemoryError {}

/// Error returned when accessing filesystem metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperblockError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The device has insufficient capacity.
    DeviceTooSmall,
    /// The device does not contain an Ito superblock.
    InvalidMagic,
    /// The on-disk format version is unsupported.
    UnsupportedVersion,
    /// The stored block size is unsupported.
    InvalidBlockSize,
    /// The stored block count does not match the device.
    InvalidBlockCount,
}

/// Error returned by the block allocator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocatorError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The device cannot accommodate allocation metadata.
    DeviceTooSmall,
    /// No free blocks remain.
    OutOfSpace,
    /// The requested block is outside the device.
    OutOfBounds,
    /// The requested block is reserved for metadata.
    ReservedBlock,
    /// The requested block is already free.
    AlreadyFree,
}

/// Error returned when accessing an inode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InodeError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// The stored inode kind is invalid.
    InvalidKind,
    /// The logical size exceeds the supported limit.
    InvalidSize,
    /// The requested logical block is out of bounds.
    OutOfBounds,
    /// The stored physical block address is invalid.
    InvalidBlock,
}

/// Error returned by a filesystem operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesystemError<E> {
    /// An underlying storage operation failed.
    Device(E),
    /// A superblock operation failed.
    Superblock(SuperblockError<E>),
    /// A block allocation operation failed.
    Allocator(AllocatorError<E>),
    /// An inode operation failed.
    Inode(InodeError<E>),
    /// The requested inode does not exist.
    NotFound,
    /// The root directory is invalid.
    InvalidRoot,
    /// The root directory cannot be removed.
    RemoveRoot,
    /// The directory is not empty.
    DirectoryNotEmpty,
    /// The inode contains invalid block references.
    InvalidReference,
    /// The requested inode is not a regular file.
    NotAFile,
    /// The requested write exceeds the maximum file size.
    FileTooLarge,
    /// The requested inode is not a directory.
    NotADirectory,
    /// The directory contains invalid data.
    InvalidDirectory,
    /// The directory entry name is invalid.
    InvalidName,
    /// An entry with the same name already exists.
    AlreadyExists,
}

macro_rules! storage_error {
    ($name:ident { $($variant:ident => $message:literal),+ $(,)? }) => {
        impl<E: fmt::Display> fmt::Display for $name<E> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Self::Device(error) => write!(f, "Device error: {error}"),
                    $(Self::$variant => f.write_str($message),)+
                }
            }
        }

        impl<E: core::error::Error + 'static> core::error::Error for $name<E> {
            fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
                match self {
                    Self::Device(error) => Some(error),
                    _ => None,
                }
            }
        }
    };
}

storage_error!(SuperblockError {
    DeviceTooSmall => "Device is too small",
    InvalidMagic => "Invalid filesystem signature",
    UnsupportedVersion => "Unsupported filesystem version",
    InvalidBlockSize => "Invalid block size",
    InvalidBlockCount => "Invalid block count",
});

storage_error!(AllocatorError {
    DeviceTooSmall => "Device is too small",
    OutOfSpace => "No free blocks remain",
    OutOfBounds => "Block address is out of bounds",
    ReservedBlock => "Block is reserved",
    AlreadyFree => "Block is already free",
});

storage_error!(InodeError {
    InvalidKind => "Invalid inode kind",
    InvalidSize => "Invalid inode size",
    OutOfBounds => "Logical block is out of bounds",
    InvalidBlock => "Invalid physical block address",
});

impl<E: fmt::Display> fmt::Display for FilesystemError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(error) => write!(f, "Device error: {error}"),
            Self::Superblock(error) => write!(f, "Superblock error: {error}"),
            Self::Allocator(error) => write!(f, "Allocation error: {error}"),
            Self::Inode(error) => write!(f, "Inode error: {error}"),
            Self::NotFound => f.write_str("Inode not found"),
            Self::InvalidRoot => f.write_str("Invalid root directory"),
            Self::RemoveRoot => f.write_str("Cannot remove root directory"),
            Self::DirectoryNotEmpty => f.write_str("Directory is not empty"),
            Self::InvalidReference => f.write_str("Invalid block reference"),
            Self::NotAFile => f.write_str("Inode is not a regular file"),
            Self::FileTooLarge => f.write_str("Maximum file size exceeded"),
            Self::NotADirectory => f.write_str("Inode is not a directory"),
            Self::InvalidDirectory => f.write_str("Invalid directory data"),
            Self::InvalidName => f.write_str("Invalid directory entry name"),
            Self::AlreadyExists => f.write_str("Directory entry already exists"),
        }
    }
}

impl<E: core::error::Error + 'static> core::error::Error for FilesystemError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Device(error) => Some(error),
            Self::Superblock(error) => Some(error),
            Self::Allocator(error) => Some(error),
            Self::Inode(error) => Some(error),
            _ => None,
        }
    }
}

impl<E> From<SuperblockError<E>> for FilesystemError<E> {
    fn from(error: SuperblockError<E>) -> Self {
        Self::Superblock(error)
    }
}

impl<E> From<AllocatorError<E>> for FilesystemError<E> {
    fn from(error: AllocatorError<E>) -> Self {
        Self::Allocator(error)
    }
}

impl<E> From<InodeError<E>> for FilesystemError<E> {
    fn from(error: InodeError<E>) -> Self {
        Self::Inode(error)
    }
}
