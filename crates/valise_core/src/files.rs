//! Moves and names files.

use std::{
    fmt,
    fs::{self, File, FileTimes, Metadata},
    io,
    os::{macos::fs::FileTimesExt as _, unix::fs::MetadataExt as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use rustix::{
    fs::{CWD, RenameFlags, XattrFlags, getxattr, listxattr, setxattr},
    io::Errno,
};
use unicode_normalization::UnicodeNormalization as _;

use crate::{Error, error::sentence, staging::Staging};

/// The extended attribute of a file from the internet.
const QUARANTINE: &[u8] = b"com.apple.quarantine";
/// The first size of the buffer for an extended attribute, in bytes. Most ones are smaller.
const ATTRIBUTE_BUFFER: usize = 4096;

/// Moves an item to the trash. This crate calls no function of macOS, so the caller
/// passes it.
#[derive(Clone)]
pub struct Trash(Arc<TrashFunction>);

type TrashFunction = dyn Fn(&Path) -> Result<(), TrashError> + Send + Sync;

/// The reason why an item did not move to the trash. The text is an explanation for the
/// user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashError {
    /// The volume of the item has no trash. The caller can only delete the item.
    Missing(String),
    /// The volume can have a trash, but the move failed.
    Failed(String),
}

impl Trash {
    /// Creates a trash from a function. The function can run in any thread. It returns
    /// an error if the item stays in its place.
    pub fn new(
        move_to_trash: impl Fn(&Path) -> Result<(), TrashError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(move_to_trash))
    }
}

impl fmt::Debug for Trash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Trash").finish_non_exhaustive()
    }
}

/// Two values are equal if one is a clone of the other.
impl PartialEq for Trash {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Trash {}

/// An existing item that an operation can delete, in the state that the user knows. Another
/// item with the same path is not equal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingItem {
    path: PathBuf,
    identity: (u64, u64),
    size: u64,
    /// The time of the last change in seconds and nanoseconds.
    modified: (i64, i64),
}

impl ExistingItem {
    /// Describes the item at `place`, whose path is usually `path`.
    fn new(path: PathBuf, place: &Path) -> io::Result<Self> {
        let metadata = place.symlink_metadata()?;
        Ok(Self {
            path,
            identity: identity(&metadata),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        })
    }

    /// Returns the path of the item.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Moves files, and moves all of them back unless the caller calls
/// [`Self::finish`].
pub struct Moves<'a> {
    /// The folder for the files that the new ones replace.
    staging: &'a mut Staging,
    /// The old and the new path of each file.
    moves: Vec<(PathBuf, PathBuf)>,
    /// The replaced files, and their new paths.
    replaced: Vec<(ExistingItem, PathBuf)>,
}

impl<'a> Moves<'a> {
    pub fn new(staging: &'a mut Staging) -> Self {
        Self {
            staging,
            moves: Vec::new(),
            replaced: Vec::new(),
        }
    }

    /// Moves a file without replacing another one.
    pub fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        rename_new(from, to)?;
        self.moves.push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    /// Moves an existing item into the hidden folder, and returns its new path. All items
    /// must come from the same folder, so their names are different.
    pub fn put_aside(&mut self, path: &Path) -> io::Result<PathBuf> {
        if self.replaced.is_empty() {
            self.staging.save_record();
        }
        let folder = self.staging.replaced_folder();
        fs::create_dir_all(&folder)?;
        // The item gets the same name again if it moves back.
        let path = stored_path(path);
        let place = folder.join(path.file_name().unwrap_or_default());
        self.rename(&path, &place)?;
        let item = ExistingItem::new(path, &place)?;
        self.replaced.push((item, place.clone()));
        Ok(place)
    }

    /// Returns whether [`Self::put_aside`] moved an item.
    pub fn has_replaced(&self) -> bool {
        !self.replaced.is_empty()
    }

    /// Moves the items from [`Self::put_aside`] to the trash. One call moves all of
    /// them, so an error concerns all items.
    ///
    /// If the volume has no trash, and `may_delete` contains all items, they stay in the
    /// hidden folder. The end of the hidden folder deletes them.
    pub fn trash_replaced(
        &self,
        trash: Option<&Trash>,
        may_delete: &[ExistingItem],
    ) -> Result<(), Error> {
        let item = match self.replaced.as_slice() {
            [] => return Ok(()),
            [(_, only)] => only,
            _ => &self.staging.replaced_folder(),
        };
        let result = trash
            .ok_or_else(|| TrashError::Missing("There is no trash.".to_owned()))
            .and_then(|trash| (trash.0)(item));
        let items = self.replaced.iter().map(|(item, _)| item);
        match result {
            Ok(()) => Ok(()),
            Err(TrashError::Missing(_)) if items.clone().all(|item| may_delete.contains(item)) => {
                Ok(())
            }
            Err(TrashError::Missing(reason)) => Err(Error::NotReplaced {
                items: items.cloned().collect(),
                reason: sentence(&reason),
            }),
            Err(TrashError::Failed(reason)) => Err(Error::TrashFailed {
                paths: items.map(|item| item.path.clone()).collect(),
                reason: sentence(&reason),
            }),
        }
    }

    pub fn finish(mut self) {
        self.moves.clear();
    }
}

impl Drop for Moves<'_> {
    fn drop(&mut self) {
        for (from, to) in self.moves.drain(..).rev() {
            if let Err(error) = rename_new(&to, &from) {
                // The hidden folder contains a file of the user.
                self.staging.keep();
                log::error!("cannot move {} back: {error}", to.display());
            }
        }
    }
}

/// Gives a file the extended attributes, the creation date, and the permissions of another
/// one. The attributes contain the Finder tags, and also the note that the file comes from
/// the internet.
pub fn copy_attributes(from: &Path, to: &Path) -> Result<(), Error> {
    let metadata = from.metadata().map_err(Error::file(from))?;
    copy_extended_attributes(from, to)?;
    copy_creation_date(&metadata, to);
    // A file without the permission to write accepts no attributes, so this step is the last.
    fs::set_permissions(to, metadata.permissions()).map_err(Error::file(to))
}

fn copy_extended_attributes(from: &Path, to: &Path) -> Result<(), Error> {
    let mut names = Vec::new();
    // Some volumes have no extended attributes.
    if read_all(&mut names, |buffer| listxattr(from, buffer)).is_err() {
        return Ok(());
    }
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let mut value = Vec::new();
        let result = read_all(&mut value, |buffer| getxattr(from, name, buffer))
            .and_then(|()| setxattr(to, name, &value, XattrFlags::empty()));
        match result {
            // The extraction would no longer mark the files.
            Err(error) if name == QUARANTINE => return Err(Error::file(to)(error.into())),
            // macOS writes some attributes only itself.
            Err(error) => log::info!("cannot copy an attribute: {error}"),
            Ok(()) => {}
        }
    }
    Ok(())
}

fn copy_creation_date(metadata: &Metadata, to: &Path) {
    // Some volumes have no creation dates.
    let Ok(created) = metadata.created() else {
        return;
    };
    let times = FileTimes::new().set_created(created);
    if let Err(error) = File::open(to).and_then(|file| file.set_times(times)) {
        log::info!("cannot copy the creation date: {error}");
    }
}

/// Calls `read` with a larger buffer until the whole value fits.
fn read_all(
    value: &mut Vec<u8>,
    mut read: impl FnMut(&mut [u8]) -> rustix::io::Result<usize>,
) -> rustix::io::Result<()> {
    value.resize(ATTRIBUTE_BUFFER, 0);
    loop {
        match read(value) {
            Err(Errno::RANGE) => value.resize(value.len() * 2, 0),
            result => {
                value.truncate(result?);
                return Ok(());
            }
        }
    }
}

/// Moves an item on the same volume without replacing another one.
///
/// # Errors
///
/// Returns [`io::ErrorKind::AlreadyExists`] if `to` exists, or the error of macOS.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some file systems, such as network volumes, do not support the flag.
        Err(Errno::NOTSUP | Errno::INVAL) if !exists(to) => fs::rename(from, to),
        Err(Errno::NOTSUP | Errno::INVAL) => Err(io::ErrorKind::AlreadyExists.into()),
        result => Ok(result?),
    }
}

/// Returns whether a path exists. A link without a target also exists.
pub fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Returns `path` with the name that the disk stores. A path with the name "D" also
/// finds the item "d". A link keeps the name in `path`.
fn stored_path(path: &Path) -> PathBuf {
    let is_link = path.symlink_metadata().is_ok_and(|item| item.is_symlink());
    let real = if is_link {
        None
    } else {
        path.canonicalize().ok()
    };
    let simplify = |path: &Path| {
        let name = path.file_name()?.to_str()?;
        Some(name.to_lowercase().nfc().collect::<String>())
    };
    match real {
        // A file with several hard links can have another real path.
        Some(real) if simplify(&real).is_some() && simplify(&real) == simplify(path) => {
            path.with_file_name(real.file_name().unwrap_or_default())
        }
        _ => path.to_owned(),
    }
}

/// Returns the numbers that identify a file, also under another name.
pub fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// Creates an item with `create`. Tries the names "a 2", "a 3", and so on while the
/// name exists. The disk decides which names are equal, for example "A" and "a".
pub fn create_unique<T>(
    path: &Path,
    is_folder: bool,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(T, PathBuf)> {
    let mut candidate = path.to_owned();
    let mut number = 2;
    loop {
        match create(&candidate) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                candidate = numbered(path, number, is_folder);
                number += 1;
            }
            result => return result.map(|value| (value, candidate)),
        }
    }
}

/// Returns `path` with a number, such as "a 2.txt".
pub fn numbered(path: &Path, number: usize, is_folder: bool) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // The dot in the name of a folder does not start an extension.
    let split = match name.rfind('.') {
        Some(index) if index > 0 && !is_folder => index,
        _ => name.len(),
    };
    let (stem, extension) = name.split_at(split);
    path.with_file_name(format!("{stem} {number}{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_number_before_the_extension() {
        let numbered = |name: &str, is_folder| {
            let path = numbered(&Path::new("d").join(name), 2, is_folder);
            path.to_str().unwrap().to_owned()
        };
        assert_eq!(numbered("a.txt", false), "d/a 2.txt");
        assert_eq!(numbered("a.txt", true), "d/a.txt 2");
        assert_eq!(numbered("a", false), "d/a 2");
        assert_eq!(numbered(".profile", false), "d/.profile 2");
    }

    #[test]
    fn an_unfinished_move_has_no_effect() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        fs::write(path("old"), "old").unwrap();
        let mut staging = Staging::new(folder.path(), None).unwrap();
        fs::write(staging.path().join("new"), "new").unwrap();
        let new = staging.path().join("new");

        let mut moves = Moves::new(&mut staging);
        let error = moves.rename(&new, &path("old")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        moves.put_aside(&path("old")).unwrap();
        moves.rename(&new, &path("old")).unwrap();
        assert_eq!(fs::read(path("old")).unwrap(), b"new");
        drop(moves);
        assert_eq!(fs::read(path("old")).unwrap(), b"old");

        let mut moves = Moves::new(&mut staging);
        moves.put_aside(&path("old")).unwrap();
        moves.rename(&new, &path("old")).unwrap();
        moves.finish();
        drop(staging);
        assert_eq!(fs::read(path("old")).unwrap(), b"new");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
