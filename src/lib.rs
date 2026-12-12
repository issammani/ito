//! An adaptive, self-organizing filesystem.
//!
//! Ito adapts the physical representation and placement
//! of data based on its statistical properties and
//! observed access patterns.

#![no_std]
#![forbid(unsafe_code)]

pub mod block;
pub mod memory;
