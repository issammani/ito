//! Physical redo journal primitives.

mod checksum;
mod layout;

pub use checksum::checksum;
pub use layout::{JournalLayout, LayoutError, MAX_ENTRIES};
