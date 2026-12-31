//! The hidden folders with unfinished files, and the recovery after a crash.
//!
//! A replaced item is in the hidden folder until the operation ends. A record of the
//! folder stays on the disk if the process ends earlier. [`recover`] reads the records.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, TryLockError},
    io::{self, Read as _, Write as _},
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::{Path, PathBuf},
};

use rustix::fs::XattrFlags;
use tempfile::NamedTempFile;

use crate::{
    Error,
    files::{create_unique, exists, is_unsupported, rename_new},
};

/// The start of the name of a hidden folder with unfinished files.
const STAGING_PREFIX: &str = ".valise-";
/// The start of the name of a record.
const RECORD_PREFIX: &str = "unfinished-";
/// The start of the name of the file with the extended attributes of another file. A
/// volume without extended attributes, such as exFAT, contains such files.
const COMPANION_PREFIX: &str = "._";
/// The folder in the hidden folder for the items that the new ones replace. The user
/// sees the name if more than one item moves to the trash.
const REPLACED_FOLDER: &str = "Replaced items";
/// The extended attribute that shows where a volume stores the attributes.
const PROBE: &str = "io.github.seijikohara.valise.probe";

/// A hidden folder for unfinished files. The end of the value removes the folder.
#[derive(Debug)]
pub struct Staging {
    path: PathBuf,
    /// The file with the path of the folder. The lock of the file shows that the
    /// operation still runs.
    record: Option<NamedTempFile>,
    is_kept: bool,
}

impl Staging {
    /// Creates a hidden folder in `folder`. A move from there needs no copy, because
    /// both folders are on the same volume. `records` is the folder for the record.
    pub fn new(folder: &Path, records: Option<&Path>) -> Result<Self, Error> {
        fs::create_dir_all(folder).map_err(Error::file(folder))?;
        let path = tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(folder)
            .map_err(Error::file(folder))?
            .keep();
        // The operation is also possible without the record.
        let record = records.and_then(|records| {
            write_record(&path, records)
                .inspect_err(|error| log::warn!("cannot record {}: {error}", path.display()))
                .ok()
        });
        Ok(Self {
            path,
            record,
            is_kept: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the folder for the replaced items. It does not exist at the start.
    pub fn replaced_folder(&self) -> PathBuf {
        self.path.join(REPLACED_FOLDER)
    }

    /// Writes the record to the disk. After a loss of power, [`recover`] then finds the
    /// folder. Call the function before the first item of the user moves there.
    pub fn save_record(&self) {
        if let Some(record) = &self.record
            && let Err(error) = record.as_file().sync_all()
        {
            log::warn!("cannot save the record of {}: {error}", self.path.display());
        }
    }

    /// Keeps the folder, because it contains an item of the user. [`recover`] tries to
    /// move the item back.
    pub fn keep(&mut self) {
        self.is_kept = true;
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.is_kept {
            match fs::remove_dir_all(&self.path) {
                Ok(()) => return,
                Err(error) => log::warn!("a hidden folder remains: {error}"),
            }
        }
        if let Some(record) = &mut self.record {
            record.disable_cleanup(true);
        }
    }
}

/// Returns the item whose extended attributes the file `path` contains on a volume without
/// extended attributes. The disk treats only the name as special, not the content.
pub fn companion_owner(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.as_bytes();
    let owner = name.strip_prefix(COMPANION_PREFIX.as_bytes())?;
    (!owner.is_empty()).then(|| path.with_file_name(OsStr::from_bytes(owner)))
}

/// Returns whether the volume of a folder keeps the extended attributes of the file "a" in
/// the file "._a". The function creates a file in the folder for a moment, because no name of
/// a file system gives the answer for a network volume.
pub fn has_companions(folder: &Path) -> Result<bool, Error> {
    let file = NamedTempFile::new_in(folder).map_err(Error::file(folder))?;
    match rustix::fs::fsetxattr(&file, PROBE, b"1", XattrFlags::empty()) {
        Ok(()) => {}
        Err(error) if is_unsupported(&error.into()) => return Ok(false),
        Err(error) => return Err(Error::file(file.path())(error.into())),
    }
    let mut name = OsString::from(COMPANION_PREFIX);
    name.push(file.path().file_name().unwrap_or_default());
    Ok(exists(&file.path().with_file_name(name)))
}

fn write_record(staging: &Path, records: &Path) -> io::Result<NamedTempFile> {
    fs::create_dir_all(records)?;
    let staging = staging.canonicalize()?;
    let mut record = tempfile::Builder::new()
        .prefix(RECORD_PREFIX)
        .tempfile_in(records)?;
    record.as_file().lock()?;
    record.write_all(staging.as_os_str().as_bytes())?;
    Ok(record)
}

/// The result of [`recover`].
#[derive(Debug, Default)]
pub struct Recovery {
    /// The items that are back in their folder. An item has a number if another item has
    /// its earlier name.
    pub restored: Vec<PathBuf>,
    /// The reasons why some items did not move back. The next call tries it again.
    pub failures: Vec<Error>,
}

/// Cleans up after operations that a crash, a forced quit, or a loss of power ended.
/// The function moves the replaced items back to their folder, and removes the
/// unfinished files. It never replaces an item. Call it at the start of the app.
///
/// `folder` is the value of [`crate::ExtractOptions::recovery_folder`] and
/// [`crate::CreateOptions::recovery_folder`]. The function ignores the operations that
/// still run, also in another process. It also ignores a volume that is absent, and
/// tries it again at the next call.
pub fn recover(folder: &Path) -> Recovery {
    let mut recovery = Recovery::default();
    let records = match fs::read_dir(folder) {
        Ok(records) => records,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                recovery.failures.push(Error::file(folder)(error));
            }
            return recovery;
        }
    };
    for record in records.flatten() {
        let is_record = record
            .file_name()
            .as_bytes()
            .starts_with(RECORD_PREFIX.as_bytes());
        if is_record && let Err(error) = recover_one(&record.path(), &mut recovery) {
            recovery.failures.push(error);
        }
    }
    recovery
}

/// Cleans up after one operation, and removes its record.
fn recover_one(record: &Path, recovery: &mut Recovery) -> Result<(), Error> {
    let mut file = match File::open(record) {
        Ok(file) => file,
        // The operation ended a moment ago, and removed its record.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(Error::file(record)(error)),
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(error)) => return Err(Error::file(record)(error)),
    }
    let mut staging = Vec::new();
    file.read_to_end(&mut staging)
        .map_err(Error::file(record))?;
    if staging.is_empty() {
        // The operation starts at this moment, and did not write its record yet.
        return Ok(());
    }
    let staging = PathBuf::from(OsString::from_vec(staging));
    let is_staging = staging.is_absolute()
        && staging
            .file_name()
            .is_some_and(|name| name.as_bytes().starts_with(STAGING_PREFIX.as_bytes()));
    if is_staging && let Some(folder) = staging.parent() {
        match staging.symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => {
                if !restore(&staging, folder, recovery)? {
                    return Ok(());
                }
                fs::remove_dir_all(&staging).map_err(Error::file(&staging))?;
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(Error::file(&staging)(error));
            }
            // The volume can come back.
            Err(_) if !exists(folder) => return Ok(()),
            _ => {}
        }
    }
    match fs::remove_file(record) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Error::file(record)(error)),
        _ => Ok(()),
    }
}

/// Moves the replaced items back to `folder`. Returns whether no item remains.
fn restore(staging: &Path, folder: &Path, recovery: &mut Recovery) -> Result<bool, Error> {
    let replaced = staging.join(REPLACED_FOLDER);
    let mut items = match fs::read_dir(&replaced) {
        Ok(items) => items
            .collect::<io::Result<Vec<_>>>()
            .map_err(Error::file(&replaced))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(Error::file(&replaced)(error)),
    };
    let owner = |name: &OsStr| {
        let owner = name.as_bytes().strip_prefix(COMPANION_PREFIX.as_bytes());
        owner.map(|owner| replaced.join(OsStr::from_bytes(owner)))
    };
    items.sort_by_key(|item| (owner(&item.file_name()).is_some(), item.file_name()));
    let mut is_complete = true;
    for item in items {
        let (name, path) = (item.file_name(), item.path());
        // Such a volume moves the file with the attributes together with its owner. The
        // owner stands first in the list, so it is only here if it did not move.
        if !exists(&path) || owner(&name).is_some_and(|owner| exists(&owner)) {
            continue;
        }
        let is_folder = item.file_type().is_ok_and(|kind| kind.is_dir());
        match create_unique(&folder.join(&name), is_folder, |target| {
            rename_new(&path, target)
        }) {
            Ok(((), target)) => recovery.restored.push(target),
            Err(error) => {
                recovery.failures.push(Error::file(&path)(error));
                is_complete = false;
            }
        }
    }
    Ok(is_complete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Control, files::Moves};

    /// The state of the disk after a crash. The operation replaced the items "a.txt" and
    /// "b", and only "a.txt" has its new version.
    struct Crash {
        folder: tempfile::TempDir,
        staging: PathBuf,
    }

    impl Crash {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let target = folder.path().join("target");
            fs::create_dir_all(target.join("b")).unwrap();
            fs::write(target.join("a.txt"), "old").unwrap();
            fs::write(target.join("b/c"), "old").unwrap();

            let mut staging = Staging::new(&target, Some(&folder.path().join("records"))).unwrap();
            let new = staging.path().join("a.txt");
            fs::write(&new, "new").unwrap();
            let control = Control::default();
            let mut moves = Moves::new(&mut staging, &control);
            moves.put_aside(&target.join("a.txt")).unwrap();
            moves.rename(&new, &target.join("a.txt")).unwrap();
            moves.put_aside(&target.join("b")).unwrap();
            // A crash runs no destructor.
            std::mem::forget(moves);
            staging.keep();
            Self {
                staging: staging.path().to_owned(),
                folder,
            }
        }

        fn records(&self) -> PathBuf {
            self.folder.path().join("records")
        }

        fn target(&self) -> PathBuf {
            self.folder.path().join("target")
        }

        /// Returns the names in the target folder, and the names of the records.
        fn names(&self) -> [Vec<String>; 2] {
            [self.target(), self.records()].map(|folder| {
                let items = fs::read_dir(folder).unwrap();
                let names = items.map(|item| item.unwrap().file_name().into_string().unwrap());
                let mut names: Vec<_> = names.collect();
                names.sort_unstable();
                names
            })
        }
    }

    #[test]
    fn only_a_name_with_a_prefix_belongs_to_another_item() {
        let owner = |path: &str| companion_owner(Path::new(path));
        assert_eq!(owner("a/._x.txt"), Some(PathBuf::from("a/x.txt")));
        assert_eq!(owner("a/._._x"), Some(PathBuf::from("a/._x")));
        for path in ["a/x", "a/._", "._a/x", "a/.x"] {
            assert_eq!(owner(path), None, "{path}");
        }
    }

    #[test]
    fn a_crash_loses_no_replaced_item() {
        let crash = Crash::new();
        let recovery = recover(&crash.records());
        assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
        assert_eq!(recovery.restored.len(), 2);
        let [items, records] = crash.names();
        assert_eq!(items, ["a 2.txt", "a.txt", "b"]);
        assert!(records.is_empty(), "{records:?}");
        let read = |name: &str| fs::read_to_string(crash.target().join(name)).unwrap();
        assert_eq!(
            [read("a.txt"), read("a 2.txt"), read("b/c")],
            ["new", "old", "old"]
        );
        // The second call finds nothing.
        assert!(recover(&crash.records()).restored.is_empty());
    }

    #[test]
    fn a_failure_keeps_the_items_for_the_next_call() {
        let crash = Crash::new();
        let set_mode = |mode| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
            fs::set_permissions(crash.target(), mode).unwrap();
        };
        set_mode(0o500);
        let recovery = recover(&crash.records());
        set_mode(0o700);
        assert!(recovery.restored.is_empty());
        assert_eq!(recovery.failures.len(), 2);
        assert_eq!(recover(&crash.records()).restored.len(), 2);
    }

    #[test]
    fn an_absent_volume_can_come_back() {
        let crash = Crash::new();
        let away = crash.folder.path().join("away");
        fs::rename(crash.target(), &away).unwrap();
        let recovery = recover(&crash.records());
        assert!(recovery.restored.is_empty() && recovery.failures.is_empty());
        fs::rename(&away, crash.target()).unwrap();
        assert_eq!(recover(&crash.records()).restored.len(), 2);
    }

    #[test]
    fn a_missing_hidden_folder_needs_no_recovery() {
        let crash = Crash::new();
        fs::rename(&crash.staging, crash.folder.path().join("away")).unwrap();
        let recovery = recover(&crash.records());
        assert!(recovery.restored.is_empty() && recovery.failures.is_empty());
        assert!(crash.names()[1].is_empty());
    }

    #[test]
    fn the_recovery_touches_only_hidden_folders_of_valise() {
        let folder = tempfile::tempdir().unwrap();
        let other = folder.path().join("documents");
        fs::create_dir_all(other.join(REPLACED_FOLDER)).unwrap();
        for (name, path) in [
            ("unfinished-1", other.as_path()),
            ("unfinished-2", "documents".as_ref()),
        ] {
            fs::write(folder.path().join(name), path.as_os_str().as_bytes()).unwrap();
        }
        fs::write(folder.path().join("settings"), other.as_os_str().as_bytes()).unwrap();
        let recovery = recover(folder.path());
        assert!(recovery.restored.is_empty() && recovery.failures.is_empty());
        assert!(other.join(REPLACED_FOLDER).is_dir());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_running_operation_keeps_its_files() {
        let folder = tempfile::tempdir().unwrap();
        let records = folder.path().join("records");
        let staging = Staging::new(folder.path(), Some(&records)).unwrap();
        fs::write(staging.path().join("new"), "new").unwrap();
        let recovery = recover(&records);
        assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
        assert!(staging.path().join("new").is_file());
        // The end removes the hidden folder and the record.
        drop(staging);
        assert_eq!(fs::read_dir(&records).unwrap().count(), 0);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_operation_can_start_and_end_during_a_recovery() {
        let folder = tempfile::tempdir().unwrap();
        let records = folder.path().join("records");
        fs::create_dir(&records).unwrap();
        // The file exists before the operation writes the path.
        let record = records.join("unfinished-1");
        fs::write(&record, "").unwrap();
        assert!(recover(&records).failures.is_empty());
        assert!(record.exists());

        let is_running = std::sync::atomic::AtomicBool::new(true);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..500 {
                    drop(Staging::new(folder.path(), Some(&records)).unwrap());
                }
                is_running.store(false, std::sync::atomic::Ordering::Relaxed);
            });
            while is_running.load(std::sync::atomic::Ordering::Relaxed) {
                let recovery = recover(&records);
                assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
            }
        });
    }

    #[test]
    fn a_folder_without_records_needs_no_recovery() {
        let folder = tempfile::tempdir().unwrap();
        let recovery = recover(&folder.path().join("missing"));
        assert!(recovery.restored.is_empty() && recovery.failures.is_empty());
    }
}
