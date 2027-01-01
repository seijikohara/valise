//! The items of an archive as a tree.

use std::{borrow::Cow, collections::HashMap, path::Path};

use jiff::Timestamp;
use unicode_normalization::{UnicodeNormalization as _, is_nfc};

use crate::{
    Control, Error, NameEncoding, Refusal,
    files::numbered,
    mac_metadata::{FOLDER as METADATA_FOLDER, PREFIX as METADATA_PREFIX},
    safety::{Found, LONGEST_PATH, resolve_link, split_path},
};

/// The largest number of items. It limits the memory for a malicious archive.
pub(crate) const MAXIMUM_ENTRIES: usize = 5_000_000;

/// The position of an item in [`crate::Archive::entries`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(u32);

impl EntryId {
    fn new(index: usize) -> Self {
        Self(u32::try_from(index).expect("the number of entries has a limit"))
    }

    /// Returns the position as a number.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// The type of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// A file.
    File,
    /// A folder.
    Folder,
    /// A symbolic link.
    Symlink,
    /// Another name of a file in the same archive.
    HardLink,
    /// A copy of a file in the same archive. The archive contains the data only once.
    Copy,
    /// A device, a pipe, or a socket.
    Special,
}

/// An item of an archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The name without the path. An item that Valise does not extract because of
    /// its path has the whole path as its name.
    pub name: String,
    /// Whether the name got a number. Two different names in the archive can look
    /// equal, for example in the wrong encoding or in two forms of Unicode.
    pub has_number: bool,
    /// The type.
    pub kind: EntryKind,
    /// The folder that contains the item.
    pub parent: Option<EntryId>,
    /// The content of a folder in the order of the archive.
    pub children: Vec<EntryId>,
    /// The size in bytes. The size of a folder is the sum of its content. `None`
    /// means that the archive does not contain the size.
    pub size: Option<u64>,
    /// The size in the archive. Most formats compress more than one file at once,
    /// and have no such number.
    pub compressed_size: Option<u64>,
    /// The time of the last change.
    pub modified: Option<Timestamp>,
    /// The permissions of Unix, such as `0o755`.
    pub mode: Option<u16>,
    /// Whether the content needs a password.
    pub is_encrypted: bool,
    /// The target of a link, or the original of a copy. Some formats store the target as
    /// encrypted or compressed data. The target is `None` in this case.
    pub link_target: Option<String>,
    /// The reason why Valise does not extract the item.
    pub refusal: Option<Refusal>,
    /// The number of the record in the archive. A folder without a record exists
    /// only in the paths of its content.
    pub(crate) record: Option<usize>,
    /// The item with the data of a hard link or of a copy.
    pub(crate) original: Option<EntryId>,
    /// The record of the copy that the item belongs to. Only the items with the same value are
    /// names of the same file, because a copy does not share the file of its original.
    pub(crate) copy: Option<usize>,
    /// See [`Record::is_apple_double`].
    pub(crate) is_apple_double: Option<bool>,
    /// Whether the folder is "`__MACOSX`" or a folder in it, and contains only metadata.
    pub(crate) is_metadata_folder: bool,
}

impl Entry {
    fn folder(name: &str, parent: Option<EntryId>) -> Self {
        Self {
            name: name.to_owned(),
            has_number: false,
            kind: EntryKind::Folder,
            parent,
            children: Vec::new(),
            size: None,
            compressed_size: None,
            modified: None,
            mode: None,
            is_encrypted: false,
            link_target: None,
            refusal: None,
            record: None,
            original: None,
            copy: None,
            is_apple_double: None,
            is_metadata_folder: false,
        }
    }

    /// Takes the data from another record.
    fn set_data(&mut self, index: usize, records: &[Record]) {
        let record = &records[index];
        self.record = Some(index);
        self.size = record.size;
        self.compressed_size = record.compressed_size;
        self.is_encrypted = record.is_encrypted;
        self.is_apple_double = record.is_apple_double;
    }

    /// Returns whether macOS made the item only for its own use, such as
    /// ".`DS_Store`" and "`__MACOSX`".
    ///
    /// A user can give the name of a file with metadata to an ordinary file. Some formats
    /// show the content only during an extraction, so the function then trusts the name. See
    /// [`crate::Extraction::hidden_files`].
    pub fn is_mac_metadata(&self) -> bool {
        self.name == ".DS_Store"
            || self.is_metadata_folder
            || (self.has_metadata_name() && self.is_apple_double != Some(false))
    }

    /// Returns whether only the name tells that the file contains metadata.
    pub(crate) fn can_be_ordinary(&self) -> bool {
        self.has_metadata_name() && self.is_apple_double.is_none()
    }

    fn has_metadata_name(&self) -> bool {
        self.name.starts_with(METADATA_PREFIX) && self.kind == EntryKind::File
    }
}

/// The name of an item as the archive stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawName {
    /// The format guarantees Unicode.
    Unicode(String),
    /// The archive does not tell the encoding.
    Bytes(Vec<u8>),
}

impl RawName {
    /// Returns the name in the form NFC. macOS treats all forms as equal, but a
    /// search in the list does not.
    pub fn decode(&self, encoding: NameEncoding) -> String {
        let name = match self {
            Self::Unicode(name) => Cow::Borrowed(name.as_str()),
            Self::Bytes(name) => encoding.decode(name),
        };
        to_nfc(name)
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Unicode(name) => name.as_bytes(),
            Self::Bytes(name) => name,
        }
    }

    /// Returns the size in bytes.
    pub fn len(&self) -> usize {
        self.bytes().len()
    }

    /// Returns the bytes of the path without the parts that have no meaning. Two
    /// records with equal bytes describe the same item.
    pub fn path(&self) -> Box<[u8]> {
        let parts = self.bytes().split(|byte| *byte == b'/');
        let parts: Vec<&[u8]> = parts
            .filter(|part| !part.is_empty() && *part != b".")
            .collect();
        parts.join(&b'/').into()
    }
}

/// Changes a text to the form NFC, in which "が" is one character.
pub(crate) fn to_nfc(text: Cow<'_, str>) -> String {
    if is_nfc(&text) {
        text.into_owned()
    } else {
        text.nfc().collect()
    }
}

/// The type of a record, together with the target of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RecordKind {
    File,
    Folder,
    Symlink(Option<RawName>),
    HardLink(RawName),
    /// A file with the data of another one.
    Copy(RawName),
    Special,
}

/// An item as the archive stores it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub name: RawName,
    pub kind: RecordKind,
    pub size: Option<u64>,
    pub compressed_size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub mode: Option<u16>,
    pub is_encrypted: bool,
    /// Whether a program for MS-DOS or Windows made the record.
    pub is_from_windows: bool,
    /// Whether a file with the name of metadata has the format AppleDouble. `None` means that
    /// the list does not show the content.
    pub is_apple_double: Option<bool>,
}

/// The items of an archive with decoded names.
#[derive(Debug)]
pub(crate) struct Tree {
    pub entries: Vec<Entry>,
    pub roots: Vec<EntryId>,
    /// The item that each record describes. A later record can replace the data of an
    /// earlier one, and both describe the same item. A record of the root has no item.
    pub owners: Vec<Option<EntryId>>,
}

/// Returns whether another item has the data of an item.
fn has_original(kind: EntryKind) -> bool {
    matches!(kind, EntryKind::HardLink | EntryKind::Copy)
}

/// The first number for an item with the name of another one.
const FIRST_NUMBER: usize = 2;

/// The folder of an item, and its name.
type Place = (Option<EntryId>, Box<str>);

/// Creates a [`Tree`].
struct Builder<'a> {
    records: &'a [Record],
    encoding: NameEncoding,
    tree: Tree,
    /// Finds the items of a folder by their names.
    names: HashMap<Place, EntryId>,
    /// The names that more than one item has, and the next number for each one.
    equal_names: HashMap<Place, usize>,
    /// Finds the items with equal names by the bytes of their paths.
    raw_paths: HashMap<(Place, Box<[u8]>), EntryId>,
    /// The file with the data of each hard link and of each copy. The number is the first
    /// record of the file.
    links: HashMap<EntryId, usize>,
    /// The files with hard links by their first record.
    shared: HashMap<usize, SharedFile>,
}

/// A file with more than one name.
struct SharedFile {
    /// The item of the first record. A later record can replace it. The other names
    /// keep the data in this case.
    owner: Option<EntryId>,
    /// The record with the data. cpio stores the data only in the last link.
    data: usize,
}

impl Tree {
    /// Decodes the names of all records, and connects the items.
    pub fn new(
        records: &[Record],
        encoding: NameEncoding,
        control: &Control,
    ) -> Result<Self, Error> {
        let mut builder = Builder {
            records,
            encoding,
            tree: Self {
                entries: Vec::with_capacity(records.len()),
                roots: Vec::new(),
                owners: Vec::with_capacity(records.len()),
            },
            names: HashMap::with_capacity(records.len()),
            equal_names: HashMap::new(),
            raw_paths: HashMap::new(),
            links: HashMap::new(),
            shared: HashMap::new(),
        };
        for index in 0..records.len() {
            control.check()?;
            let owner = builder.add(index);
            builder.tree.owners.push(owner);
            if builder.tree.entries.len() > MAXIMUM_ENTRIES {
                return Err(Error::TooManyItems);
            }
        }
        builder.connect_hard_links();
        builder.check_links(control)?;
        let mut tree = builder.tree;
        tree.add_folder_sizes();
        tree.mark_metadata_folders();
        Ok(tree)
    }

    pub fn ids(&self) -> impl Iterator<Item = EntryId> + use<> {
        (0..self.entries.len()).map(EntryId::new)
    }

    pub fn get(&self, id: EntryId) -> &Entry {
        &self.entries[id.index()]
    }

    /// Returns the path with "/" between the parts.
    pub fn path(&self, id: EntryId) -> String {
        self.parts(id).join("/")
    }

    fn parts(&self, id: EntryId) -> Vec<String> {
        let mut parts = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next {
            let entry = self.get(id);
            parts.push(entry.name.clone());
            next = entry.parent;
        }
        parts.reverse();
        parts
    }

    /// Finds the folders that contain only metadata.
    fn mark_metadata_folders(&mut self) {
        // A folder always stands before its content.
        for index in 0..self.entries.len() {
            let entry = &self.entries[index];
            let is_in_metadata = match entry.parent {
                Some(parent) => self.get(parent).is_metadata_folder,
                None => entry.name == METADATA_FOLDER,
            };
            self.entries[index].is_metadata_folder =
                is_in_metadata && entry.kind == EntryKind::Folder;
        }
        for index in (0..self.entries.len()).rev() {
            let entry = &self.entries[index];
            if let Some(parent) = entry.parent
                && !entry.is_mac_metadata()
            {
                self.entries[parent.index()].is_metadata_folder = false;
            }
        }
    }

    /// Adds the sizes of the content to each folder.
    fn add_folder_sizes(&mut self) {
        // A folder always stands before its content.
        for index in (0..self.entries.len()).rev() {
            let entry = &self.entries[index];
            let sizes = (entry.size, entry.compressed_size);
            if let Some(parent) = entry.parent {
                let parent = &mut self.entries[parent.index()];
                let add = |sum: &mut Option<u64>, size: Option<u64>| {
                    if let Some(size) = size {
                        *sum = Some(sum.unwrap_or(0).saturating_add(size));
                    }
                };
                add(&mut parent.size, sizes.0);
                add(&mut parent.compressed_size, sizes.1);
            }
        }
    }
}

impl Builder<'_> {
    /// Adds a record, and returns its item. A record that only describes the root has no
    /// effect.
    fn add(&mut self, index: usize) -> Option<EntryId> {
        let (record, encoding) = (&self.records[index], self.encoding);
        let mut path = record.name.decode(encoding);
        // Some old programs for Windows write their own separator.
        if record.is_from_windows && !path.contains('/') {
            path = path.replace('\\', "/");
        }
        let is_folder = record.kind == RecordKind::Folder || path.ends_with('/');
        let target = |name: &RawName| Some(name.decode(encoding));
        let (kind, link_target) = match &record.kind {
            _ if is_folder => (EntryKind::Folder, None),
            RecordKind::File | RecordKind::Folder => (EntryKind::File, None),
            RecordKind::Symlink(name) => (EntryKind::Symlink, name.as_ref().and_then(target)),
            RecordKind::HardLink(name) => (EntryKind::HardLink, target(name)),
            RecordKind::Copy(name) => (EntryKind::Copy, target(name)),
            RecordKind::Special => (EntryKind::Special, None),
        };
        let is_long = |target: &String| target.len() > LONGEST_PATH;
        let refusal = match kind {
            EntryKind::Special => Some(Refusal::Special),
            EntryKind::Symlink if link_target.as_ref().is_some_and(is_long) => {
                Some(Refusal::TooLong)
            }
            _ => None,
        };
        let entry = Entry {
            kind,
            size: record.size.filter(|_| !is_folder),
            compressed_size: record.compressed_size.filter(|_| !is_folder),
            modified: record.modified,
            mode: record.mode,
            is_encrypted: record.is_encrypted,
            link_target,
            refusal,
            record: Some(index),
            is_apple_double: record.is_apple_double,
            ..Entry::folder("", None)
        };
        let position = split_path(&path).and_then(|parts| match parts.split_last() {
            None => Ok(None),
            Some((name, folders)) => Ok(Some((*name, self.folder(folders)?))),
        });
        match position {
            Ok(None) => None,
            Ok(Some((name, parent))) if has_original(kind) => {
                Some(self.insert_hard_link(entry, name, parent, &path))
            }
            Ok(Some((name, parent))) => Some(self.insert(entry, name, parent, &path)),
            Err(refusal) => Some(self.refuse(entry, &path, refusal)),
        }
    }

    /// Finds or creates the folder with the given path.
    fn folder(&mut self, path: &[&str]) -> Result<Option<EntryId>, Refusal> {
        let mut parent = None;
        for name in path {
            // The map needs an owned name for the search.
            let id = match self.names.get(&(parent, Box::from(*name))) {
                Some(id) => *id,
                None => self.push(Entry::folder(name, parent)),
            };
            if self.tree.get(id).kind != EntryKind::Folder {
                return Err(Refusal::NotInFolder);
            }
            parent = Some(id);
        }
        Ok(parent)
    }

    /// Adds an item to a folder. A later item with the same path replaces the
    /// earlier one, because an update of a tar archive appends the new version. An
    /// item whose path only looks equal gets a number.
    fn insert(&mut self, entry: Entry, name: &str, parent: Option<EntryId>, path: &str) -> EntryId {
        let entry = Entry {
            name: name.to_owned(),
            parent,
            ..entry
        };
        let place = (parent, Box::from(name));
        let Some(&first) = self.names.get(&place) else {
            return self.push(entry);
        };
        let existing = &mut self.tree.entries[first.index()];
        let is_folder = existing.kind == EntryKind::Folder;
        if is_folder != (entry.kind == EntryKind::Folder) {
            return self.refuse(entry, path, Refusal::NotInFolder);
        }
        if is_folder {
            let children = std::mem::take(&mut existing.children);
            *existing = Entry { children, ..entry };
            return first;
        }
        let first_path = existing.record;
        let first_path = self.raw_path(first_path);
        let raw_path = self.raw_path(entry.record);
        let existing = if self.equal_names.contains_key(&place) {
            let key = (place.clone(), raw_path.clone());
            self.raw_paths.get(&key).copied()
        } else if first_path == raw_path {
            Some(first)
        } else {
            self.raw_paths.insert((place.clone(), first_path), first);
            None
        };
        if let Some(id) = existing {
            let existing = &mut self.tree.entries[id.index()];
            *existing = Entry {
                name: std::mem::take(&mut existing.name),
                has_number: existing.has_number,
                ..entry
            };
            return id;
        }
        let name = self.free_name(&place);
        // No record has this name, so a link to the name does not mean this item.
        self.equal_names
            .insert((parent, name.as_str().into()), FIRST_NUMBER);
        let id = self.push(Entry {
            name,
            has_number: true,
            ..entry
        });
        self.raw_paths.insert((place, raw_path), id);
        id
    }

    /// Returns the name of a place with a number that is still free.
    fn free_name(&mut self, place: &Place) -> String {
        let (parent, name) = place;
        let next = self
            .equal_names
            .entry(place.clone())
            .or_insert(FIRST_NUMBER);
        loop {
            let name = numbered(Path::new(&**name), *next, false);
            let name = name.to_string_lossy().into_owned();
            *next += 1;
            if !self.names.contains_key(&(*parent, name.as_str().into())) {
                return name;
            }
        }
    }

    fn raw_path(&self, record: Option<usize>) -> Box<[u8]> {
        record.map_or_else(Box::default, |index| self.records[index].name.path())
    }

    fn push(&mut self, entry: Entry) -> EntryId {
        let id = EntryId::new(self.tree.entries.len());
        self.names
            .insert((entry.parent, entry.name.as_str().into()), id);
        self.attach(entry, id)
    }

    /// Shows an item with its whole path at the top. No other item can be inside.
    fn refuse(&mut self, entry: Entry, path: &str, refusal: Refusal) -> EntryId {
        let id = EntryId::new(self.tree.entries.len());
        let entry = Entry {
            name: path.replace('\0', "\u{fffd}"),
            parent: None,
            refusal: Some(refusal),
            ..entry
        };
        self.attach(entry, id)
    }

    fn attach(&mut self, entry: Entry, id: EntryId) -> EntryId {
        match entry.parent {
            Some(parent) => self.tree.entries[parent.index()].children.push(id),
            None => self.tree.roots.push(id),
        }
        self.tree.entries.push(entry);
        id
    }

    /// Adds a hard link or a copy, and notes which file has its data. A later record with the
    /// path of the file does not change the link.
    fn insert_hard_link(
        &mut self,
        entry: Entry,
        name: &str,
        parent: Option<EntryId>,
        path: &str,
    ) -> EntryId {
        let target = self.target(entry.record).ok();
        let file = target.and_then(|id| match self.tree.get(id).kind {
            EntryKind::File => self.tree.get(id).record,
            _ => self.links.get(&id).copied(),
        });
        if let Some(file) = file {
            let shared = self.shared.entry(file).or_insert(SharedFile {
                owner: target,
                data: file,
            });
            if let (Some(1..), Some(record)) = (entry.size, entry.record) {
                shared.data = record;
            }
        }
        // GNU tar writes a link to itself if the user names a file twice.
        if let Some(target) = target
            && self.is_link_to_itself(entry.record)
        {
            return target;
        }
        let copy = match entry.kind {
            EntryKind::Copy => entry.record,
            _ => target.and_then(|id| self.tree.get(id).copy),
        };
        let id = self.insert(Entry { copy, ..entry }, name, parent, path);
        match file {
            Some(file) => self.links.insert(id, file),
            None => self.links.remove(&id),
        };
        id
    }

    /// Finds the data of each hard link and of each copy.
    fn connect_hard_links(&mut self) {
        for (file, shared) in &mut self.shared {
            let owner = shared.owner.map(|id| &mut self.tree.entries[id.index()]);
            match owner.filter(|owner| owner.record == Some(*file)) {
                Some(owner) => owner.set_data(shared.data, self.records),
                None => shared.owner = None,
            }
        }
        for id in self.tree.ids() {
            let entry = self.tree.get(id);
            if !has_original(entry.kind) || entry.refusal.is_some() {
                continue;
            }
            let original = match self
                .links
                .get(&id)
                .and_then(|file| self.shared.get_mut(file))
            {
                Some(SharedFile {
                    owner: Some(owner), ..
                }) => Ok(*owner),
                // This name is the first one that still belongs to the file.
                Some(shared) => {
                    shared.owner = Some(id);
                    let entry = &mut self.tree.entries[id.index()];
                    entry.kind = EntryKind::File;
                    entry.link_target = None;
                    entry.set_data(shared.data, self.records);
                    continue;
                }
                // Some archives describe a link before its target.
                None => self
                    .target(entry.record)
                    .and_then(|target| match self.tree.get(target) {
                        Entry {
                            kind: EntryKind::File,
                            ..
                        } => Ok(target),
                        Entry {
                            kind: EntryKind::HardLink | EntryKind::Copy,
                            original: Some(original),
                            ..
                        } => Ok(*original),
                        _ => Err(Refusal::MissingTarget),
                    }),
            };
            let data = original.map(|id| {
                let file = self.tree.get(id);
                (id, file.size, file.is_encrypted)
            });
            let entry = &mut self.tree.entries[id.index()];
            match data {
                Ok((original, size, is_encrypted)) => {
                    entry.original = Some(original);
                    entry.size = size;
                    entry.is_encrypted = is_encrypted;
                }
                Err(refusal) => entry.refusal = Some(refusal),
            }
        }
    }

    /// Refuses the symbolic links that lead out of the archive.
    fn check_links(&mut self, control: &Control) -> Result<(), Error> {
        let find = |folder: Option<&EntryId>, name: &str| {
            let Some(id) = self.names.get(&(folder.copied(), name.into())) else {
                return Found::Nothing;
            };
            match self.tree.get(*id) {
                Entry {
                    kind: EntryKind::Symlink,
                    link_target: Some(target),
                    refusal: None,
                    ..
                } => Found::Link(target.clone()),
                _ => Found::Item(*id),
            }
        };
        let mut dangerous = Vec::new();
        for (index, entry) in self.tree.entries.iter().enumerate() {
            if entry.kind != EntryKind::Symlink || entry.refusal.is_some() {
                continue;
            }
            let Some(target) = &entry.link_target else {
                continue;
            };
            control.check()?;
            let parents = std::iter::successors(entry.parent, |id| self.tree.get(*id).parent);
            let mut folder: Vec<_> = parents.map(Some).collect();
            folder.reverse();
            if resolve_link(folder, target, find).is_none() {
                dangerous.push(index);
            }
        }
        for index in dangerous {
            self.tree.entries[index].refusal = Some(Refusal::LinkOutside);
        }
        Ok(())
    }

    /// Returns the path in the record of a hard link or of a copy.
    fn raw_target(&self, link: Option<usize>) -> Option<&RawName> {
        match &self.records[link?].kind {
            RecordKind::HardLink(target) | RecordKind::Copy(target) => Some(target),
            _ => None,
        }
    }

    fn is_link_to_itself(&self, link: Option<usize>) -> bool {
        let target = self.raw_target(link).map(RawName::path);
        target.is_some_and(|target| target == self.raw_path(link))
    }

    /// Finds the item that a hard link or a copy names.
    fn target(&self, link: Option<usize>) -> Result<EntryId, Refusal> {
        let raw = self.raw_target(link).ok_or(Refusal::MissingTarget)?;
        let path = raw.decode(self.encoding);
        let parts = split_path(&path)?;
        self.find(&parts, raw).ok_or(Refusal::MissingTarget)
    }

    /// Finds an item by its path. The bytes of the path distinguish items with equal
    /// names.
    fn find(&self, parts: &[&str], raw: &RawName) -> Option<EntryId> {
        let (name, folders) = parts.split_last()?;
        let mut parent = None;
        for folder in folders {
            parent = Some(*self.names.get(&(parent, Box::from(*folder)))?);
        }
        let place = (parent, Box::from(*name));
        if self.equal_names.contains_key(&place) {
            self.raw_paths.get(&(place, raw.path())).copied()
        } else {
            self.names.get(&place).copied()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str, kind: RecordKind) -> Record {
        Record {
            name: RawName::Unicode(name.to_owned()),
            kind,
            size: Some(1),
            compressed_size: None,
            modified: None,
            mode: None,
            is_encrypted: false,
            is_from_windows: false,
            is_apple_double: None,
        }
    }

    fn file(name: &str) -> Record {
        record(name, RecordKind::File)
    }

    fn link(name: &str, target: &str) -> Record {
        let target = RawName::Unicode(target.to_owned());
        record(name, RecordKind::Symlink(Some(target)))
    }

    fn hard_link(name: &str, target: &str) -> Record {
        record(
            name,
            RecordKind::HardLink(RawName::Unicode(target.to_owned())),
        )
    }

    fn new_tree(records: &[Record]) -> Tree {
        Tree::new(records, NameEncoding::Utf8, &Control::default()).unwrap()
    }

    /// Returns the paths of all items together with the reasons.
    fn paths(records: &[Record]) -> Vec<(String, Option<Refusal>)> {
        let tree = new_tree(records);
        (0..tree.entries.len())
            .map(EntryId::new)
            .map(|id| (tree.path(id), tree.get(id).refusal))
            .collect()
    }

    #[test]
    fn creates_the_folders_of_a_path() {
        let tree = new_tree(&[file("a/b/c"), file("a/d")]);
        assert_eq!(tree.roots.len(), 1);
        let root = tree.get(tree.roots[0]);
        assert_eq!((root.name.as_str(), root.record), ("a", None));
        assert_eq!(root.size, Some(2), "a folder has the size of its content");
        let children: Vec<_> = root.children.iter().map(|&id| tree.path(id)).collect();
        assert_eq!(children, ["a/b", "a/d"]);
    }

    #[test]
    fn a_later_folder_record_completes_the_folder() {
        let folder = Record {
            mode: Some(0o700),
            ..record("a", RecordKind::Folder)
        };
        let tree = new_tree(&[file("a/b"), folder]);
        assert_eq!(tree.entries.len(), 2);
        assert_eq!(tree.entries[0].mode, Some(0o700));
        assert_eq!(tree.entries[0].children.len(), 1);
    }

    #[test]
    fn the_last_record_with_a_path_wins() {
        let new = Record {
            size: Some(9),
            ..file("a")
        };
        let tree = new_tree(&[file("a"), new]);
        assert_eq!(tree.entries.len(), 1);
        assert_eq!(tree.entries[0].record, Some(1));
        assert_eq!(tree.entries[0].size, Some(9));
    }

    #[test]
    fn names_that_only_look_equal_get_a_number() {
        let raw = |name: &[u8]| Record {
            name: RawName::Bytes(name.to_vec()),
            ..file("")
        };
        let link_to = |name, target: &[u8]| {
            let target = RawName::Bytes(target.to_vec());
            Record {
                size: None,
                ..record(name, RecordKind::HardLink(target))
            }
        };
        let records = [
            raw(b"\x81"),
            raw(b"\x82"),
            file("\u{fffd} 3"),
            raw(b"\x83"),
            link_to("to 82", b"./\x82"),
            link_to("to 2", "\u{fffd} 2".as_bytes()),
            link_to("to 84", b"\x84"),
            // The item with the number already has this name.
            file("\u{fffd} 2"),
            // The new version keeps the name.
            raw(b"\x82"),
        ];
        let tree = new_tree(&records);
        let items: Vec<_> = tree
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.has_number, entry.record))
            .collect();
        assert_eq!(
            items,
            [
                ("\u{fffd}", false, Some(0)),
                ("\u{fffd} 2", true, Some(8)),
                ("\u{fffd} 3", false, Some(2)),
                ("\u{fffd} 4", true, Some(3)),
                ("to 82", false, Some(1)),
                ("to 2", false, Some(5)),
                ("to 84", false, Some(6)),
                ("\u{fffd} 2 2", true, Some(7)),
            ]
        );
        assert_eq!(tree.entries[5].original, Some(EntryId::new(7)));
        assert_eq!(tree.entries[6].refusal, Some(Refusal::MissingTarget));
    }

    #[test]
    fn a_dangerous_path_stays_visible_but_refused() {
        assert_eq!(
            paths(&[file("../../evil"), file("/etc/passwd"), file("ok")]),
            [
                ("../../evil".to_owned(), Some(Refusal::ParentFolder)),
                ("/etc/passwd".to_owned(), Some(Refusal::AbsolutePath)),
                ("ok".to_owned(), None),
            ]
        );
    }

    #[test]
    fn nothing_can_be_inside_a_link_or_a_file() {
        for first in [link("a", "b"), file("a")] {
            let paths = paths(&[first, file("a/x")]);
            assert_eq!(paths[1], ("a/x".to_owned(), Some(Refusal::NotInFolder)));
        }
        // The other order must not replace the folder with a link.
        let paths = paths(&[file("a/x"), link("a", "b")]);
        assert_eq!(paths[2], ("a".to_owned(), Some(Refusal::NotInFolder)));
        assert_eq!(paths[0], ("a".to_owned(), None));
    }

    #[test]
    fn refuses_links_that_lead_outside() {
        let paths = paths(&[
            link("a/up", ".."),
            link("a/out", "up/../x"),
            link("a/fine", "up/b"),
            link("root", "/"),
        ]);
        let refused: Vec<_> = paths
            .iter()
            .filter(|(_, refusal)| refusal.is_some())
            .collect();
        assert_eq!(
            refused,
            [
                &("a/out".to_owned(), Some(Refusal::LinkOutside)),
                &("root".to_owned(), Some(Refusal::LinkOutside)),
            ]
        );
    }

    #[test]
    fn connects_hard_links_with_the_data() {
        let records = [
            file("a/data"),
            hard_link("a/one", "a/data"),
            hard_link("two", "./a/one"),
            hard_link("missing", "b"),
            hard_link("outside", "../a/data"),
            link("symlink", "a/data"),
            hard_link("through", "symlink"),
        ];
        let tree = new_tree(&records);
        let data = tree.entries.iter().position(|entry| entry.name == "data");
        let get = |name| {
            tree.entries
                .iter()
                .find(|entry| entry.name == name)
                .unwrap()
        };
        for name in ["one", "two"] {
            assert_eq!(get(name).original.map(EntryId::index), data, "{name}");
        }
        assert_eq!(get("missing").refusal, Some(Refusal::MissingTarget));
        assert_eq!(get("outside").refusal, Some(Refusal::ParentFolder));
        assert_eq!(get("through").refusal, Some(Refusal::MissingTarget));
    }

    #[test]
    fn a_copy_shares_only_the_data() {
        let copy = |name: &str, target: &str| {
            record(name, RecordKind::Copy(RawName::Unicode(target.to_owned())))
        };
        let tree = new_tree(&[
            file("a"),
            hard_link("b", "a"),
            copy("c", "b"),
            hard_link("d", "c"),
            copy("e", "d"),
            copy("missing", "f"),
            copy("early", "late"),
            file("late"),
        ]);
        let items: Vec<_> = tree
            .entries
            .iter()
            .map(|entry| {
                let original = entry.original.map(|id| tree.get(id).name.as_str());
                (entry.name.as_str(), entry.kind, original, entry.copy)
            })
            .collect();
        assert_eq!(
            items,
            [
                ("a", EntryKind::File, None, None),
                ("b", EntryKind::HardLink, Some("a"), None),
                ("c", EntryKind::Copy, Some("a"), Some(2)),
                ("d", EntryKind::HardLink, Some("a"), Some(2)),
                ("e", EntryKind::Copy, Some("a"), Some(4)),
                ("missing", EntryKind::Copy, None, Some(5)),
                ("early", EntryKind::Copy, Some("late"), Some(6)),
                ("late", EntryKind::File, None, None),
            ]
        );
        assert_eq!(tree.entries[5].refusal, Some(Refusal::MissingTarget));
    }

    #[test]
    fn a_new_version_of_a_file_does_not_change_its_links() {
        let old = Record {
            size: Some(5),
            ..file("a")
        };
        let records = [
            old,
            hard_link("b", "a"),
            hard_link("c", "a"),
            file("a"),
            hard_link("d", "a"),
        ];
        let without_data = records.map(|record| Record {
            size: record.size.filter(|_| record.kind == RecordKind::File),
            ..record
        });
        let tree = new_tree(&without_data);
        // The item, its record, its size, and the item with its data.
        let items: Vec<_> = tree
            .entries
            .iter()
            .map(|entry| {
                let original = entry.original.map(|id| tree.get(id).name.as_str());
                (entry.name.as_str(), entry.record, entry.size, original)
            })
            .collect();
        assert_eq!(
            items,
            [
                ("a", Some(3), Some(1), None),
                ("b", Some(0), Some(5), None),
                ("c", Some(2), Some(5), Some("b")),
                ("d", Some(4), Some(1), Some("a")),
            ]
        );
        assert_eq!(tree.entries[1].kind, EntryKind::File);
    }

    #[test]
    fn understands_the_separator_of_windows() {
        let windows = |name: &str| Record {
            is_from_windows: true,
            ..file(name)
        };
        let paths = paths(&[
            windows("a\\b.txt"),
            windows("c\\"),
            windows("..\\evil"),
            windows("d/e\\f"),
            file("g\\h"),
        ]);
        let paths: Vec<_> = paths.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            paths,
            ["a", "a/b.txt", "c", "../evil", "d", "d/e\\f", "g\\h"]
        );
    }

    #[test]
    fn the_encoding_changes_only_names_without_unicode() {
        let records = [
            Record {
                name: RawName::Bytes(b"\x95\\/\x8e\x91.txt".to_vec()),
                is_from_windows: true,
                ..file("")
            },
            file("か\u{3099}"),
        ];
        let tree = Tree::new(&records, NameEncoding::ShiftJis, &Control::default()).unwrap();
        assert_eq!(tree.path(EntryId::new(1)), "表/資.txt");
        assert_eq!(tree.path(EntryId::new(2)), "が", "the name is NFC");
    }

    #[test]
    fn the_caller_can_cancel_the_work() {
        let control = Control::default();
        control.cancel();
        let error = Tree::new(&[file("a")], NameEncoding::Utf8, &control).unwrap_err();
        assert!(matches!(error, Error::Canceled));
    }

    #[test]
    fn finds_the_files_of_macos() {
        let tree = new_tree(&[
            file("__MACOSX/a/._b"),
            file("a/.DS_Store"),
            file("a/b"),
            file("a/__MACOSX"),
        ]);
        let metadata: Vec<_> = tree
            .entries
            .iter()
            .filter(|entry| entry.is_mac_metadata())
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(metadata, ["__MACOSX", "a", "._b", ".DS_Store"]);
    }
}
