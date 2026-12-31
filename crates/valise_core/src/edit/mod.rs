//! Changes the content of an archive.
//!
//! The function writes a new file next to the archive, checks it, and replaces the archive
//! at the end. An error leaves the archive without a change.

mod compare;
pub(crate) mod plan;
mod seven_zip;
mod tar;
mod zip;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
};

use unicode_normalization::UnicodeNormalization as _;

use self::{
    compare::{Comparison, Digest},
    plan::{Plan, describe},
};
use crate::{
    AccessLists, Archive, Control, CreateFormat, CreateOptions, EntryId, EntryKind, Error,
    ExistingItem, LeftOutItem, Level, MacMetadata, OpenOptions, Progress, Trash,
    archive::BUFFER_SIZE,
    control::Meter,
    create::{FoundItem, Job, METADATA_FOLDER, Source, Sources, Unreadable, measure},
    files::{Moves, copy_attributes, numbered, sync},
    format::{Container, Flow, Wanted},
    mac_metadata,
    safety::split_path,
    staging::Staging,
    tree::to_nfc,
};

/// Changes of the content of an archive that are not saved yet.
///
/// The names in a folder stay different, also if the letters differ only in their case.
#[derive(Clone, Debug)]
pub struct Changes {
    archive: Archive,
    /// The removed items. They do not contain the content of a removed folder.
    removed: HashSet<EntryId>,
    /// The new names.
    names: HashMap<EntryId, String>,
    additions: Vec<Addition>,
}

/// A file or a folder that [`Changes`] add to an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addition {
    /// The path on the disk.
    pub path: PathBuf,
    /// The folder in the archive. `None` means the top.
    pub folder: Option<EntryId>,
    /// The name in the archive.
    pub name: String,
}

/// The options for [`Changes::save`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditOptions {
    /// The password of an encrypted archive. New files get the same password.
    pub password: Option<String>,
    /// The strength of the compression for new files.
    pub level: Level,
    /// The names of files and folders that stay outside. "*" stands for any text.
    pub exclusions: Vec<String>,
    /// The functions that keep the metadata of new files. `None` adds them without it.
    pub mac_metadata: Option<MacMetadata>,
    /// The function that keeps the access control list of the archive itself. `None` drops
    /// the list.
    pub access_lists: Option<AccessLists>,
    /// The trash for the old archive. An error of the trash, or no trash at all, ends the
    /// operation, and the old archive stays.
    pub trash: Option<Trash>,
    /// The files that Valise deletes if their volume has no trash. Ask the user after
    /// [`Error::NotReplaced`], and pass the files of the error.
    pub may_delete: Vec<ExistingItem>,
    /// The folder for a small record of the running operation. [`crate::recover`] needs it
    /// after a crash to move the old archive back.
    pub recovery_folder: Option<PathBuf>,
}

/// The result of [`Changes::save`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// The content of the new folders that stayed outside. See [`Changes::left_out`].
    pub left_out: Vec<LeftOutItem>,
}

/// The content of the new archive for [`Changes::check`].
struct Expected<'a> {
    plan: &'a Plan<'a>,
    sources: &'a [Source],
    password: Option<&'a str>,
    /// The data of a tar archive without its compression.
    digest: Option<Digest>,
    /// The size of all items in bytes.
    size: u64,
}

impl Archive {
    /// Returns an error if Valise cannot change the content of the archive. The text tells
    /// the user the reason.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unsupported`] for a split archive, for a damaged archive, and for a
    /// format that Valise cannot write.
    pub fn check_changeable(&self) -> Result<(), Error> {
        let reason = if self.files().len() > 1 || self.volumes().is_split_zip {
            "Valise cannot change a split archive".to_owned()
        } else if self.damage().is_some() {
            "Valise cannot change a damaged archive".to_owned()
        } else {
            match self.container() {
                Container::Zip { .. } | Container::SevenZip { .. } | Container::Tar { .. } => {
                    return Ok(());
                }
                Container::OtherTar => {
                    "Valise cannot change a tar archive with this compression".to_owned()
                }
                Container::ReadOnly => {
                    format!(
                        "Valise cannot change an archive with the format “{}”",
                        self.format()
                    )
                }
            }
        };
        Err(Error::Unsupported(format!(
            "{reason}. Extract the files, and create a new archive"
        )))
    }
}

impl Changes {
    /// Starts without a change.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Archive::check_changeable`].
    pub fn new(archive: Archive) -> Result<Self, Error> {
        archive.check_changeable()?;
        Ok(Self {
            archive,
            removed: HashSet::new(),
            names: HashMap::new(),
            additions: Vec::new(),
        })
    }

    /// Returns the archive with the old content.
    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    /// Returns whether [`Self::save`] would have no effect.
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.names.is_empty() && self.additions.is_empty()
    }

    /// Returns the removed items without the content of removed folders.
    pub fn removed(&self) -> impl Iterator<Item = EntryId> {
        self.removed.iter().copied()
    }

    /// Returns the items with a new name.
    pub fn renamed(&self) -> impl Iterator<Item = EntryId> {
        let ids = self.names.keys().copied();
        ids.filter(|id| !self.is_removed(*id))
    }

    /// Returns the new files and folders in the order of their addition.
    pub fn additions(&self) -> &[Addition] {
        &self.additions
    }

    /// Returns whether an item or a folder around it is removed.
    pub fn is_removed(&self, id: EntryId) -> bool {
        self.removal(id).is_some()
    }

    /// Returns the outermost removed folder around an item, or the item itself.
    fn removal(&self, id: EntryId) -> Option<EntryId> {
        std::iter::successors(Some(id), |id| self.archive.entry(*id).parent)
            .filter(|id| self.removed.contains(id))
            .last()
    }

    /// Returns the new name of an item, or `None` if the name stays.
    pub fn new_name(&self, id: EntryId) -> Option<&str> {
        self.names.get(&id).map(String::as_str)
    }

    /// Returns the name of an item after the changes.
    pub fn name(&self, id: EntryId) -> &str {
        self.new_name(id)
            .unwrap_or_else(|| &self.archive.entry(id).name)
    }

    /// Removes an item together with its content, and also the additions inside it.
    pub fn remove(&mut self, id: EntryId) {
        if self.is_removed(id) {
            return;
        }
        self.removed.insert(id);
        let mut additions = std::mem::take(&mut self.additions);
        additions.retain(|addition| addition.folder.is_none_or(|id| !self.is_removed(id)));
        self.additions = additions;
    }

    /// Takes back the removal of an item or of the folder around it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::AlreadyExists`] if another item got the name in the meantime.
    pub fn restore(&mut self, id: EntryId) -> Result<(), Error> {
        let Some(id) = self.removal(id) else {
            return Ok(());
        };
        let folder = self.archive.entry(id).parent;
        let name = self.name(id).to_owned();
        self.check_free(&name, folder, id)?;
        self.removed.remove(&id);
        Ok(())
    }

    /// Changes the name of an item. The old name takes the change back.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidName`] if a file cannot have the name. Returns
    /// [`Error::AlreadyExists`] if another item in the folder has it.
    pub fn rename(&mut self, id: EntryId, name: &str) -> Result<(), Error> {
        // Programs for Windows treat "\" as the separator of a path.
        let is_valid = !name.contains(['/', '\\'])
            && split_path(name).is_ok_and(|parts| matches!(parts.as_slice(), [_]));
        if !is_valid {
            return Err(Error::InvalidName(name.to_owned()));
        }
        let entry = self.archive.entry(id);
        self.check_free(name, entry.parent, id)?;
        if entry.name == name {
            self.names.remove(&id);
        } else {
            self.names.insert(id, to_nfc(name.into()));
        }
        Ok(())
    }

    /// Returns the names of new files that exist in the folder.
    pub fn conflicts(&self, paths: &[PathBuf], folder: Option<EntryId>) -> Vec<String> {
        let taken = self.taken(self.stable_folder(folder));
        let names = paths.iter().filter_map(|path| file_name(path));
        names
            .filter(|name| taken.contains_key(&key(name)))
            .collect()
    }

    /// Returns the number of items inside the folders that [`Self::add`] would replace. The
    /// new items do not combine with the content of a replaced folder.
    pub fn replaced_content(&self, paths: &[PathBuf], folder: Option<EntryId>) -> usize {
        let taken = self.taken(self.stable_folder(folder));
        let names = paths.iter().filter_map(|path| file_name(path));
        let names: HashSet<String> = names.map(|name| key(&name)).collect();
        let replaced = names.iter().filter_map(|name| *taken.get(name)?);
        let mut rest: Vec<EntryId> = replaced.collect();
        let mut count = 0;
        while let Some(id) = rest.pop() {
            let children = self.archive.entry(id).children.iter();
            let children = children.filter(|id| !self.removed.contains(id));
            let additions = self.additions.iter();
            let additions = additions.filter(|addition| addition.folder == Some(id));
            count += children.clone().count() + additions.count();
            rest.extend(children);
        }
        count
    }

    /// Returns the number of items that [`Self::save`] drops without a request of the user.
    /// A ZIP archive can contain earlier items with the path of a later one. The list of
    /// the archive does not contain them, and a copy keeps only the latest one.
    pub fn dropped_items(&self) -> usize {
        match self.archive.container() {
            Container::Zip { earlier_items } => *earlier_items,
            _ => 0,
        }
    }

    /// Adds files and folders with their content. A name that exists in the folder gets a
    /// number, or replaces the item if `replaces` is true.
    ///
    /// The function does not read the files. [`Self::save`] reads them.
    pub fn add(&mut self, paths: &[PathBuf], folder: Option<EntryId>, replaces: bool) {
        let folder = self.stable_folder(folder);
        let old = self.taken(folder);
        let mut names: HashSet<String> = old.keys().cloned().collect();
        if replaces {
            for name in paths.iter().filter_map(|path| file_name(path)) {
                names.remove(&key(&name));
                if let Some(Some(id)) = old.get(&key(&name)) {
                    self.remove(*id);
                }
                self.additions
                    .retain(|other| other.folder != folder || key(&other.name) != key(&name));
            }
        }
        for path in paths {
            let Some(first) = file_name(path) else {
                continue;
            };
            let mut name = first.clone();
            let mut number = 2;
            while !names.insert(key(&name)) {
                let next = numbered(Path::new(&first), number, path.is_dir());
                name = next.to_string_lossy().into_owned();
                number += 1;
            }
            self.additions.push(Addition {
                path: path.clone(),
                folder,
                name,
            });
        }
    }

    /// Takes back the addition with a position in [`Self::additions`].
    ///
    /// # Panics
    ///
    /// Panics if the position does not exist.
    pub fn discard_addition(&mut self, index: usize) {
        self.additions.remove(index);
    }

    /// Returns the folder, or the first folder around it that stays.
    fn stable_folder(&self, folder: Option<EntryId>) -> Option<EntryId> {
        let folder = match self.removal(folder?) {
            Some(removed) => self.archive.entry(removed).parent?,
            None => folder?,
        };
        let entry = self.archive.entry(folder);
        if entry.kind == EntryKind::Folder {
            Some(folder)
        } else {
            entry.parent
        }
    }

    /// Returns the names in a folder after the changes. The value is `None` for an addition.
    fn taken(&self, folder: Option<EntryId>) -> HashMap<String, Option<EntryId>> {
        let children = match folder {
            Some(id) => &self.archive.entry(id).children,
            None => self.archive.roots(),
        };
        let children = children.iter().filter(|id| !self.removed.contains(id));
        let additions = self.additions.iter();
        let additions = additions.filter(|addition| addition.folder == folder);
        children
            .map(|id| (key(self.name(*id)), Some(*id)))
            .chain(additions.map(|addition| (key(&addition.name), None)))
            .collect()
    }

    /// Returns an error if another item than `id` has the name.
    fn check_free(&self, name: &str, folder: Option<EntryId>, id: EntryId) -> Result<(), Error> {
        match self.taken(folder).get(&key(name)) {
            Some(other) if *other != Some(id) => Err(Error::AlreadyExists(name.into())),
            _ => Ok(()),
        }
    }

    /// Returns the content of the new folders that [`Self::save`] leaves out. The exclusions
    /// in the options do not concern the new items themselves.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotAdded`] if the archive cannot contain a new item itself. Returns
    /// other errors if an item does not exist.
    pub fn left_out(
        &self,
        options: &EditOptions,
        control: &Control,
    ) -> Result<Vec<LeftOutItem>, Error> {
        let path = self.archive.volumes().first();
        let options = CreateOptions {
            exclusions: options.exclusions.clone(),
            ..CreateOptions::default()
        };
        Ok(self.sources(&options, path, control)?.left_out)
    }

    /// Writes the archive with all changes, checks it, and replaces the old archive. All
    /// [`EntryId`]s become invalid, so open the archive again.
    ///
    /// A ZIP archive and a 7z archive keep the compressed data of unchanged items, except
    /// for the items that 7z compressed together with a removed one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PasswordRequired`] or [`Error::WrongPassword`] for an encrypted
    /// archive. Returns [`Error::NotAdded`] if the archive cannot contain a new item. Returns [`Error::NotSaved`] if the new archive is not intact. Returns
    /// [`Error::NotReplaced`] if the volume has no trash for the old archive, and
    /// [`Error::TrashFailed`] if the archive cannot move to it. Returns other errors if a file is not readable. The old archive stays after each error.
    pub fn save(&self, options: &EditOptions, control: &Control) -> Result<Saved, Error> {
        control.check()?;
        let volumes = self.archive.volumes();
        volumes.check_unchanged()?;
        // The new file replaces the archive itself, and not a link to it.
        let path = volumes
            .first()
            .canonicalize()
            .map_err(Error::file(volumes.first()))?;
        let create_options = self.create_options(options, control)?;
        let plan = Plan::new(self, create_options.password.as_deref(), control)?;
        let Sources {
            items: mut sources,
            left_out,
        } = self.sources(&create_options, &path, control)?;
        if plan.is_empty() && sources.is_empty() {
            return Err(Error::NothingRemains);
        }
        let folder = path.parent().unwrap_or(Path::new("/"));
        let mut staging = Staging::new(folder, options.recovery_folder.as_deref())?;
        if let Some(functions) = options.mac_metadata {
            sources = add_metadata(
                sources,
                &plan,
                functions,
                &create_options,
                &staging,
                control,
            )?;
        }
        let new = staging.path().join(path.file_name().unwrap_or_default());

        // The check reads all data again.
        let size = plan.size() + measure(&sources).1;
        let total = size.saturating_mul(2);
        let job = Job {
            sources: &sources,
            options: &create_options,
            control,
            destination: &path,
            ahead: None,
            meter: RefCell::new(Meter::new(control, Some(total), None)),
            failure: RefCell::new(None),
        };
        let digest = self.write(&job, &plan, &new)?;
        copy_attributes(&path, &new)?;
        let expected = Expected {
            plan: &plan,
            sources: &sources,
            password: create_options.password.as_deref(),
            digest,
            size,
        };
        self.check(&new, &expected, control)?;

        volumes.check_unchanged()?;
        control.check()?;
        let mut moves = Moves::new(&mut staging, control);
        let old = moves.put_aside(&path).map_err(Error::file(&path))?;
        // The list can forbid a move. The move of the old archive proves the opposite.
        if let Some(lists) = options.access_lists {
            (lists.copy)(&old, &new).map_err(Error::file(&path))?;
        }
        moves.rename(&new, &path).map_err(Error::file(&path))?;
        moves.trash_replaced(options.trash.as_ref(), &options.may_delete)?;
        moves.finish();
        Ok(Saved { left_out })
    }

    /// Returns the options for the new files. The function also checks the password.
    fn create_options(
        &self,
        options: &EditOptions,
        control: &Control,
    ) -> Result<CreateOptions, Error> {
        let (format, encrypts_names) = match self.archive.container() {
            Container::SevenZip { hides_names, .. } => (CreateFormat::SevenZip, *hides_names),
            Container::Tar { format, .. } => (format.unwrap_or(CreateFormat::TarGz), false),
            _ => (CreateFormat::Zip, false),
        };
        let password = options.password.clone().filter(|text| !text.is_empty());
        let is_encrypted = encrypts_names || self.archive.is_encrypted();
        if is_encrypted {
            if password.is_none() {
                return Err(Error::PasswordRequired);
            }
            self.test_password(password.as_deref(), control)?;
        }
        Ok(CreateOptions {
            format,
            level: options.level,
            password: password.filter(|_| is_encrypted),
            encrypts_names,
            exclusions: options.exclusions.clone(),
            ..CreateOptions::default()
        })
    }

    /// Reads the smallest encrypted file to its end. Only the end proves the password, and a
    /// new file with another password would be lost for the user.
    fn test_password(&self, password: Option<&str>, control: &Control) -> Result<(), Error> {
        let archive = &self.archive;
        let mut files: Vec<(Option<u64>, usize)> = archive
            .ids()
            .map(|id| archive.entry(id))
            .filter(|entry| entry.is_encrypted && entry.kind == EntryKind::File)
            .filter_map(|entry| Some((entry.size, entry.record?)))
            .collect();
        // The old encryption of ZIP has no reliable check for an empty file.
        files.sort_unstable_by_key(|(size, record)| (size.unwrap_or(0) == 0, *size, *record));
        let mut buffer = vec![0; BUFFER_SIZE];
        for (_, record) in files {
            let mut wanted = Wanted::new([record]);
            let reader = archive.volumes().reader(control);
            let mut is_proven = false;
            let result = archive.visit(
                reader,
                &mut wanted,
                password,
                control,
                false,
                &mut |_, read| {
                    while read(&mut buffer)? > 0 {}
                    is_proven = true;
                    Ok(Flow::Stop)
                },
            );
            match result {
                Ok(()) if is_proven => return Ok(()),
                // Another file can prove the password. The user can remove a damaged file.
                Ok(()) | Err(Error::Damaged { .. } | Error::Unsupported(_)) => {}
                Err(error) => return Err(error),
            }
        }
        if self.additions.is_empty() {
            return Ok(());
        }
        Err(Error::Unsupported(
            "Valise cannot check the password, because no encrypted file of the archive is \
             readable. Create a new archive for the new files"
                .to_owned(),
        ))
    }

    /// Finds the new files with their paths in the archive. The user knows the names of the
    /// new items, so the archive must contain them.
    fn sources(
        &self,
        options: &CreateOptions,
        path: &Path,
        control: &Control,
    ) -> Result<Sources, Error> {
        let additions = self.additions.iter().rev();
        let items = additions.map(|addition| FoundItem {
            path: addition.path.clone(),
            original: addition.name.clone(),
            name: match addition.folder {
                Some(folder) => format!("{}/{}", self.path(folder), addition.name),
                None => addition.name.clone(),
            },
            is_required: true,
        });
        Sources::collect(
            items.collect(),
            options,
            &[path.to_owned()],
            Unreadable::StaysOutside,
            control,
        )
    }

    /// Returns the path of an item after the changes.
    pub fn path(&self, id: EntryId) -> String {
        let ids = std::iter::successors(Some(id), |id| self.archive.entry(*id).parent);
        let mut parts: Vec<&str> = ids.map(|id| self.name(id)).collect();
        parts.reverse();
        parts.join("/")
    }

    /// Writes the new archive. The result describes the data of a tar archive.
    fn write(&self, job: &Job<'_>, plan: &Plan<'_>, path: &Path) -> Result<Option<Digest>, Error> {
        let archive = &self.archive;
        // The change of a ZIP archive also reads the new file.
        let mut options = File::options();
        let file = options.read(true).write(true).create_new(true).open(path);
        let file = file.map_err(Error::file(path))?;
        let output = BufWriter::with_capacity(BUFFER_SIZE, file);
        let mut digest = None;
        let output = match archive.container() {
            Container::SevenZip { archive: list, .. } => {
                seven_zip::write(job, archive, list, plan, output)
            }
            Container::Tar { format, positions } => {
                let input = tar::Input { archive, positions };
                tar::write(job, &input, plan, *format, output).map(|(output, found)| {
                    digest = Some(found);
                    output
                })
            }
            _ => zip::write(job, archive, plan, output),
        }?;
        let mut file = output
            .into_inner()
            .map_err(|error| job.fail(error.into_error()))?;
        if matches!(archive.container(), Container::Zip { .. }) {
            zip::restore_flags(job, archive, plan, &mut file)?;
        }
        // The old archive can be the only other copy, and the trash is not a must.
        sync(&file).map_err(|error| job.fail(error))?;
        Ok(digest)
    }

    /// Opens the new archive, and compares its list with the expected one. The function
    /// compares the copied data with the old archive, and reads all other data.
    fn check(&self, path: &Path, expected: &Expected<'_>, control: &Control) -> Result<(), Error> {
        let not_saved = |item, error: &Error| Error::NotSaved {
            item,
            reason: crate::error::sentence(&error.to_string()),
        };
        let open_options = OpenOptions {
            password: expected.password.map(str::to_owned),
            language: None,
        };
        let archive = match Archive::open(path, &open_options, control) {
            Err(error @ (Error::Damaged { .. } | Error::NotAnArchive(_))) => {
                return Err(not_saved(None, &error));
            }
            result => result?,
        };
        let mut descriptions = expected.plan.descriptions();
        descriptions.extend(expected.sources.iter().map(Source::description));
        descriptions.sort_unstable();
        let encoding = self.archive.current_encoding();
        let records = archive.records().iter();
        let mut found: Vec<_> = records
            .map(|record| describe(record, record.name.decode(encoding)))
            .collect();
        found.sort_unstable();
        if archive.damage().is_some() || found != descriptions {
            return Err(Error::NotSaved {
                item: None,
                reason: "The list of the content is different.".to_owned(),
            });
        }
        match self.check_data(&archive, expected, control) {
            Err(error @ Error::Damaged { .. }) => Err(not_saved(None, &error)),
            result => result,
        }
    }

    /// Checks the data of the new archive. See [`Self::check`].
    fn check_data(
        &self,
        new: &Archive,
        expected: &Expected<'_>,
        control: &Control,
    ) -> Result<(), Error> {
        let Expected {
            plan,
            password,
            size,
            ..
        } = *expected;
        // The write of the archive was the first half of the work.
        let done = |bytes| Progress {
            bytes: size + bytes,
            total_bytes: Some(size.saturating_mul(2)),
            ..Progress::default()
        };
        let step = control.next_step(done(0));
        if let Some(digest) = &expected.digest {
            return tar::compare(new, digest, size, &step);
        }
        let mut comparison = Comparison::new(&self.archive, new, &step);
        let compared = match (self.archive.container(), new.container()) {
            (
                Container::SevenZip { archive: old, .. },
                Container::SevenZip { archive: new, .. },
            ) => seven_zip::compare(&mut comparison, old, new, plan),
            _ => zip::compare(&mut comparison, plan),
        }?;
        let done = done(comparison.size());
        let is_wanted = |record: usize| !compared.contains(&record);
        let result = new.verify_records(is_wanted, password, &control.next_step(done))?;
        let mut items = result.damaged.into_iter().chain(result.unsupported);
        let (item, reason) = match (items.next(), result.archive_damage) {
            (None, None) => return Ok(()),
            (Some(item), _) => (Some(item.path), item.reason),
            (None, Some(reason)) => (None, reason),
        };
        Err(Error::NotSaved {
            item,
            reason: crate::error::sentence(&reason),
        })
    }
}

/// Adds the metadata of the Mac to the new files. An item of the archive with the same path
/// stays instead.
fn add_metadata(
    sources: Vec<Source>,
    plan: &Plan<'_>,
    functions: MacMetadata,
    options: &CreateOptions,
    staging: &Staging,
    control: &Control,
) -> Result<Vec<Source>, Error> {
    let folder = staging.path().join(METADATA_FOLDER);
    let mut sources =
        mac_metadata::add_sources(sources, functions, options.format, &folder, control)?;
    let taken: HashSet<String> = plan
        .descriptions()
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    sources.retain(|source| !source.path.starts_with(&folder) || !taken.contains(&source.name));
    Ok(sources)
}

/// Returns the name of a new file in the archive.
fn file_name(path: &Path) -> Option<String> {
    Some(to_nfc(path.file_name()?.to_string_lossy()))
}

/// Returns a text that is equal for two names that the disk of most Macs treats as equal.
fn key(name: &str) -> String {
    name.to_lowercase().nfc().collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{create, format::library::read_tar};

    #[test]
    fn the_check_finds_a_wrong_copy() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        // Data without a pattern, so that no format makes it much smaller.
        let mut state = 1_u32;
        let mut next = || {
            state = state.wrapping_mul(0x915f_77f5).wrapping_add(1);
            state.to_be_bytes()[0]
        };
        let data: Vec<u8> = (0..10_000).map(|_| next()).collect();
        fs::write(path("a"), &data).unwrap();
        for format in [
            CreateFormat::Zip,
            CreateFormat::SevenZip,
            CreateFormat::TarGz,
        ] {
            let old = path(&format!("old.{}", format.extension()));
            let options = CreateOptions {
                format,
                ..CreateOptions::default()
            };
            let control = Control::default();
            create(&[path("a")], &old, &options, &control).unwrap();
            let archive = Archive::open(&old, &OpenOptions::default(), &control).unwrap();
            let digest = matches!(archive.container(), Container::Tar { .. }).then(|| {
                let mut digest = Digest::default();
                read_tar(archive.volumes(), &control, &mut |data| {
                    digest.update(data);
                    Ok(())
                })
                .unwrap();
                digest
            });
            let changes = Changes::new(archive).unwrap();
            let plan = Plan::new(&changes, None, &control).unwrap();
            let expected = Expected {
                plan: &plan,
                sources: &[],
                password: None,
                digest,
                size: plan.size(),
            };
            let check = |path: &Path| changes.check(path, &expected, &control);
            check(&old).unwrap();

            let mut wrong = fs::read(&old).unwrap();
            // The data of the file needs most of the archive.
            let position = wrong.len() / 2;
            wrong[position] ^= 1;
            let new = path(&format!("new.{}", format.extension()));
            fs::write(&new, wrong).unwrap();
            let error = check(&new).unwrap_err();
            assert!(
                matches!(error, Error::NotSaved { .. }),
                "{format:?}: {error}"
            );
        }
    }
}
