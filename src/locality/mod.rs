//! Bounded tracking of relationships between logical blocks.

mod pair;
mod tracker;

pub use pair::{BlockPair, LocalityEntry};
pub use tracker::LocalityTracker;
