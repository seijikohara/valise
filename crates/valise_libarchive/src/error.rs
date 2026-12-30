//! The errors of this crate.

use std::{ffi::CStr, io};

use crate::ffi::{self, ARCHIVE_FATAL, Archive};

/// Explains why libarchive could not continue.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The stream of the caller returned an error.
    #[error(transparent)]
    Io(io::Error),
    /// libarchive rejected the data.
    #[error("{message}")]
    Archive {
        /// The explanation of libarchive.
        message: String,
        /// Whether the reader cannot continue with the next entry.
        is_fatal: bool,
    },
}

impl Error {
    /// Reads the explanation of the last failure.
    pub(crate) fn last(archive: *mut Archive, code: i32) -> Self {
        // SAFETY: The caller passes an archive that is not freed.
        let message = unsafe { ffi::archive_error_string(archive) };
        let message = if message.is_null() {
            "the data has an unknown problem".to_owned()
        } else {
            // SAFETY: libarchive returns a text with a zero byte at the end. The
            // text stays valid until the next call with this archive.
            unsafe { CStr::from_ptr(message) }
                .to_string_lossy()
                .into_owned()
        };
        Self::Archive {
            message,
            is_fatal: code <= ARCHIVE_FATAL,
        }
    }
}
