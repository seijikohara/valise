//! Extracts items into a folder.
//!
//! The extraction writes into a hidden folder in the destination, and moves the
//! result at the end. The final move needs no copy, because both folders are on
//! the same volume. An error removes the hidden folder with its content. The items
//! that the new ones replace move to the trash after all other steps.
//!
//! These steps prevent a write outside the hidden folder:
//!
//! 1. [`crate::safety::split_path`] refuses dangerous paths.
//! 2. The extraction creates all folders first, then all files. It never replaces
//!    an existing file.
//! 3. The links are the last step, so no write can follow a link.
//! 4. The extraction checks each link on the disk, and removes it if it leads
//!    outside. The disk knows which names it treats as equal.
//!
//! A volume without extended attributes, such as exFAT, keeps the attributes of the file "x"
//! in the file "._x". macOS replaces an ordinary file with the name "._x" without an error.
//! The extraction therefore creates such a file only if no item "x" exists.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, FileTimes, OpenOptions, Permissions},
    io::{self, Read as _, Write as _},
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    time::SystemTime,
};

use rustix::{fs::XattrFlags, io::Errno};

use crate::{
    Archive, Control, Entry, EntryId, EntryKind, Error, ExistingItem, MacMetadata, Refusal, Trash,
    archive::{BUFFER_SIZE, check_found},
    control::Meter,
    files::{Moves, create_unique, exists, identity, is_unsupported, rename_new},
    format::{Data, Flow, Wanted},
    mac_metadata::{self, Start},
    safety::{Found, LONGEST_PATH, resolve_link},
    staging::{Staging, companion_owner, has_companions},
    volumes,
};

/// The highest normal ratio between the content and the archive. Text files reach
/// about 100. A decompression bomb reaches 1000 and more.
pub(crate) const MAXIMUM_RATIO: u64 = 300;
/// The size that the content can always have, in bytes. Small files with zeros
/// have a high ratio, and are harmless.
const HARMLESS_SIZE: u64 = 1 << 30;
/// The largest space that stays free, in bytes. macOS does not work well with a full
/// disk.
const SPACE_RESERVE: u64 = 256 << 20;
/// The part of a small volume that stays free: 1%. macOS does not use such a volume
/// for its own files.
const RESERVE_SHARE: u64 = 100;
/// The extended attribute with the origin of a downloaded file. Gatekeeper checks
/// files with this attribute.
const QUARANTINE: &str = "com.apple.quarantine";
/// The folder in the hidden folder for the new items.
const NEW_FOLDER: &str = "items";
/// The folder in the hidden folder for the metadata of the Mac.
const METADATA_FOLDER: &str = "Mac metadata";
/// The folder in the hidden folder for the postponed files.
const POSTPONED_FOLDER: &str = "Postponed files";
/// The longest quarantine attribute that the extraction copies, in bytes.
const LONGEST_QUARANTINE: usize = 4096;

/// The permissions of a file without this information.
const DEFAULT_FILE_MODE: u32 = 0o644;
const DEFAULT_FOLDER_MODE: u32 = 0o755;
/// The permissions that an archive can set. The mask removes the write access of
/// other users, and the special bits such as setuid.
const MODE_MASK: u32 = 0o755;
/// The permissions that the owner always gets.
const OWNER_FILE_MODE: u32 = 0o600;
const OWNER_FOLDER_MODE: u32 = 0o700;

/// The items for an extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// The whole archive. If the archive has more than one item at the top, the
    /// extraction creates a folder with the name of the archive.
    All,
    /// Single items. Each one appears directly in the destination, together with
    /// its content.
    Items(Vec<EntryId>),
}

/// The rule for an item whose name already exists in the destination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ConflictPolicy {
    /// Add a number to the new name.
    #[default]
    KeepBoth,
    /// Move the existing item to [`ExtractOptions::trash`]. A folder does not merge with
    /// the existing one, so the trash receives its whole content.
    Replace,
    /// Do not extract the item.
    Skip,
}

/// The options for [`Archive::extract`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractOptions {
    /// The password for encrypted items.
    pub password: Option<String>,
    /// The rule for existing names.
    pub conflict: ConflictPolicy,
    /// The place for the items that [`ConflictPolicy::Replace`] replaces. Without it, the
    /// extraction replaces no item, and returns [`Error::NotReplaced`].
    pub trash: Option<Trash>,
    /// The existing items that Valise deletes if their volume has no trash. Ask the
    /// user after [`Error::NotReplaced`], and pass the items of the error. An item that
    /// changed after the answer stays, and the extraction returns the error again.
    pub may_delete: Vec<ExistingItem>,
    /// Whether the extraction contains the files that macOS made for its own use, such
    /// as "`__MACOSX`". An item in [`Selection::Items`] is always part of it.
    pub includes_mac_metadata: bool,
    /// The functions that restore Finder tags and other extended attributes. They have no
    /// effect together with `includes_mac_metadata`, because the metadata is then a part of
    /// the new items.
    pub mac_metadata: Option<MacMetadata>,
    /// Whether `mac_metadata` also restores access control lists. Such a list can prevent a
    /// later change of the new item. The extraction ignores the lists of an archive with
    /// the quarantine attribute, because they can give access to other users.
    pub restores_access_lists: bool,
    /// Whether the content can be much larger than the archive. Ask the user after
    /// [`Error::SuspiciousSize`].
    pub allows_suspicious_size: bool,
    /// The folder for a small record of the running extraction. [`crate::recover`] needs
    /// it after a crash to move the replaced items back. Without the record, they stay
    /// in a hidden folder.
    pub recovery_folder: Option<PathBuf>,
}

/// The result of [`Archive::extract`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extraction {
    /// The new items in the destination.
    pub items: Vec<PathBuf>,
    /// The number of new files.
    pub files: usize,
    /// The size of the new files in bytes.
    pub bytes: u64,
    /// The dangerous items that Valise did not extract.
    pub refused: Vec<RefusedItem>,
    /// The new items inside `items` that got a number, because the archive contains
    /// more than one item with this name.
    pub renamed: Vec<PathBuf>,
    /// The existing items that [`ConflictPolicy::Skip`] left unchanged.
    pub skipped: Vec<PathBuf>,
    /// The new items that did not get their metadata of the Mac, for example because the
    /// metadata is damaged.
    pub without_metadata: Vec<PathBuf>,
    /// The new files that [`Entry::is_mac_metadata`] describes as metadata because of their
    /// names. Only the extraction found that they are ordinary files.
    pub hidden_files: Vec<PathBuf>,
    /// The paths in the archive of similar files next to the items in [`Selection::Items`]. They
    /// are no part of the selection, so the extraction left them out. The list contains only
    /// the files that the extraction read, because they could have been metadata of an item.
    pub left_out_files: Vec<String>,
}

/// An item that Valise did not extract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedItem {
    /// The path in the archive.
    pub path: String,
    /// The reason.
    pub reason: Refusal,
}

/// Returns the free space on the volume of a file or a folder in bytes.
///
/// # Errors
///
/// Returns an error if the path does not exist.
pub fn available_space(path: &Path) -> Result<u64, Error> {
    Ok(Volume::of(path)?.free)
}

/// The space on a volume in bytes.
#[derive(Clone, Copy, Debug)]
struct Volume {
    size: u64,
    free: u64,
}

impl Volume {
    /// Finds the volume of a file or a folder.
    fn of(path: &Path) -> Result<Self, Error> {
        let space = rustix::fs::statvfs(path).map_err(|error| Error::file(path)(error.into()))?;
        Ok(Self {
            size: space.f_blocks.saturating_mul(space.f_frsize),
            free: space.f_bavail.saturating_mul(space.f_frsize),
        })
    }
}

/// The items at the top of an extraction.
struct Layout {
    /// The name of the folder around the items.
    wrapper: Option<String>,
    tops: Vec<EntryId>,
    /// The other items at the top of the archive. They look like metadata of the Mac.
    hidden: Vec<EntryId>,
}

impl Archive {
    /// Returns the existing items that an extraction would meet. Ask the user for a
    /// [`ConflictPolicy`] if the list is not empty.
    pub fn conflicts(
        &self,
        selection: &Selection,
        destination: &Path,
        options: &ExtractOptions,
    ) -> Vec<PathBuf> {
        let layout = self.layout(selection, options.includes_mac_metadata);
        let names = match &layout.wrapper {
            Some(name) => vec![name.clone()],
            None => layout
                .tops
                .iter()
                .map(|id| self.entry(*id).name.clone())
                .collect(),
        };
        // Two items of different folders can have the same name.
        let mut found = HashSet::new();
        let paths = names.into_iter().map(|name| destination.join(name));
        paths
            .filter(|path| found.insert(path.clone()) && exists(path))
            .collect()
    }

    /// Extracts items into the folder `destination`. An error leaves no new file.
    ///
    /// The extraction restores the times and the permissions, but no special
    /// permissions such as setuid. All items get the quarantine attribute of the
    /// archive.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PasswordRequired`] or [`Error::WrongPassword`] for encrypted
    /// items, [`Error::SuspiciousSize`] for a possible trap, and other errors if the
    /// archive is damaged or if the destination is not writable. Returns
    /// [`Error::ReplacesArchive`], [`Error::NotReplaced`], [`Error::NotExamined`],
    /// [`Error::KeepsChanging`], or [`Error::TrashFailed`] if an existing item has to stay. Offer
    /// [`ConflictPolicy::KeepBoth`] in these cases.
    pub fn extract(
        &self,
        selection: &Selection,
        destination: &Path,
        options: &ExtractOptions,
        control: &Control,
    ) -> Result<Extraction, Error> {
        let mut result = Extraction::default();
        let mut layout = self.layout(selection, options.includes_mac_metadata);
        if options.conflict == ConflictPolicy::Skip {
            let mut skip = |name: &str| {
                let path = destination.join(name);
                let is_existing = exists(&path);
                if is_existing {
                    result.skipped.push(path);
                }
                is_existing
            };
            match &layout.wrapper {
                Some(name) if skip(name) => return Ok(result),
                Some(_) => {}
                None => layout.tops.retain(|id| !skip(&self.entry(*id).name)),
            }
            if layout.tops.is_empty() && layout.hidden.is_empty() && !result.skipped.is_empty() {
                return Ok(result);
            }
        }

        let mut replaceable = HashSet::new();
        if options.conflict == ConflictPolicy::Replace {
            // The user does not have to wait for this error.
            for path in self.conflicts(selection, destination, options) {
                self.check_replaceable(&path)?;
                replaceable.insert(path);
            }
        }

        let mut staging = Staging::new(destination, options.recovery_folder.as_deref())?;
        let mut writer = StagingWriter::new(self, options, &staging, destination, &layout)?;
        writer.is_whole = *selection == Selection::All;
        writer.add_items(&layout.tops)?;
        for id in &layout.hidden {
            writer.note_hidden(*id, &writer.root.clone());
        }
        writer.write_files(control)?;
        writer.write_links(control)?;
        writer.restore_attributes(control)?;
        writer.finish_folders()?;
        control.check()?;
        if writer.tops.is_empty() && result.skipped.is_empty() {
            return Err(Error::NothingToExtract);
        }
        let StagingWriter {
            refused,
            renamed,
            files,
            bytes,
            root,
            mut tops,
            quarantine,
            metadata,
            hidden_files,
            left_out_files,
            ..
        } = writer;
        tops.sort_unstable();
        let new_items = if layout.wrapper.is_some() {
            vec![root]
        } else {
            tops
        };
        let placed = self.place(
            &new_items,
            destination,
            options,
            &replaceable,
            quarantine.as_deref(),
            Moves::new(&mut staging, control),
        )?;
        result.skipped.extend(placed.skipped);
        let placed = placed.items;
        result.without_metadata = metadata.failures;
        // A list can forbid the move of an item, so this step comes after the moves. The
        // content of a folder stands before the folder.
        if let Some(functions) = options.mac_metadata {
            for (item, source) in metadata.access_lists.iter().rev() {
                let Some(path) = final_paths(std::slice::from_ref(item), &placed).pop() else {
                    continue;
                };
                if let Err(error) = (functions.unpack_access_list)(source, &path) {
                    log::warn!("{} has no access list: {error}", path.display());
                    result.without_metadata.push(item.clone());
                }
            }
        }
        result.without_metadata = final_paths(&result.without_metadata, &placed);
        result.refused = refused;
        result.renamed = final_paths(&renamed, &placed);
        result.hidden_files = final_paths(&hidden_files, &placed);
        result.left_out_files = left_out_files;
        result.files = files;
        result.bytes = bytes;
        result.items = placed.into_iter().map(|(_, path)| path).collect();
        Ok(result)
    }

    /// Moves the finished items into the destination, and the replaced ones into the
    /// trash. An error moves everything back.
    ///
    /// `replaceable` contains the existing items that the user agreed to replace. A new
    /// item with a number can find another existing item, which stays.
    fn place(
        &self,
        new_items: &[PathBuf],
        destination: &Path,
        options: &ExtractOptions,
        replaceable: &HashSet<PathBuf>,
        quarantine: Option<&[u8]>,
        mut moves: Moves<'_>,
    ) -> Result<Placed, Error> {
        let mut placed = Placed::default();
        for item in new_items {
            let target = destination.join(item.file_name().unwrap_or_default());
            if replaceable.contains(&target) && exists(&target) {
                self.check_replaceable(&target)?;
                moves.put_aside(&target).map_err(Error::file(&target))?;
            }
            let kind = item.symlink_metadata().map_err(Error::file(item))?;
            let moved = if options.conflict == ConflictPolicy::Skip {
                moves.rename(item, &target).map(|()| target.clone())
            } else {
                create_unique(&target, kind.is_dir(), |path| moves.rename(item, path))
                    .map(|((), path)| path)
            };
            let path = match moved {
                Ok(path) => path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    placed.skipped.push(target);
                    continue;
                }
                Err(error) => return Err(Error::file(target)(error)),
            };
            if !kind.is_symlink() {
                // Some volumes keep the attribute in a second file, which can stay behind.
                File::open(&path)
                    .and_then(|file| set_quarantine(&file, quarantine))
                    .map_err(Error::file(&path))?;
            }
            placed.items.push((item.clone(), path));
        }
        moves.trash_replaced(options.trash.as_ref(), &options.may_delete)?;
        moves.finish();
        Ok(placed)
    }

    /// Returns an error if an existing item is the archive or a folder with the archive.
    fn check_replaceable(&self, item: &Path) -> Result<(), Error> {
        let find = |path: &Path| Some(identity(&path.symlink_metadata().ok()?));
        let existing = find(item);
        let is_archive = self.volumes().paths().any(|part| {
            let real = part.canonicalize().unwrap_or_default();
            let mut paths = part.ancestors().chain(real.ancestors());
            existing.is_some() && paths.any(|path| find(path) == existing)
        });
        if is_archive {
            return Err(Error::ReplacesArchive(item.to_owned()));
        }
        Ok(())
    }

    fn layout(&self, selection: &Selection, includes_mac_metadata: bool) -> Layout {
        match selection {
            Selection::All => {
                let is_wanted = |id: &EntryId| {
                    let entry = self.entry(*id);
                    includes_mac_metadata || !entry.is_mac_metadata()
                };
                let (tops, hidden): (Vec<EntryId>, Vec<EntryId>) =
                    self.roots().iter().copied().partition(is_wanted);
                let safe = tops.iter().filter(|id| self.entry(**id).refusal.is_none());
                let wrapper = (safe.count() > 1).then(|| volumes::stem(self.volumes().first()));
                Layout {
                    wrapper,
                    tops,
                    hidden,
                }
            }
            Selection::Items(ids) => {
                // An item inside another selected item comes with it.
                let selected: HashSet<EntryId> = ids.iter().copied().collect();
                let is_covered = |id: EntryId| {
                    let mut parent = self.entry(id).parent;
                    while let Some(id) = parent {
                        if selected.contains(&id) {
                            return true;
                        }
                        parent = self.entry(id).parent;
                    }
                    false
                };
                let mut tops: Vec<EntryId> =
                    ids.iter().copied().filter(|id| !is_covered(*id)).collect();
                tops.sort_unstable();
                tops.dedup();
                Layout {
                    wrapper: None,
                    tops,
                    hidden: Vec::new(),
                }
            }
        }
    }
}

/// The result of [`Archive::place`].
#[derive(Default)]
struct Placed {
    /// The path in the hidden folder and the final path of each new item.
    items: Vec<(PathBuf, PathBuf)>,
    /// The existing items that kept a new item out of the destination.
    skipped: Vec<PathBuf>,
}

/// Writes the items into the hidden folder.
struct StagingWriter<'a> {
    archive: &'a Archive,
    options: &'a ExtractOptions,
    /// Whether the extraction contains the whole archive.
    is_whole: bool,
    /// The folder that no link can leave.
    root: PathBuf,
    is_wrapped: bool,
    quarantine: Option<Vec<u8>>,
    /// The largest size of all new files.
    limit: Limit,
    /// Each folder stands before its content.
    folders: Vec<(EntryId, PathBuf)>,
    /// The new paths of each file. More than one path means hard links or copies.
    targets: HashMap<EntryId, Vec<(EntryId, PathBuf)>>,
    symlinks: Vec<(EntryId, PathBuf)>,
    /// The targets of links that the archive stores as data.
    link_targets: HashMap<EntryId, Option<String>>,
    refused: Vec<RefusedItem>,
    /// The new items directly in `root`. A volume without extended attributes adds
    /// other files, so the content of the folder is no substitute.
    tops: Vec<PathBuf>,
    /// The new items that got a number.
    renamed: Vec<PathBuf>,
    /// The files whose names are the only sign for metadata of the Mac.
    suspects: HashMap<EntryId, Suspect>,
    /// The new paths of the folders for [`Self::suspects`]. `None` means that the disk cannot
    /// store the name.
    suspect_folders: HashMap<EntryId, Option<PathBuf>>,
    /// The suspects that are ordinary files.
    ordinary: HashSet<EntryId>,
    /// The new paths of the files in `ordinary`.
    hidden_files: Vec<PathBuf>,
    /// See [`Extraction::left_out_files`].
    left_out_files: Vec<String>,
    /// The hidden folder of the extraction.
    staging: PathBuf,
    /// The folder that receives the new items at the end.
    destination: PathBuf,
    /// The result of [`has_companions`] after the first call.
    has_companions: Option<bool>,
    postponed: Vec<Postponed>,
    metadata: Metadata,
    files: usize,
    bytes: u64,
}

/// An ordinary file with a name that the volume uses for the attributes of another item. The
/// extraction gives the file its name after it created all other items.
struct Postponed {
    id: EntryId,
    /// The path of the finished file.
    source: PathBuf,
    /// The path for the name in the archive.
    target: PathBuf,
    /// The size in bytes.
    size: u64,
}

/// A file that can contain metadata of the Mac, or be an ordinary file.
struct Suspect {
    /// The new folder of the file, or the new folder of the first folder in `folders`.
    parent: PathBuf,
    /// The folders that the extraction creates only for an ordinary file.
    folders: Vec<EntryId>,
    /// The new item that gets the metadata.
    owner: Option<EntryId>,
}

/// The metadata of the Mac during an extraction.
#[derive(Default)]
struct Metadata {
    /// The folder for the files with metadata.
    folder: PathBuf,
    /// The items with metadata in the archive, and the items that they belong to.
    owners: HashMap<EntryId, EntryId>,
    /// The new path of each item that metadata belongs to. A folder stands before its
    /// content.
    paths: Vec<(EntryId, PathBuf)>,
    /// The files with metadata for these items.
    files: HashMap<EntryId, PathBuf>,
    /// The new items with an access control list, and the files with their metadata.
    access_lists: Vec<(PathBuf, PathBuf)>,
    /// The new items that did not get their metadata.
    failures: Vec<PathBuf>,
    /// The size of the files with metadata.
    bytes: u64,
}

/// The largest size of an extraction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limit {
    /// The free space on the volume.
    space: u64,
    /// The part of `space` that stays free.
    reserve: u64,
    /// The largest size that is not suspicious.
    size: u64,
}

impl Limit {
    fn new(archive_size: u64, volume: Volume, allows_suspicious_size: bool) -> Self {
        Self {
            space: volume.free,
            reserve: SPACE_RESERVE.min(volume.size / RESERVE_SHARE),
            size: if allows_suspicious_size {
                u64::MAX
            } else {
                archive_size
                    .saturating_mul(MAXIMUM_RATIO)
                    .max(HARMLESS_SIZE)
            },
        }
    }

    fn check(self, size: u64) -> Result<(), Error> {
        let needed = size.saturating_add(self.reserve);
        if size > self.size {
            Err(Error::SuspiciousSize)
        } else if size > 0 && needed > self.space {
            Err(Error::NotEnoughSpace {
                needed,
                available: self.space,
            })
        } else {
            Ok(())
        }
    }
}

impl<'a> StagingWriter<'a> {
    fn new(
        archive: &'a Archive,
        options: &'a ExtractOptions,
        staging: &Staging,
        destination: &Path,
        layout: &Layout,
    ) -> Result<Self, Error> {
        let volume = Volume::of(staging.path())?;
        // The hidden folder can also receive a replaced item. The new items need
        // their own folder.
        let mut root = staging.path().join(NEW_FOLDER);
        fs::create_dir(&root).map_err(Error::file(&root))?;
        if let Some(name) = &layout.wrapper {
            root.push(name);
            fs::create_dir(&root).map_err(Error::file(&root))?;
        }
        let mut metadata = Metadata::default();
        if options.mac_metadata.is_some() && !options.includes_mac_metadata {
            let found = mac_metadata::find(archive).into_iter();
            metadata.owners = found.map(|(owner, id)| (id, owner)).collect();
            metadata.folder = staging.path().join(METADATA_FOLDER);
            fs::create_dir(&metadata.folder).map_err(Error::file(&metadata.folder))?;
        }
        Ok(Self {
            archive,
            options,
            is_whole: false,
            root,
            is_wrapped: layout.wrapper.is_some(),
            quarantine: quarantine(archive.volumes().first()),
            limit: Limit::new(archive.file_size(), volume, options.allows_suspicious_size),
            folders: Vec::new(),
            targets: HashMap::new(),
            symlinks: Vec::new(),
            link_targets: HashMap::new(),
            refused: Vec::new(),
            tops: Vec::new(),
            renamed: Vec::new(),
            suspects: HashMap::new(),
            suspect_folders: HashMap::new(),
            ordinary: HashSet::new(),
            hidden_files: Vec::new(),
            left_out_files: Vec::new(),
            staging: staging.path().to_owned(),
            destination: destination.to_owned(),
            has_companions: None,
            postponed: Vec::new(),
            metadata,
            files: 0,
            bytes: 0,
        })
    }

    /// Creates all folders, and collects the paths of all other items.
    fn add_items(&mut self, tops: &[EntryId]) -> Result<(), Error> {
        let mut rest: Vec<(EntryId, PathBuf)> = tops
            .iter()
            .rev()
            .map(|id| (*id, self.root.clone()))
            .collect();
        while let Some((id, parent)) = rest.pop() {
            let entry = self.archive.entry(id);
            if let Some(reason) = entry.refusal {
                self.refuse(id, reason);
                continue;
            }
            let path = parent.join(&entry.name);
            match entry.kind {
                EntryKind::Folder => {
                    if let Some(path) = self.create_folder(id, &parent)? {
                        for child in entry.children.iter().rev() {
                            // The caller can select such an item itself.
                            if self.options.includes_mac_metadata
                                || !self.archive.entry(*child).is_mac_metadata()
                            {
                                rest.push((*child, path.clone()));
                            } else {
                                self.note_hidden(*child, &path);
                            }
                        }
                    }
                }
                EntryKind::File | EntryKind::HardLink | EntryKind::Copy => {
                    let original = entry.original.unwrap_or(id);
                    self.targets.entry(original).or_default().push((id, path));
                }
                EntryKind::Symlink => self.symlinks.push((id, path)),
                EntryKind::Special => self.refuse(id, Refusal::Special),
            }
        }
        Ok(())
    }

    /// Creates a folder in the new folder `parent`, and returns its path. Returns `None` if the
    /// disk cannot store the name.
    fn create_folder(&mut self, id: EntryId, parent: &Path) -> Result<Option<PathBuf>, Error> {
        let path = parent.join(&self.archive.entry(id).name);
        // Two selected folders can have the same name. Inside a folder, the names differ
        // only in a way that the disk ignores.
        let can_merge = self.is_wrapped || parent != self.root;
        let created = create_unique(&path, true, |path| match fs::create_dir(path) {
            Err(error)
                if can_merge && error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() =>
            {
                Ok(())
            }
            result => result,
        });
        let Some(((), path)) = self.accept(id, &path, created)? else {
            return Ok(None);
        };
        self.folders.push((id, path.clone()));
        Ok(Some(path))
    }

    /// Notes the files in an item with metadata of the Mac that can be ordinary files.
    /// `parent` is the new folder that would contain the item.
    fn note_hidden(&mut self, id: EntryId, parent: &Path) {
        let mut rest = vec![(id, Vec::new())];
        while let Some((id, folders)) = rest.pop() {
            let entry = self.archive.entry(id);
            if entry.is_metadata_folder {
                let folders = [folders, vec![id]].concat();
                rest.extend(entry.children.iter().map(|id| (*id, folders.clone())));
            } else if entry.can_be_ordinary() {
                let suspect = Suspect {
                    parent: parent.to_owned(),
                    folders,
                    owner: None,
                };
                self.suspects.insert(id, suspect);
            }
        }
    }

    /// Creates the missing folders for an ordinary file, and returns its new path. Returns
    /// `None` if the disk cannot store the name of a folder.
    fn suspect_path(&mut self, id: EntryId, suspect: Suspect) -> Result<Option<PathBuf>, Error> {
        let mut parent = suspect.parent;
        for folder in suspect.folders {
            let path = match self.suspect_folders.get(&folder) {
                Some(path) => path.clone(),
                None => {
                    let path = self.create_folder(folder, &parent)?;
                    self.suspect_folders.insert(folder, path.clone());
                    path
                }
            };
            match path {
                Some(path) => parent = path,
                None => return Ok(None),
            }
        }
        Ok(Some(parent.join(&self.archive.entry(id).name)))
    }

    fn refuse(&mut self, id: EntryId, reason: Refusal) {
        self.refused.push(RefusedItem {
            path: self.archive.entry_path(id),
            reason,
        });
    }

    /// Notes a new item with its value and its path on the disk. Refuses the item if
    /// the disk cannot store its name. All other errors end the extraction.
    fn accept<T>(
        &mut self,
        id: EntryId,
        path: &Path,
        result: io::Result<(T, PathBuf)>,
    ) -> Result<Option<(T, PathBuf)>, Error> {
        let error = match result {
            Ok((value, new_path)) => {
                if self.archive.entry(id).has_number || new_path != path {
                    self.renamed.push(new_path.clone());
                }
                if new_path.parent() == Some(&self.root) {
                    self.tops.push(new_path.clone());
                }
                return Ok(Some((value, new_path)));
            }
            Err(error) => error,
        };
        let reason = match Errno::from_io_error(&error) {
            Some(Errno::NAMETOOLONG) => Refusal::TooLong,
            Some(Errno::ILSEQ) => Refusal::InvalidName,
            _ => return Err(Error::file(path)(error)),
        };
        self.refuse(id, reason);
        Ok(None)
    }

    /// Writes all files, and reads the unknown targets of links.
    fn write_files(&mut self, control: &Control) -> Result<(), Error> {
        let archive = self.archive;
        let links = self.symlinks.iter().map(|(id, _)| *id);
        let unknown_links = links.filter(|id| archive.entry(*id).link_target.is_none());
        let mut ids: HashSet<EntryId> = self.targets.keys().copied().chain(unknown_links).collect();
        let metadata = self.wanted_metadata(&ids);
        ids.extend(metadata.keys());
        for (id, suspect) in &mut self.suspects {
            suspect.owner = metadata.get(id).copied();
        }
        // The content can be a file of the user, so it is also a reason to ask for a password.
        ids.extend(self.suspects.keys());
        let by_record: HashMap<usize, EntryId> = ids
            .iter()
            .filter_map(|id| Some((archive.entry(*id).record?, *id)))
            .collect();
        // A copy has no data in the archive, but needs space on the disk.
        let paths = self.targets.values().flatten().map(|(id, _)| *id);
        let copies = paths.filter(|id| archive.entry(*id).kind == EntryKind::Copy);
        let known_size = ids.iter().copied().chain(copies);
        let known_size = known_size.filter_map(|id| archive.entry(id).size);
        self.limit.check(known_size.fold(0, u64::saturating_add))?;

        let (reader, mut meter) = archive.start(ids.iter().copied(), control);
        let mut wanted = Wanted::new(by_record.keys().copied());
        let mut buffer = vec![0; BUFFER_SIZE];
        let mut link_targets = HashMap::new();
        let password = self.options.password.as_deref();
        archive.visit(
            reader,
            &mut wanted,
            password,
            control,
            self.is_whole,
            &mut |record, data| {
                let id = by_record[&record];
                meter.start_item(|| archive.entry_path(id))?;
                match (self.suspects.remove(&id), self.targets.remove(&id)) {
                    (Some(suspect), paths) => {
                        let paths = paths.unwrap_or_default();
                        self.write_suspect(id, suspect, paths, data, &mut buffer, &mut meter)
                    }
                    (None, Some(paths)) => {
                        self.write_file(id, paths, data, &mut buffer, &mut meter)
                    }
                    (None, None) if metadata.contains_key(&id) => {
                        let owner = metadata.get(&id).copied();
                        self.write_metadata(id, owner, data, &mut buffer, &mut meter)
                    }
                    (None, None) => read_target(data, control).map(|target| {
                        link_targets.insert(id, target);
                    }),
                }
                .map_err(|error| error.in_item(|| archive.entry_path(id)))?;
                meter.finish_item();
                Ok(Flow::Next)
            },
        )?;
        check_found(&wanted)?;
        meter.finish();
        self.link_targets = link_targets;
        Ok(())
    }

    /// Returns the items with metadata for the new items. `ids` contains the other items
    /// that the extraction reads.
    fn wanted_metadata(&self, ids: &HashSet<EntryId>) -> HashMap<EntryId, EntryId> {
        let archive = self.archive;
        // The metadata alone is no reason to ask for a password.
        let has_password =
            self.options.password.is_some() || ids.iter().any(|id| archive.entry(*id).is_encrypted);
        let folders = self.folders.iter().map(|(id, _)| *id);
        let files = self.targets.values().flatten().map(|(id, _)| *id);
        let owners: HashSet<EntryId> = folders.chain(files).collect();
        let metadata = self.metadata.owners.iter();
        metadata
            .filter(|(id, owner)| {
                owners.contains(owner)
                    && !ids.contains(id)
                    && (has_password || !archive.entry(**id).is_encrypted)
            })
            .map(|(id, owner)| (*id, *owner))
            .collect()
    }

    /// Reads the start of a file with the name of metadata. An ordinary file becomes a new
    /// item. `paths` contains the new paths of its hard links, which are items in any case.
    fn write_suspect(
        &mut self,
        id: EntryId,
        suspect: Suspect,
        mut paths: Vec<(EntryId, PathBuf)>,
        data: &mut Data<'_>,
        buffer: &mut [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let start = match Start::read(data) {
            Ok(start) => start,
            Err(error @ (Error::Damaged { .. } | Error::Unsupported(_))) if paths.is_empty() => {
                log::warn!("cannot read a file with the name of metadata: {error}");
                self.refuse(id, Refusal::Unidentified);
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let mut data = start.followed_by(data);
        if start.is_apple_double() && paths.is_empty() {
            return self.write_metadata(id, suspect.owner, &mut data, buffer, meter);
        }
        if !start.is_apple_double() {
            let name = Path::new(&self.archive.entry(id).name);
            if let Some(reason) = self.archive.entry(id).refusal {
                self.refuse(id, reason);
            } else if self.quarantine.is_some() && self.is_reserved(name)? {
                self.refuse(id, Refusal::ReservedName);
            } else if let Some(path) = self.suspect_path(id, suspect)? {
                paths.push((id, path));
                self.ordinary.insert(id);
            }
        }
        self.write_file(id, paths, &mut data, buffer, meter)
    }

    /// Returns whether the volume uses the name of a new file for the attributes of another
    /// item. A file with such a name cannot have attributes.
    fn is_reserved(&mut self, path: &Path) -> Result<bool, Error> {
        if companion_owner(path).is_none() {
            return Ok(false);
        }
        let has_companions = match self.has_companions {
            Some(known) => known,
            None => has_companions(&self.staging)?,
        };
        self.has_companions = Some(has_companions);
        Ok(has_companions)
    }

    /// Notes a finished file.
    fn add_file(&mut self, id: EntryId, path: PathBuf) {
        if self.ordinary.contains(&id) {
            self.hidden_files.push(path.clone());
        }
        self.metadata.paths.push((id, path));
        self.files += 1;
    }

    /// Writes metadata into its own file. Only notes an item with another content, and ignores
    /// metadata without an owner. A damage of the metadata does not end the extraction.
    fn write_metadata(
        &mut self,
        id: EntryId,
        owner: Option<EntryId>,
        data: &mut Data<'_>,
        buffer: &mut [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let path = self
            .metadata
            .folder
            .join(self.metadata.files.len().to_string());
        let mut file = owner
            .map(|_| File::create(&path))
            .transpose()
            .map_err(Error::file(&path))?;
        let mut start = Start::default();
        let mut is_damaged = false;
        loop {
            let count = match data(buffer) {
                Ok(count) => count,
                Err(error @ (Error::Damaged { .. } | Error::Unsupported(_))) => {
                    log::warn!("cannot read the metadata of an item: {error}");
                    is_damaged = true;
                    break;
                }
                Err(error) => return Err(error),
            };
            if count == 0 {
                break;
            }
            meter.advance(count)?;
            let Some(file) = &mut file else {
                continue;
            };
            start.push(&buffer[..count]);
            self.metadata.bytes += count as u64;
            self.limit
                .check(self.bytes.saturating_add(self.metadata.bytes))?;
            file.write_all(&buffer[..count])
                .map_err(Error::file(&path))?;
        }
        if let Some(owner) = owner {
            if is_damaged || start.is_apple_double() {
                self.metadata.files.insert(owner, path);
            } else {
                self.left_out_files.push(self.archive.entry_path(id));
            }
        }
        Ok(())
    }

    /// Sets the extended attributes of the new files and folders. This step comes before
    /// the times and the permissions of the folders.
    fn restore_attributes(&mut self, control: &Control) -> Result<(), Error> {
        let Some(functions) = self.options.mac_metadata else {
            return Ok(());
        };
        let mut paths = self.folders.clone();
        paths.append(&mut self.metadata.paths);
        paths.retain(|(id, _)| self.metadata.files.contains_key(id));
        for (id, path) in paths {
            control.check()?;
            let source = &self.metadata.files[&id];
            match (functions.unpack_attributes)(source, &path) {
                Ok(has_list) => {
                    if has_list && self.options.restores_access_lists && self.quarantine.is_none() {
                        self.metadata
                            .access_lists
                            .push((path.clone(), source.clone()));
                    }
                }
                Err(error) => {
                    log::warn!("{} has no metadata: {error}", path.display());
                    self.metadata.failures.push(path.clone());
                }
            }
            if self.archive.entry(id).kind != EntryKind::Folder {
                // The new attributes change the time.
                File::open(&path)
                    .and_then(|file| {
                        self.set_attributes(&file, id, DEFAULT_FILE_MODE, OWNER_FILE_MODE)
                    })
                    .map_err(Error::file(&path))?;
            }
        }
        Ok(())
    }

    fn write_file(
        &mut self,
        id: EntryId,
        paths: Vec<(EntryId, PathBuf)>,
        data: &mut Data<'_>,
        buffer: &mut [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let (mut free, mut reserved) = (Vec::new(), Vec::new());
        for (link, path) in paths {
            if !self.is_reserved(&path)? {
                free.push((link, path));
            } else if self.quarantine.is_some() {
                self.refuse(link, Refusal::ReservedName);
            } else {
                reserved.push((link, path));
            }
        }
        // macOS reads the attributes of the other item from a file with metadata, so only an
        // ordinary file needs a check.
        let start = if reserved.is_empty() {
            Start::default()
        } else {
            Start::read(data)?
        };
        let mut data = start.followed_by(data);
        if start.is_apple_double() {
            free.append(&mut reserved);
        }
        // The first file with the data, and the first file of each copy.
        let mut written: Option<PathBuf> = None;
        let mut names: HashMap<Option<usize>, PathBuf> = HashMap::new();
        for (link, path) in free {
            let copy = self.archive.entry(link).copy;
            if let Some(original) = names.get(&copy) {
                let created = create_unique(&path, false, |path| fs::hard_link(original, path));
                if !created.as_ref().is_err_and(is_unsupported) {
                    if let Some(((), path)) = self.accept(link, &path, created)? {
                        self.add_file(link, path);
                    }
                    continue;
                }
            }
            let created = create_unique(&path, false, create_file);
            let Some((file, path)) = self.accept(link, &path, created)? else {
                continue;
            };
            self.write_content(&file, &path, written.as_deref(), &mut data, buffer, meter)?;
            let source = copy.map_or(id, |_| link);
            self.set_attributes(&file, source, DEFAULT_FILE_MODE, OWNER_FILE_MODE)
                .map_err(Error::file(&path))?;
            written.get_or_insert_with(|| path.clone());
            names.entry(copy).or_insert_with(|| path.clone());
            self.add_file(link, path);
        }
        for (link, target) in reserved {
            let folder = self.staging.join(POSTPONED_FOLDER);
            fs::create_dir_all(&folder).map_err(Error::file(&folder))?;
            // macOS creates no file with attributes for a file with a reserved name.
            let source = folder.join(format!("{}{}", mac_metadata::PREFIX, self.postponed.len()));
            let file = create_file(&source).map_err(Error::file(&source))?;
            let earlier = self.bytes;
            self.write_content(&file, &source, written.as_deref(), &mut data, buffer, meter)?;
            let attributes = self.archive.entry(link).copy.map_or(id, |_| link);
            self.set_attributes(&file, attributes, DEFAULT_FILE_MODE, OWNER_FILE_MODE)
                .map_err(Error::file(&source))?;
            written.get_or_insert_with(|| source.clone());
            self.postponed.push(Postponed {
                id: link,
                source,
                target,
                size: self.bytes - earlier,
            });
        }
        Ok(())
    }

    /// Gives the postponed files their names. Refuses a file if the volume needs the name for
    /// the attributes of another item.
    fn place_postponed(&mut self, control: &Control) -> Result<(), Error> {
        for file in std::mem::take(&mut self.postponed) {
            control.check()?;
            let Postponed {
                id,
                source,
                target,
                size,
            } = file;
            let owner = companion_owner(&target).unwrap_or_default();
            // The items without a wrapper get the items in the destination as neighbors.
            let is_top = !self.is_wrapped && target.parent() == Some(&self.root);
            let neighbor = self.destination.join(owner.file_name().unwrap_or_default());
            if exists(&owner) || (is_top && exists(&neighbor)) {
                self.bytes -= size;
                self.refuse(id, Refusal::ReservedName);
                continue;
            }
            let created = create_unique(&target, false, |path| rename_new(&source, path));
            match self.accept(id, &target, created)? {
                Some(((), path)) => self.add_file(id, path),
                None => self.bytes -= size,
            }
        }
        Ok(())
    }

    /// Writes the content of a file. `original` is an earlier file with the same content.
    fn write_content(
        &mut self,
        file: &File,
        path: &Path,
        original: Option<&Path>,
        data: &mut Data<'_>,
        buffer: &mut [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        if let Some(original) = original {
            // The file is a copy, or the volume supports no hard links.
            let mut source = File::open(original).map_err(Error::file(original))?;
            let mut copy = |buffer: &mut [u8]| {
                // The meter counts the data in the archive only once.
                meter.advance(0)?;
                source.read(buffer).map_err(Error::file(original))
            };
            self.write_data(file, path, &mut copy, buffer)
        } else {
            let mut data = |buffer: &mut [u8]| {
                let count = data(buffer)?;
                meter.advance(count)?;
                Ok(count)
            };
            self.write_data(file, path, &mut data, buffer)
        }
    }

    fn write_data(
        &mut self,
        mut file: &File,
        path: &Path,
        data: &mut Data<'_>,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        loop {
            let count = data(buffer)?;
            if count == 0 {
                return Ok(());
            }
            self.bytes += count as u64;
            self.limit
                .check(self.bytes.saturating_add(self.metadata.bytes))?;
            file.write_all(&buffer[..count])
                .map_err(Error::file(path))?;
        }
    }

    /// Creates the links, and removes the ones that lead outside. Also gives the postponed files
    /// their names.
    fn write_links(&mut self, control: &Control) -> Result<(), Error> {
        let mut links = Vec::new();
        for (id, path) in std::mem::take(&mut self.symlinks) {
            control.check()?;
            let known = self.archive.entry(id).link_target.clone();
            let target = match known {
                Some(target) => target,
                None => match self.link_targets.remove(&id) {
                    Some(Some(target)) => target,
                    Some(None) => {
                        self.refuse(id, Refusal::TooLong);
                        continue;
                    }
                    None => continue,
                },
            };
            let created = create_unique(&path, false, |path| symlink(&target, path));
            if let Some((_, path)) = self.accept(id, &path, created)? {
                links.push((id, path, target));
            }
        }
        // A link can have the name that a postponed file belongs to, or lead to such a file.
        self.place_postponed(control)?;
        // The check needs all links, because one link can lead through another.
        let mut dangerous = Vec::new();
        for (id, path, target) in &links {
            control.check()?;
            if !self.is_inside(path, target) {
                dangerous.push((*id, path));
            }
        }
        for (id, path) in &dangerous {
            fs::remove_file(path).map_err(Error::file(path))?;
            self.refuse(*id, Refusal::LinkOutside);
        }
        let removed: HashSet<&Path> = dangerous.iter().map(|(_, path)| path.as_path()).collect();
        for paths in [&mut self.renamed, &mut self.tops] {
            paths.retain(|path| !removed.contains(path.as_path()));
        }
        Ok(())
    }

    /// Returns whether a link on the disk leads to an extracted item.
    fn is_inside(&self, link: &Path, target: &str) -> bool {
        let parents = link.ancestors().skip(1);
        let mut folder: Vec<_> = parents
            .take_while(|folder| *folder != self.root)
            .map(|folder| Some(folder.to_owned()))
            .collect();
        folder.reverse();
        let end = resolve_link(folder, target, |folder, name| {
            let path = folder.unwrap_or(&self.root).join(name);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_symlink() => match fs::read_link(&path) {
                    Ok(target) => Found::Link(target.to_string_lossy().into_owned()),
                    Err(_) => Found::Nothing,
                },
                Ok(_) => Found::Item(path),
                Err(_) => Found::Nothing,
            }
        });
        // Other files of the user are next to the items without a wrapper.
        end.is_some_and(|items| self.is_wrapped || items.first().is_some_and(Option::is_some))
    }

    /// Sets the attributes of the folders. New content would change the times, and
    /// needs write access, so this step is the last one.
    fn finish_folders(&self) -> Result<(), Error> {
        for (id, path) in self.folders.iter().rev() {
            File::open(path)
                .and_then(|folder| {
                    self.set_attributes(&folder, *id, DEFAULT_FOLDER_MODE, OWNER_FOLDER_MODE)
                })
                .map_err(Error::file(path))?;
        }
        if self.is_wrapped {
            File::open(&self.root)
                .and_then(|folder| set_quarantine(&folder, self.quarantine.as_deref()))
                .map_err(Error::file(&self.root))?;
        }
        Ok(())
    }

    fn set_attributes(
        &self,
        file: &File,
        id: EntryId,
        default_mode: u32,
        owner_mode: u32,
    ) -> io::Result<()> {
        let entry: &Entry = self.archive.entry(id);
        set_quarantine(file, self.quarantine.as_deref())?;
        if let Some(modified) = entry.modified {
            let modified = SystemTime::try_from(modified).map_err(io::Error::other)?;
            file.set_times(FileTimes::new().set_modified(modified))?;
        }
        let mode = entry.mode.map_or(default_mode, u32::from);
        file.set_permissions(Permissions::from_mode(mode & MODE_MASK | owner_mode))
    }
}

/// Creates a file that only the user can read.
fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(OWNER_FILE_MODE)
        .open(path)
}

/// Reads the target of a link from the data of its record. Returns `None` if the target
/// is too long.
fn read_target(data: &mut Data<'_>, control: &Control) -> Result<Option<String>, Error> {
    let mut target = Vec::new();
    let mut buffer = [0; LONGEST_PATH + 1];
    loop {
        control.check()?;
        let count = data(&mut buffer)?;
        if count == 0 {
            break;
        }
        // A decoder can need the end of the data for the next record.
        if target.len() <= LONGEST_PATH {
            target.extend_from_slice(&buffer[..count]);
        }
    }
    if target.len() > LONGEST_PATH {
        return Ok(None);
    }
    String::from_utf8(target)
        .map(Some)
        .map_err(|_| Error::damaged("the target of the link is invalid"))
}

/// Returns the paths after the move of the items at the top. A skipped item has no
/// new path.
fn final_paths(paths: &[PathBuf], placed: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let placed: HashMap<&Path, &Path> = placed
        .iter()
        .map(|(old, new)| (old.as_path(), new.as_path()))
        .collect();
    let mut paths: Vec<PathBuf> = paths
        .iter()
        .filter_map(|path| {
            let top = path.ancestors().find(|top| placed.contains_key(top))?;
            let rest = path.strip_prefix(top).ok()?;
            Some(placed[top].components().chain(rest.components()).collect())
        })
        .collect();
    paths.sort_unstable();
    paths
}

/// Reads the quarantine attribute of a file.
fn quarantine(path: &Path) -> Option<Vec<u8>> {
    let mut value = vec![0; LONGEST_QUARANTINE];
    let length = rustix::fs::getxattr(path, QUARANTINE, &mut value[..]).ok()?;
    value.truncate(length);
    Some(value)
}

fn set_quarantine(file: &File, value: Option<&[u8]>) -> io::Result<()> {
    if let Some(value) = value {
        rustix::fs::fsetxattr(file, QUARANTINE, value, XattrFlags::empty())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A volume with 1 TB of free space.
    const LARGE: Volume = Volume {
        size: 1 << 40,
        free: 1 << 40,
    };

    #[test]
    fn the_limit_depends_on_the_archive() {
        let limit = |allows| Limit::new(10 << 20, LARGE, allows);
        let suspicious = |size| matches!(limit(false).check(size), Err(Error::SuspiciousSize));
        assert!(!suspicious((10 << 20) * MAXIMUM_RATIO));
        assert!(suspicious((10 << 20) * MAXIMUM_RATIO + 1));
        assert!(limit(true).check(u64::MAX >> 30).is_ok());
        // A small archive can contain many zeros.
        let small = Limit::new(1000, LARGE, false);
        assert!(small.check(HARMLESS_SIZE).is_ok());
        assert!(small.check(HARMLESS_SIZE + 1).is_err());
    }

    #[test]
    fn some_space_stays_free() {
        let limit = |size, free| Limit::new(1 << 30, Volume { size, free }, false);
        let large = limit(1 << 40, SPACE_RESERVE + 10);
        assert!(large.check(10).is_ok());
        let error = large.check(11).unwrap_err();
        assert!(matches!(
            error,
            Error::NotEnoughSpace { needed, available }
                if needed == SPACE_RESERVE + 11 && available == SPACE_RESERVE + 10
        ));
        // The text never shows two equal numbers.
        let text = error.to_string();
        assert!(
            text.contains("needs 269 MB, and 268 MB are available"),
            "{text}"
        );
        // A small volume, such as an old USB flash drive, is usable.
        let small = limit(40_000_000, 1_000_000);
        assert!(small.check(600_000).is_ok());
        assert!(small.check(600_001).is_err());
        let full = limit(40_000_000, 0);
        assert!(full.check(0).is_ok());
        assert!(full.check(1).is_err());
    }
}
