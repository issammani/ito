//! Transaction errors.

use core::fmt;

use crate::journal::JournalError;

/// Errors encountered during transactional block operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionError<E> {
    Device(E),
    Journal(JournalError<E>),
    InvalidCapacity,
    InvalidAddress,
    AlreadyActive,
    NotActive,
    CapacityExceeded,
    Aborted,
    RecoveryRequired,
}

impl<E: fmt::Display> fmt::Display for TransactionError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(error) => {
                write!(f, "transaction device error: {error}")
            }
            Self::Journal(error) => {
                write!(f, "{error}")
            }
            Self::InvalidCapacity => {
                write!(f, "invalid transaction capacity")
            }
            Self::InvalidAddress => {
                write!(f, "invalid transaction block address")
            }
            Self::AlreadyActive => {
                write!(f, "transaction already active")
            }
            Self::NotActive => {
                write!(f, "no active transaction")
            }
            Self::CapacityExceeded => {
                write!(f, "transaction capacity exceeded")
            }
            Self::Aborted => {
                write!(f, "transaction must be aborted")
            }
            Self::RecoveryRequired => {
                write!(f, "transaction recovery required")
            }
        }
    }
}

impl<E: core::error::Error + 'static> core::error::Error for TransactionError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Device(error) => Some(error),
            Self::Journal(error) => Some(error),
            _ => None,
        }
    }
}

impl<E> From<JournalError<E>> for TransactionError<E> {
    fn from(error: JournalError<E>) -> Self {
        Self::Journal(error)
    }
}
