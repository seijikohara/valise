//! Moves and names files.

use std::{
    fmt,
    fs::{self, File, FileTimes, Metadata},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io,
    os::{macos::fs::FileTimesExt as _, unix::fs::MetadataExt as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use rustix::{
    fs::{CWD, RenameFlags, XattrFlags, getxattr, listxattr, setxattr},
    io::{Errno, retry_on_intr},
};
use unicode_normalization::UnicodeNormalization as _;

use crate::{Control, Error, error::sentence, staging::Staging};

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
    /// The result of [`summarize`] for a folder.
    content: Option<u64>,
}

impl ExistingItem {
    /// Describes the item at `place`, whose path is usually `path`. A folder with many items
    /// needs some time.
    ///
    /// The status change time of the item itself is no part of the value, because each move
    /// changes it. A move does not change the time of the items inside a folder.
    fn new(path: &Path, place: &Path, control: &Control) -> Result<Self, Error> {
        let not_examined = |part: &Path, error: &io::Error| {
            if error.kind() == io::ErrorKind::NotFound {
                return Error::KeepsChanging(path.to_owned());
            }
            Error::NotExamined {
                item: path.to_owned(),
                // An empty part would add a slash.
                path: path.components().chain(part.components()).collect(),
                reason: sentence(&error.to_string()),
            }
        };
        let metadata = place
            .symlink_metadata()
            .map_err(|error| not_examined(Path::new(""), &error))?;
        let content = if metadata.is_dir() {
            Some(summarize(place, &not_examined, control)?)
        } else {
            None
        };
        Ok(Self {
            path: path.to_owned(),
            identity: identity(&metadata),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            content,
        })
    }

    /// Returns the path of the item.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Calls `examine` a second time if a part of the item disappeared during the first call.
/// Another program can delete a temporary file in a folder at any time.
fn try_again<T>(mut examine: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    match examine() {
        Err(Error::KeepsChanging(_)) => examine(),
        result => result,
    }
}

/// Returns a hash of the paths and the attributes of all items in a folder. Two results are
/// different if an item changed, or if an item is new, missing, or renamed. The function
/// follows no link, and reads no file. `fail` creates the error about a part of the folder.
fn summarize(
    folder: &Path,
    fail: &dyn Fn(&Path, &io::Error) -> Error,
    control: &Control,
) -> Result<u64, Error> {
    let mut summary = DefaultHasher::new();
    let mut rest = vec![PathBuf::new()];
    while let Some(parent) = rest.pop() {
        let fail = |error: io::Error| fail(&parent, &error);
        let mut items = Vec::new();
        for item in fs::read_dir(folder.join(&parent)).map_err(fail)? {
            control.check()?;
            let item = item.map_err(fail)?;
            items.push((item.file_name(), item.metadata().map_err(fail)?));
        }
        // The disk returns the items in any order.
        items.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        for (name, metadata) in items {
            let path = parent.join(name);
            path.as_os_str().hash(&mut summary);
            // The mode contains the type of the item.
            metadata.mode().hash(&mut summary);
            identity(&metadata).hash(&mut summary);
            metadata.len().hash(&mut summary);
            (metadata.mtime(), metadata.mtime_nsec()).hash(&mut summary);
            // A program can set the other time, for example to keep it during a change.
            (metadata.ctime(), metadata.ctime_nsec()).hash(&mut summary);
            if metadata.is_dir() {
                rest.push(path);
            }
        }
    }
    Ok(summary.finish())
}

/// Moves files, and moves all of them back unless the caller calls
/// [`Self::finish`].
pub struct Moves<'a> {
    /// The folder for the files that the new ones replace.
    staging: &'a mut Staging,
    /// The old and the new path of each file.
    moves: Vec<(PathBuf, PathBuf)>,
    /// The old and the new path of each replaced file.
    replaced: Vec<(PathBuf, PathBuf)>,
    /// Cancels the check of the replaced files.
    control: &'a Control,
}

impl<'a> Moves<'a> {
    pub fn new(staging: &'a mut Staging, control: &'a Control) -> Self {
        Self {
            staging,
            moves: Vec::new(),
            replaced: Vec::new(),
            control,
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
        self.replaced.push((path, place.clone()));
        Ok(place)
    }

    /// Returns whether [`Self::put_aside`] moved an item.
    pub fn has_replaced(&self) -> bool {
        !self.replaced.is_empty()
    }

    /// Moves the items from [`Self::put_aside`] to the trash. One call moves all of
    /// them, so an error concerns all items.
    ///
    /// If the volume has no trash, and `may_delete` contains all items in their current state,
    /// they stay in the hidden folder. [`Self::finish`] deletes them, so call it at once.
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
        match result {
            Ok(()) => Ok(()),
            Err(TrashError::Missing(reason)) => {
                let items = self.replaced.iter();
                let items = items
                    .map(|(path, place)| try_again(|| ExistingItem::new(path, place, self.control)))
                    .collect::<Result<Vec<_>, _>>()?;
                if items.iter().all(|item| may_delete.contains(item)) {
                    return Ok(());
                }
                Err(Error::NotReplaced {
                    items,
                    reason: sentence(&reason),
                })
            }
            Err(TrashError::Failed(reason)) => Err(Error::TrashFailed {
                paths: self.replaced.iter().map(|(path, _)| path.clone()).collect(),
                reason: sentence(&reason),
            }),
        }
    }

    /// Keeps all files at their new paths, and deletes the replaced files that are not in the
    /// trash.
    pub fn finish(mut self) {
        self.moves.clear();
        if self.has_replaced()
            && let Err(error) = fs::remove_dir_all(self.staging.replaced_folder())
            && error.kind() != io::ErrorKind::NotFound
        {
            // The end of the hidden folder tries it again.
            log::warn!("a replaced item remains: {error}");
        }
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

/// Waits until the disk contains the data of a file.
pub fn sync(file: &File) -> io::Result<()> {
    flush(
        || file.sync_all(),
        || retry_on_intr(|| rustix::fs::fsync(file)),
    )
}

/// Calls `full`, which also empties the memory of the disk. Some file systems have no such
/// function, for example SMB with many servers. Then the function calls `ordinary`.
fn flush(
    full: impl FnOnce() -> io::Result<()>,
    ordinary: impl FnOnce() -> Result<(), Errno>,
) -> io::Result<()> {
    match full() {
        // The file system of WebDAV returns `NOTTY`.
        Err(error)
            if is_unsupported(&error) || Errno::from_io_error(&error) == Some(Errno::NOTTY) =>
        {
            Ok(ordinary()?)
        }
        result => result,
    }
}

/// Returns whether a file system does not support a function.
pub fn is_unsupported(error: &io::Error) -> bool {
    matches!(
        Errno::from_io_error(error),
        Some(Errno::NOTSUP | Errno::OPNOTSUPP)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_part_of_an_item_needs_a_second_try() {
        let folder = tempfile::tempdir().unwrap();
        let (path, place) = (Path::new("/out/d"), folder.path().join("d"));
        let control = Control::default();
        let examine = || ExistingItem::new(path, &place, &control);
        // The item comes back before the second call.
        let mut calls = 0;
        let item = try_again(|| {
            calls += 1;
            let result = examine();
            fs::create_dir_all(&place).unwrap();
            result
        });
        assert_eq!((item.unwrap().path(), calls), (path, 2));

        fs::remove_dir(&place).unwrap();
        let mut calls = 0;
        let error = try_again(|| {
            calls += 1;
            examine()
        });
        let error = error.unwrap_err();
        assert!(matches!(&error, Error::KeepsChanging(item) if item == path));
        assert_eq!(calls, 2);
        let text = error.to_string();
        assert!(text.contains("Another application changes"), "{text}");
        assert!(!text.contains("permissions"), "{text}");
    }

    #[test]
    fn other_errors_of_an_item_need_no_second_try() {
        let mut calls = 0;
        let result = try_again(|| -> Result<(), Error> {
            calls += 1;
            Err(Error::Canceled)
        });
        assert!(matches!(result, Err(Error::Canceled)));
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_volume_without_a_full_flush_gets_an_ordinary_flush() {
        for error in [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOTTY] {
            let full = || Err(error.into());
            flush(full, || Ok(())).unwrap();
            let result = flush(full, || Err(Errno::IO));
            assert_eq!(result.unwrap_err().raw_os_error(), Some(5), "{error}");
        }
    }

    #[test]
    fn another_error_of_a_full_flush_stays_an_error() {
        let ordinary = || -> Result<(), Errno> { panic!("an ordinary flush") };
        flush(|| Ok(()), ordinary).unwrap();
        // The file system of SMB returns `INVAL` after the loss of an open file.
        for error in [
            Errno::IO,
            Errno::NOSPC,
            Errno::DQUOT,
            Errno::INVAL,
            Errno::NODEV,
        ] {
            let result = flush(|| Err(error.into()), ordinary);
            assert_eq!(
                result.unwrap_err().raw_os_error(),
                Some(error.raw_os_error())
            );
        }
    }

    #[test]
    fn the_file_systems_of_macos_accept_a_flush() {
        let file = tempfile::tempfile().unwrap();
        sync(&file).unwrap();
        // The file system of `/dev/fd` has no full flush, as many servers.
        let folder = File::open("/dev/fd").unwrap();
        let error = folder.sync_all().unwrap_err();
        assert!(is_unsupported(&error), "{error}");
        sync(&folder).unwrap();
        // A full flush of `/dev/null` has another error.
        sync(&File::open("/dev/null").unwrap()).unwrap_err();
    }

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

        let control = Control::default();
        let mut moves = Moves::new(&mut staging, &control);
        let error = moves.rename(&new, &path("old")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        moves.put_aside(&path("old")).unwrap();
        moves.rename(&new, &path("old")).unwrap();
        assert_eq!(fs::read(path("old")).unwrap(), b"new");
        drop(moves);
        assert_eq!(fs::read(path("old")).unwrap(), b"old");

        let mut moves = Moves::new(&mut staging, &control);
        moves.put_aside(&path("old")).unwrap();
        moves.rename(&new, &path("old")).unwrap();
        moves.finish();
        drop(staging);
        assert_eq!(fs::read(path("old")).unwrap(), b"new");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
