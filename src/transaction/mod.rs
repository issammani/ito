//! Bounded physical block transactions.

mod device;
mod error;
mod lifecycle;
mod staging;

pub use device::{TransactionDevice, TransactionState};
pub use error::TransactionError;
pub use staging::StagedBlock;

#[cfg(test)]
mod allocation;
