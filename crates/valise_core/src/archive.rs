//! An open archive.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Control, Entry, EntryId, EntryKind, Error, NameEncoding,
    control::Meter,
    detect_encoding,
    format::{self, Container, Data, Flow, Listing, Request, Wanted, error_reason},
    tree::{RawName, Record, Tree},
    volumes::{VolumeReader, Volumes},
};

/// The size of the buffer for decompressed data.
pub(crate) const BUFFER_SIZE: usize = 256 * 1024;

/// The options for [`Archive::open`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenOptions {
    /// The password. Only an archive with encrypted names needs it.
    pub password: Option<String>,
    /// The preferred language of the user, such as "ja-JP". It helps to find the
    /// encoding of short names.
    pub language: Option<String>,
}

/// An open archive. A clone is cheap, and shares the content.
#[derive(Clone, Debug)]
pub struct Archive {
    shared: Arc<Shared>,
    tree: Arc<Tree>,
    encoding: NameEncoding,
}

#[derive(Debug)]
struct Shared {
    path: PathBuf,
    volumes: Volumes,
    listing: Listing,
    /// Whether another encoding can change a name.
    has_unknown_encoding: bool,
}

/// The start of a file for a preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The first bytes of the file.
    pub data: Vec<u8>,
    /// Whether `data` contains the whole file.
    pub is_complete: bool,
}

/// The result of [`Archive::verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
    /// The number of files and links without an error.
    pub intact: usize,
    /// The files with an error in the order of the archive.
    pub damaged: Vec<DamagedItem>,
    /// The files that Valise cannot read, because it does not support their method. They can
    /// be intact or damaged. The order is the order of the archive.
    pub unsupported: Vec<DamagedItem>,
    /// The reason if the checksum of the whole archive is wrong, but Valise cannot
    /// tell which items are damaged.
    pub archive_damage: Option<String>,
}

impl Verification {
    /// Returns whether Valise read all files without an error.
    pub fn is_intact(&self) -> bool {
        self.damaged.is_empty() && self.unsupported.is_empty() && self.archive_damage.is_none()
    }
}

/// A file that Valise cannot read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DamagedItem {
    /// The item.
    pub entry: EntryId,
    /// The path in the archive.
    pub path: String,
    /// The explanation of the decoder.
    pub reason: String,
}

impl Archive {
    /// Reads the list of the content. A compressed tar archive has no list, so the
    /// function reads the whole file in this case.
    ///
    /// `path` can be any part of a split archive.
    ///
    /// # Errors
    ///
    /// Returns [`Error::PasswordRequired`] if the names are encrypted. Returns
    /// other errors if the file is not a supported archive.
    pub fn open(path: &Path, options: &OpenOptions, control: &Control) -> Result<Self, Error> {
        control.check()?;
        let volumes = Volumes::find(path)?;
        let password = options.password.as_deref().filter(|text| !text.is_empty());
        let listing = {
            let reader = volumes.reader(control);
            format::list(&volumes, reader, password, control)?
        };
        let unknown = listing
            .records
            .iter()
            .filter_map(|record| match &record.name {
                RawName::Bytes(name) if !name.is_ascii() => Some(name.as_slice()),
                _ => None,
            });
        let has_unknown_encoding = unknown.clone().next().is_some();
        let encoding = detect_encoding(unknown, options.language.as_deref());
        Ok(Self {
            tree: Arc::new(Tree::new(&listing.records, encoding, control)?),
            encoding,
            shared: Arc::new(Shared {
                path: path.to_owned(),
                volumes,
                listing,
                has_unknown_encoding,
            }),
        })
    }

    /// Returns the path that the caller opened.
    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    /// Returns the files of the archive. A split archive has more than one.
    pub fn files(&self) -> Vec<PathBuf> {
        self.shared.volumes.paths().map(Path::to_owned).collect()
    }

    /// Checks that no other program changed a file of the archive after [`Self::open`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Changed`] for a changed file, or another error for a file that the
    /// function cannot examine.
    pub fn check_unchanged(&self) -> Result<(), Error> {
        self.volumes().check_unchanged()
    }

    /// Returns the size of all files of the archive in bytes.
    pub fn file_size(&self) -> u64 {
        self.shared.volumes.length()
    }

    /// Returns the name of the format, such as "ZIP".
    pub fn format(&self) -> &str {
        &self.shared.listing.format
    }

    /// Returns the reason if the list is incomplete because the file is damaged.
    pub fn damage(&self) -> Option<&str> {
        self.shared.listing.damage.as_deref()
    }

    /// Returns all items. A folder always stands before its content.
    pub fn entries(&self) -> &[Entry] {
        &self.tree.entries
    }

    /// Returns the identifiers of all items in the order of [`Self::entries`].
    pub fn ids(&self) -> impl Iterator<Item = EntryId> + use<> {
        self.tree.ids()
    }

    /// Returns the items at the top of the archive.
    pub fn roots(&self) -> &[EntryId] {
        &self.tree.roots
    }

    /// Returns an item.
    ///
    /// # Panics
    ///
    /// Panics if the identifier belongs to another archive or to another encoding.
    pub fn entry(&self, id: EntryId) -> &Entry {
        self.tree.get(id)
    }

    /// Returns the path of an item in the archive.
    ///
    /// # Panics
    ///
    /// Panics if the identifier belongs to another archive or to another encoding.
    pub fn entry_path(&self, id: EntryId) -> String {
        self.tree.path(id)
    }

    /// Returns whether at least one item needs a password.
    pub fn is_encrypted(&self) -> bool {
        self.tree.entries.iter().any(|entry| entry.is_encrypted)
    }

    /// Returns the encoding of the names. Returns `None` if the archive declares
    /// Unicode or contains only ASCII, so a selection has no effect.
    pub fn encoding(&self) -> Option<NameEncoding> {
        self.shared.has_unknown_encoding.then_some(self.encoding)
    }

    /// Returns at most `count` names in another encoding, without the folders. Each
    /// call returns the same items, so the user can compare the encodings. Names
    /// whose encoding is known are not part of the result.
    pub fn sample_names(&self, encoding: NameEncoding, count: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        self.shared
            .listing
            .records
            .iter()
            .filter_map(|record| match &record.name {
                RawName::Bytes(name) => name.split(|byte| *byte == b'/').rfind(|n| !n.is_empty()),
                RawName::Unicode(_) => None,
            })
            .filter(|name| !name.is_ascii() && seen.insert(*name))
            .take(count)
            .map(|name| RawName::Bytes(name.to_vec()).decode(encoding))
            .collect()
    }

    /// Decodes the names again. The function does not read the file. All
    /// identifiers change.
    ///
    /// # Errors
    ///
    /// Returns an error if the paths have too many parts.
    pub fn with_encoding(&self, encoding: NameEncoding) -> Result<Self, Error> {
        Ok(Self {
            shared: Arc::clone(&self.shared),
            tree: Arc::new(Tree::new(
                &self.shared.listing.records,
                encoding,
                &Control::default(),
            )?),
            encoding,
        })
    }

    /// Reads at most `limit` bytes of a file into the memory. A file at the end of a
    /// compressed tar archive takes as long as the whole archive.
    ///
    /// # Errors
    ///
    /// Returns an error if the item has no data, if the password is missing or
    /// wrong, or if the data is damaged.
    pub fn read(
        &self,
        id: EntryId,
        limit: usize,
        password: Option<&str>,
        control: &Control,
    ) -> Result<Preview, Error> {
        let source = self.entry(id).original.unwrap_or(id);
        let record = self
            .entry(source)
            .record
            .filter(|_| self.entry(source).kind != EntryKind::Folder)
            .ok_or(Error::NothingToExtract)?;
        let is_part = self
            .entry(source)
            .size
            .is_none_or(|size| size > limit as u64);
        if let Some(password) = password.filter(|_| is_part) {
            // The function does not reach the checksum of the file.
            self.check_record_password(Some(record), password, control)?;
        }
        let mut data = Vec::new();
        let reader = self.shared.volumes.reader(control);
        let mut wanted = Wanted::new([record]);
        self.visit(
            reader,
            &mut wanted,
            password,
            control,
            false,
            &mut |_, read| {
                let mut buffer = vec![0; BUFFER_SIZE];
                // One more byte shows whether the file continues.
                while data.len() <= limit {
                    match read(&mut buffer)? {
                        0 => break,
                        count => data.extend_from_slice(&buffer[..count]),
                    }
                }
                Ok(Flow::Stop)
            },
        )
        .and_then(|()| check_found(&wanted))
        .map_err(|error| error.in_item(|| self.entry_path(id)))?;
        let is_complete = data.len() <= limit;
        data.truncate(limit);
        Ok(Preview { data, is_complete })
    }

    /// Checks a password with the encrypted files of the archive. The function reads only as much
    /// data as the proof needs. An archive without encrypted files accepts all passwords.
    ///
    /// # Errors
    ///
    /// Returns [`Error::WrongPassword`] for a wrong password. Each file can have its own password,
    /// so the password of one file is enough. Some RAR archives contain no proof except the
    /// checksums of the files. The function then also returns the error for the right password if
    /// all files within the limits of the search are damaged.
    pub fn check_password(&self, password: &str, control: &Control) -> Result<(), Error> {
        let smallest = self
            .ids()
            .filter(|id| {
                let entry = self.entry(*id);
                entry.is_encrypted && entry.kind == EntryKind::File
            })
            .min_by_key(|id| self.entry(*id).size.unwrap_or(u64::MAX));
        let Some(id) = smallest else {
            return Ok(());
        };
        if self.check_record_password(None, password, control)? {
            return Ok(());
        }
        self.read(id, 0, Some(password), control).map(|_| ())
    }

    /// Checks the password of a record, or of any record without a number. Returns `false` if only
    /// the data can tell the result.
    fn check_record_password(
        &self,
        record: Option<usize>,
        password: &str,
        control: &Control,
    ) -> Result<bool, Error> {
        if password.is_empty() {
            return Ok(false);
        }
        self.check_unchanged()?;
        let decoder = &self.shared.listing.decoder;
        decoder.check_password(self.volumes(), password, control, record)
    }

    /// Reads the data of all files, and collects the files with an error.
    ///
    /// # Errors
    ///
    /// Returns an error if the password is missing or wrong, or if the file is not
    /// readable. Damaged content is not an error of this function.
    pub fn verify(&self, password: Option<&str>, control: &Control) -> Result<Verification, Error> {
        self.verify_records(|_| true, password, control)
    }

    /// Reads the data of the files whose records `is_wanted` selects. See [`Self::verify`].
    pub(crate) fn verify_records(
        &self,
        is_wanted: impl Fn(usize) -> bool,
        password: Option<&str>,
        control: &Control,
    ) -> Result<Verification, Error> {
        let files: HashMap<usize, EntryId> = self
            .tree
            .ids()
            .filter(|id| matches!(self.entry(*id).kind, EntryKind::File | EntryKind::Symlink))
            .filter_map(|id| Some((self.entry(id).record?, id)))
            .filter(|(record, _)| is_wanted(*record))
            .collect();
        let (reader, mut meter) = self.start(files.values().copied(), control);
        let mut wanted = Wanted::new(files.keys().copied());
        let damage = |record: usize, reason| DamagedItem {
            entry: files[&record],
            path: self.entry_path(files[&record]),
            reason,
        };
        let (mut damaged, mut unsupported) = (Vec::new(), Vec::new());
        let mut buffer = vec![0; BUFFER_SIZE];
        let result = self.visit(
            reader,
            &mut wanted,
            password,
            control,
            true,
            &mut |record, read| {
                meter.start_item(|| self.entry_path(files[&record]))?;
                loop {
                    match read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => meter.advance(count)?,
                        Err(Error::Unsupported(reason)) => {
                            unsupported.push(damage(record, reason));
                            return Ok(Flow::Broken);
                        }
                        Err(error @ Error::Damaged { .. }) => {
                            damaged.push(damage(record, error_reason(&error)));
                            return Ok(Flow::Broken);
                        }
                        Err(error) => return Err(error),
                    }
                }
                meter.finish_item();
                Ok(Flow::Next)
            },
        );
        let archive_damage = match result {
            Ok(()) => None,
            Err(error @ Error::Damaged { .. }) => Some(error_reason(&error)),
            Err(error) => return Err(error),
        };
        // The decoder cannot reach these files without the data before them.
        let reason = "the data before this item is damaged";
        damaged.extend(
            wanted
                .iter()
                .map(|record| damage(record, reason.to_owned())),
        );
        for items in [&mut damaged, &mut unsupported] {
            items.sort_by_key(|item| item.entry);
        }
        meter.finish();
        Ok(Verification {
            intact: files.len() - damaged.len() - unsupported.len(),
            // An error in an item is also the reason for a wrong checksum.
            archive_damage: archive_damage.filter(|_| damaged.is_empty()),
            damaged,
            unsupported,
        })
    }

    /// Prepares to read items, and to report the progress.
    pub(crate) fn start(
        &self,
        ids: impl Iterator<Item = EntryId>,
        control: &Control,
    ) -> (VolumeReader, Meter) {
        let volumes = &self.shared.volumes;
        let reader = volumes.reader(control);
        let mut count = 0;
        let size = ids
            .inspect(|_| count += 1)
            .map(|id| match self.entry(id) {
                // The target of a link is short.
                entry if entry.kind == EntryKind::Symlink => Some(0),
                entry => entry.size,
            })
            .try_fold(0_u64, |sum, size| Some(sum.saturating_add(size?)));
        let meter = match size {
            Some(size) => Meter::new(control, Some(size), Some(count)),
            None => Meter::of_input(control, reader.progress(), volumes.length(), Some(count)),
        };
        (reader, meter)
    }

    /// Calls `each` with the data of the wanted records.
    pub(crate) fn visit(
        &self,
        reader: VolumeReader,
        wanted: &mut Wanted,
        password: Option<&str>,
        control: &Control,
        checks_end: bool,
        each: &mut dyn FnMut(usize, &mut Data<'_>) -> Result<Flow, Error>,
    ) -> Result<(), Error> {
        let Shared {
            volumes, listing, ..
        } = &*self.shared;
        control.check()?;
        volumes.check_unchanged()?;
        let password = password.filter(|text| !text.is_empty());
        let needs_password = wanted
            .iter()
            .any(|record| listing.records[record].is_encrypted);
        if needs_password && !listing.decoder.supports_encryption() {
            return Err(Error::unsupported_encryption());
        }
        if needs_password && password.is_none() {
            return Err(Error::PasswordRequired);
        }
        let request = Request {
            volumes,
            reader,
            password,
            control,
            checks_end,
        };
        listing.decoder.visit(request, wanted, each)
    }

    /// Returns the items as the archive stores them.
    pub(crate) fn records(&self) -> &[Record] {
        &self.shared.listing.records
    }

    /// Returns the item that each record describes.
    pub(crate) fn owners(&self) -> &[Option<EntryId>] {
        &self.tree.owners
    }

    pub(crate) fn container(&self) -> &Container {
        &self.shared.listing.container
    }

    /// Returns the encoding that the names of the list have.
    pub(crate) fn current_encoding(&self) -> NameEncoding {
        self.encoding
    }

    pub(crate) fn volumes(&self) -> &Volumes {
        &self.shared.volumes
    }
}

/// Returns an error if the decoder did not reach all wanted records.
pub(crate) fn check_found(wanted: &Wanted) -> Result<(), Error> {
    if wanted.is_empty() {
        Ok(())
    } else {
        Err(Error::damaged("the archive ends too early"))
    }
}
