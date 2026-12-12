//! An adaptive, self-organizing filesystem.
//!
//! Ito adapts the physical representation and placement
//! of data based on its statistical properties and
//! observed access patterns.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(any(feature = "std", test))]
extern crate std;

pub mod access;
pub mod allocator;
pub mod block;
pub mod block_ref;
pub mod classification;
pub mod cost;
pub mod directory;
pub mod encoding;
pub mod entropy;
pub mod error;
pub mod filesystem;
pub mod inode;
pub mod journal;
pub mod locality;
pub mod mapping;
pub mod memory;
pub mod observer;
pub mod optimization;
pub mod packed;
pub mod superblock;
pub mod tracking;
pub mod transaction;
pub mod volume;

#[cfg(feature = "std")]
pub mod file;
