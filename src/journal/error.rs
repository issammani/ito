//! Journal errors.

use core::fmt;

/// Errors encountered during journal operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalError<E> {
    Device(E),
    InvalidLayout,
    InvalidControl,
    InvalidDescriptor,
    InvalidTarget,
    DuplicateTarget,
    InvalidPayload,
    InvalidEntryCount,
    PendingTransaction,
}

impl<E: fmt::Display> fmt::Display for JournalError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(error) => {
                write!(f, "journal device error: {error}")
            }
            Self::InvalidLayout => {
                write!(f, "invalid journal layout")
            }
            Self::InvalidControl => {
                write!(f, "invalid journal control block")
            }
            Self::InvalidDescriptor => {
                write!(f, "invalid journal descriptor")
            }
            Self::InvalidTarget => {
                write!(f, "invalid journal destination")
            }
            Self::DuplicateTarget => {
                write!(f, "duplicate journal destination")
            }
            Self::InvalidPayload => {
                write!(f, "invalid journal payload")
            }
            Self::InvalidEntryCount => {
                write!(f, "invalid journal entry count")
            }
            Self::PendingTransaction => {
                write!(f, "journal contains a pending transaction")
            }
        }
    }
}

impl<E: core::error::Error + 'static> core::error::Error for JournalError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Device(error) => Some(error),
            _ => None,
        }
    }
}
