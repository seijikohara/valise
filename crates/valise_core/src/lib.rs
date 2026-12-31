//! Reads, extracts, and creates archives.
//!
//! All functions with a [`Control`] block, so call them in a background thread. The
//! callback of the control reports the progress in the same thread, at most every
//! 50 ms. A clone of the control cancels the operation with [`Control::cancel`].
//!
//! 1. [`Archive::open`] lists the content. [`Error::PasswordRequired`] means that the
//!    names are encrypted. Ask for the password, and open the archive again.
//! 2. [`Archive::roots`] and [`Entry::children`] describe the tree.
//!    [`Archive::entries`] contains all items for a search. These functions return at once.
//! 3. [`Archive::with_encoding`] shows the names in another encoding. The function
//!    does not read the file again, and all [`EntryId`]s become invalid.
//! 4. [`Archive::read`] returns the start of a file for a preview.
//! 5. [`Archive::conflicts`] finds existing names, and [`Archive::extract`] writes the
//!    items. A [`Trash`] in the options receives the replaced items. For a drag to
//!    another app, extract the items into a temporary folder. After
//!    [`Error::SuspiciousSize`] or [`Error::NotReplaced`], ask the user and set the
//!    option.
//! 6. [`Archive::verify`] finds damaged items, and items with an unsupported method.
//! 7. [`survey`] shows the size and the unsuitable names of a new archive, and
//!    [`create()`] writes it. The [`Trash`] in the options receives a replaced archive.
//! 8. [`Changes`] collect the additions, the new names, and the removals for an archive.
//!    [`Changes::save`] writes them. [`Changes::left_out`] lists the content of the added
//!    folders that stays outside. [`Archive::check_changeable`] tells the reason if the
//!    archive cannot change.
//! 9. [`recover`] cleans up after a crash. Pass the same folder in the options of all
//!    operations.
//!
//! The text of each [`Error`] tells the user what happened and what to do.
//!
//! ```no_run
//! # use std::path::Path;
//! # use valise_core::{Archive, Control, Error, ExtractOptions, OpenOptions, Selection};
//! let control = Control::new(|progress| println!("{:?}", progress.fraction()));
//! let archive = Archive::open(Path::new("a.zip"), &OpenOptions::default(), &control)?;
//! for id in archive.roots() {
//!     println!("{}", archive.entry(*id).name);
//! }
//! let options = ExtractOptions::default();
//! let result = archive.extract(&Selection::All, Path::new("."), &options, &control)?;
//! println!("{:?}", result.items);
//! # Ok::<(), Error>(())
//! ```

#![forbid(unsafe_code)]

mod archive;
mod control;
mod create;
mod edit;
mod encoding;
mod error;
mod extract;
mod files;
mod format;
mod mac_metadata;
mod safety;
mod staging;
mod tree;
mod volumes;

pub use archive::{Archive, DamagedItem, OpenOptions, Preview, Verification};
pub use control::{Control, Progress};
pub use create::{
    CreateFormat, CreateOptions, Creation, DEVELOPER_EXCLUSIONS, LeftOutItem, LeftOutReason, Level,
    MAC_EXCLUSIONS, NameIssue, NameProblem, Survey, create, survey,
};
pub use edit::{Addition, Changes, EditOptions, Saved};
pub use encoding::{NameEncoding, decode_text, detect_encoding};
pub use error::Error;
pub use extract::{
    ConflictPolicy, ExtractOptions, Extraction, RefusedItem, Selection, available_space,
};
pub use files::{ExistingItem, Trash, TrashError, rename_new};
pub use mac_metadata::{AccessLists, MacMetadata};
pub use safety::Refusal;
pub use staging::{Recovery, recover};
pub use tree::{Entry, EntryId, EntryKind};
