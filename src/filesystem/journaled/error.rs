//! Journaled filesystem initialization errors.

use core::fmt;

use crate::error::{FilesystemError, SuperblockError};
use crate::journal::{JournalError, LayoutError};
use crate::transaction::TransactionError;

/// Errors encountered when formatting or opening a journaled filesystem.
#[derive(Debug)]
pub enum JournaledError<E> {
    Layout(LayoutError),
    Volume(SuperblockError<E>),
    Journal(JournalError<E>),
    Transaction(TransactionError<E>),
    Filesystem(FilesystemError<TransactionError<E>>),
}

impl<E: fmt::Display> fmt::Display for JournaledError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Layout(error) => write!(f, "{error}"),
            Self::Volume(error) => write!(f, "{error}"),
            Self::Journal(error) => write!(f, "{error}"),
            Self::Transaction(error) => write!(f, "{error}"),
            Self::Filesystem(error) => write!(f, "{error}"),
        }
    }
}

impl<E: core::error::Error + 'static> core::error::Error for JournaledError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Layout(error) => Some(error),
            Self::Volume(error) => Some(error),
            Self::Journal(error) => Some(error),
            Self::Transaction(error) => Some(error),
            Self::Filesystem(error) => Some(error),
        }
    }
}
