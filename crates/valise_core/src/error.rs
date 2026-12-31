//! The errors of this crate.

use std::{io, path::PathBuf};

use crate::{ExistingItem, LeftOutReason};

/// Explains why a function of this crate failed. The text tells the user what
/// happened, and what to do next.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The content of the file has no known format.
    #[error("“{}” is not an archive that Valise can read", file_name(.0))]
    NotAnArchive(PathBuf),
    /// A part of a split archive does not exist.
    #[error(
        "“{}” is missing. Put all parts of the archive into the same folder, and try again",
        file_name(.0)
    )]
    MissingPart(PathBuf),
    /// The content is encrypted, and the caller passed no password.
    #[error("The archive is encrypted. Enter the password")]
    PasswordRequired,
    /// The password does not match.
    #[error("The password is wrong. Enter another password")]
    WrongPassword,
    /// The archive or the request needs a function that Valise does not contain.
    #[error("{0}")]
    Unsupported(String),
    /// The content of the archive is invalid.
    #[error(
        "{} is damaged: {reason}. Get a new copy of the archive",
        .item.as_ref().map_or_else(|| "The archive".to_owned(), |item| format!("“{item}”"))
    )]
    Damaged {
        /// The path of the item in the archive. `None` means the archive itself.
        item: Option<String>,
        /// The explanation of the decoder.
        reason: String,
    },
    /// Another program changed the file after [`crate::Archive::open`].
    #[error("“{}” changed. Open the archive again", file_name(.0))]
    Changed(PathBuf),
    /// The archive has more items than Valise can show.
    #[error(
        "The archive contains more than {} items",
        crate::tree::MAXIMUM_ENTRIES
    )]
    TooManyItems,
    /// The names in the archive need more memory than Valise uses for them.
    #[error(
        "The archive contains more than {} MB of names",
        crate::format::MAXIMUM_TEXT as u64 / MEGABYTE
    )]
    TooMuchText,
    /// The content is much larger than the archive. A decompression bomb has this
    /// property.
    #[error(
        "The content is more than {} times larger than the archive. The archive could be a trap \
         that fills the disk. Extract it only if you trust its source",
        crate::extract::MAXIMUM_RATIO
    )]
    SuspiciousSize,
    /// The volume of the destination is too small.
    #[error(
        "The disk has too little free space. The operation needs {} MB, and {} MB are available. \
         Delete some files, or select another folder",
        needed.div_ceil(MEGABYTE),
        available / MEGABYTE
    )]
    NotEnoughSpace {
        /// The size of the content in bytes, together with the space that stays free.
        needed: u64,
        /// The free space in bytes.
        available: u64,
    },
    /// The selection contains no item that Valise can extract.
    #[error("There is nothing to extract")]
    NothingToExtract,
    /// There is no file for a new archive.
    #[error("There is nothing to compress. All files are missing or excluded")]
    NothingToCompress,
    /// A file with the name of the new archive exists.
    #[error("“{}” already exists. Select another name", file_name(.0))]
    AlreadyExists(PathBuf),
    /// The new archive would replace a file that is a part of its content. The file is
    /// unchanged.
    #[error(
        "The new archive cannot replace “{}”, because this file is one of the files to \
         compress. Select another name or another folder",
        file_name(.0)
    )]
    ReplacesSource(PathBuf),
    /// The archive itself, or a folder with the archive, has the name of a new item. The
    /// item is unchanged.
    #[error(
        "Valise did not replace “{}”, because the item is or contains the archive. Extract the \
         archive again, and select “Keep both” or another folder",
        file_name(.0)
    )]
    ReplacesArchive(PathBuf),
    /// The volume of an existing item has no Trash, so the operation did not replace the
    /// item. The user can allow Valise to delete the items permanently.
    #[error(
        "Valise did not replace {}, because the Trash is not available: {reason} Try again, and \
         keep the existing items",
        match items.as_slice() {
            [item] => format!("“{}”", file_name(item.path())),
            items => format!("{} items", items.len()),
        }
    )]
    NotReplaced {
        /// The existing items. They are unchanged.
        items: Vec<ExistingItem>,
        /// The explanation of the operating system as a sentence.
        reason: String,
    },
    /// The volume of an existing item has no Trash, and Valise cannot read the whole item. The
    /// user cannot allow the deletion of unknown content, so the item stays.
    #[error(
        "Valise did not replace “{}”, because the Trash is not available and Valise cannot read \
         “{}”: {reason} Correct the permissions, or keep the existing items. Then try again",
        file_name(.item),
        file_name(.path)
    )]
    NotExamined {
        /// The existing item. It is unchanged.
        item: PathBuf,
        /// The part of the item that Valise cannot read.
        path: PathBuf,
        /// The explanation of the operating system as a sentence.
        reason: String,
    },
    /// The volume of an existing item has no Trash, and a part of the item disappeared twice while
    /// Valise read the item. The item stays, because its content is unknown.
    #[error(
        "Valise did not replace “{}”, because the Trash is not available. Another application \
         changes the item. Try again",
        file_name(.0)
    )]
    KeepsChanging(PathBuf),
    /// An existing item did not move to the Trash of its volume, so the operation did not
    /// replace it.
    #[error(
        "Valise did not replace {}, because the move to the Trash failed: {reason} Correct the \
         cause, and try again",
        match paths.as_slice() {
            [path] => format!("“{}”", file_name(path)),
            paths => format!("{} items", paths.len()),
        }
    )]
    TrashFailed {
        /// The existing items. They are unchanged.
        paths: Vec<PathBuf>,
        /// The explanation of the operating system as a sentence.
        reason: String,
    },
    /// A name for an item of an archive is not possible.
    #[error(
        "“{0}” is not a possible name. Enter a name without “/” and “\\” that is not longer than \
         255 characters"
    )]
    InvalidName(String),
    /// An archive cannot contain a new item, so the changes did not start.
    #[error(
        "Valise did not change the archive, because it cannot add “{}”: {reason}. Correct the \
         cause, or remove the item from the changes. Then save again",
        file_name(.path)
    )]
    NotAdded {
        /// The path on the disk.
        path: PathBuf,
        /// The reason that the archive cannot contain the item.
        reason: LeftOutReason,
    },
    /// The changes remove all items of an archive.
    #[error(
        "The changes remove all items. Keep at least one item, or move the archive to the Trash in \
         the Finder"
    )]
    NothingRemains,
    /// The check of a changed archive found an error, so the old archive stays.
    #[error(
        "Valise did not change the archive. {}",
        .item.as_ref().map_or_else(
            || format!("The changed copy is not correct: {reason} Try again"),
            |item| format!("The copy of “{item}” is not correct: {reason} Try again"),
        )
    )]
    NotSaved {
        /// The path of the wrong item in the archive. `None` means the archive itself.
        item: Option<String>,
        /// The explanation of the decoder as a sentence.
        reason: String,
    },
    /// The user canceled the operation.
    #[error("The operation was canceled")]
    Canceled,
    /// The operating system rejected the access to a file.
    #[error("“{}”: {source}", .path.display())]
    File {
        /// The file or the folder.
        path: PathBuf,
        /// The explanation of the operating system.
        source: io::Error,
    },
}

impl Error {
    /// Creates a function for `map_err` that adds the path to an error.
    pub(crate) fn file(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::File {
            path: path.into(),
            source,
        }
    }

    /// Creates an error about the content of the archive.
    pub(crate) fn damaged(reason: impl Into<String>) -> Self {
        Self::Damaged {
            item: None,
            reason: reason.into(),
        }
    }

    /// Creates an error about an encryption that no decoder supports.
    pub(crate) fn unsupported_encryption() -> Self {
        Self::Unsupported(
            "Valise does not support the encryption of this archive. Extract it with the program \
             that created it"
                .to_owned(),
        )
    }

    /// Adds the path of the item to an error about the content.
    pub(crate) fn in_item(self, path: impl FnOnce() -> String) -> Self {
        match self {
            Self::Damaged { item: None, reason } => Self::Damaged {
                item: Some(path()),
                reason,
            },
            error => error,
        }
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Returns the text with a full stop at the end.
pub(crate) fn sentence(text: &str) -> String {
    format!("{}.", text.trim_end_matches(['.', '。']))
}

/// The unit of a size in the Finder, in bytes.
const MEGABYTE: u64 = 1_000_000;
