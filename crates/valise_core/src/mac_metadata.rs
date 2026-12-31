//! Finder tags, other extended attributes, and access control lists in archives.
//!
//! The programs of macOS store the metadata of the item "d/a" in another item with the
//! format AppleDouble. A tar archive names it "d/._a", and a ZIP archive names it
//! "`__MACOSX`/d/._a".

use std::{
    collections::{HashMap, HashSet},
    fmt, fs, io,
    path::Path,
};

use crate::{
    Archive, Control, CreateFormat, EntryId, EntryKind, Error,
    create::{Source, SourceKind},
};

/// The start of the name of an item with metadata.
const PREFIX: &str = "._";
/// The folder for these items in a ZIP archive.
pub const FOLDER: &str = "__MACOSX";
/// The permissions of these items in a new archive.
const MODE: u16 = 0o644;
/// The start of a file with the format AppleDouble.
pub const MAGIC: [u8; 4] = [0x00, 0x05, 0x16, 0x07];

/// The functions of macOS for the metadata. This crate calls no function of macOS, so the
/// caller passes them.
#[derive(Clone, Copy)]
pub struct MacMetadata {
    /// Writes the metadata of an item into a new file. Returns false if the item has no
    /// metadata, and then creates no file.
    pub pack: fn(item: &Path, target: &Path) -> io::Result<bool>,
    /// Sets the extended attributes from a file of `pack` on an item, but never the
    /// quarantine attribute. Returns whether the file contains an access control list.
    pub unpack_attributes: fn(source: &Path, item: &Path) -> io::Result<bool>,
    /// Sets the access control list from a file of `pack` on an item.
    pub unpack_access_list: fn(source: &Path, item: &Path) -> io::Result<()>,
}

impl fmt::Debug for MacMetadata {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MacMetadata")
            .finish_non_exhaustive()
    }
}

/// Two values are equal if they contain the same functions.
impl PartialEq for MacMetadata {
    fn eq(&self, other: &Self) -> bool {
        let addresses = |value: &Self| {
            [
                value.pack as usize,
                value.unpack_attributes as usize,
                value.unpack_access_list as usize,
            ]
        };
        addresses(self) == addresses(other)
    }
}

impl Eq for MacMetadata {}

/// The function of macOS for the access control list of a changed archive. This crate calls
/// no function of macOS, so the caller passes it.
#[derive(Clone, Copy)]
pub struct AccessLists {
    /// Gives a file the access control list of another one. A file without a list is no
    /// error.
    pub copy: fn(from: &Path, to: &Path) -> io::Result<()>,
}

impl fmt::Debug for AccessLists {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccessLists")
            .finish_non_exhaustive()
    }
}

/// Two values are equal if they contain the same function.
impl PartialEq for AccessLists {
    fn eq(&self, other: &Self) -> bool {
        self.copy as usize == other.copy as usize
    }
}

impl Eq for AccessLists {}

/// Adds the metadata of files and folders to the items of a new archive. `folder` is a new
/// folder for the files with the metadata.
pub fn add_sources(
    sources: Vec<Source>,
    functions: MacMetadata,
    format: CreateFormat,
    folder: &Path,
    control: &Control,
) -> Result<Vec<Source>, Error> {
    fs::create_dir(folder).map_err(Error::file(folder))?;
    let names: HashSet<String> = sources.iter().map(|source| source.name.clone()).collect();
    // Programs for tar expect the metadata directly before its item.
    let is_adjacent = !matches!(format, CreateFormat::Zip | CreateFormat::SevenZip);
    let (mut items, mut last) = (Vec::with_capacity(sources.len()), Vec::new());
    for (index, source) in sources.into_iter().enumerate() {
        control.check()?;
        let name = item_name(&source.name, is_adjacent);
        // The user can select such an item itself.
        if !matches!(source.kind, SourceKind::Symlink(_)) && !names.contains(&name) {
            let path = folder.join(index.to_string());
            if (functions.pack)(&source.path, &path).map_err(Error::file(&source.path))? {
                let size = path.metadata().map_err(Error::file(&path))?.len();
                let item = Source {
                    path,
                    name,
                    kind: SourceKind::File { size },
                    modified: source.modified,
                    mode: MODE,
                };
                if is_adjacent {
                    items.push(item);
                } else {
                    last.push(item);
                }
            }
        }
        items.push(source);
    }
    items.append(&mut last);
    Ok(items)
}

/// Returns the path of the item with the metadata of another item.
pub fn item_name(name: &str, is_adjacent: bool) -> String {
    let (folder, name) = match name.rsplit_once('/') {
        Some((folder, name)) => (format!("{folder}/"), name),
        None => (String::new(), name),
    };
    if is_adjacent {
        format!("{folder}{PREFIX}{name}")
    } else {
        format!("{FOLDER}/{folder}{PREFIX}{name}")
    }
}

/// Finds the items with metadata in an archive. The keys are the items that the metadata
/// belongs to.
pub fn find(archive: &Archive) -> HashMap<EntryId, EntryId> {
    let mut found = HashMap::new();
    // Each pair contains the items with metadata, and the items that they can belong to.
    let mut rest = vec![(archive.roots(), archive.roots())];
    let is_folder = |id: &EntryId| archive.entry(*id).kind == EntryKind::Folder;
    let special = archive.roots().iter().find(|id| {
        let entry = archive.entry(**id);
        entry.name == FOLDER && is_folder(id)
    });
    if let Some(id) = special {
        rest.push((&archive.entry(*id).children, archive.roots()));
    }
    let is_folder = |id: &EntryId| Some(id) != special && is_folder(id);
    while let Some((sources, owners)) = rest.pop() {
        let is_same = std::ptr::eq(sources, owners);
        let has_metadata = |id: &EntryId| archive.entry(*id).name.starts_with(PREFIX);
        if is_same && !sources.iter().any(has_metadata) {
            let folders = sources.iter().filter(|id| is_folder(id));
            rest.extend(folders.map(|id| {
                let children = archive.entry(*id).children.as_slice();
                (children, children)
            }));
            continue;
        }
        let owners: HashMap<&str, EntryId> = owners
            .iter()
            .map(|id| (archive.entry(*id).name.as_str(), *id))
            .collect();
        for id in sources {
            let entry = archive.entry(*id);
            if is_folder(id) {
                if let Some(owner) = owners.get(entry.name.as_str()) {
                    rest.push((&entry.children, &archive.entry(*owner).children));
                }
            } else if entry.kind == EntryKind::File
                && entry.refusal.is_none()
                && entry.record.is_some()
                && let Some(owner) = entry.name.strip_prefix(PREFIX)
                && let Some(owner) = owners.get(owner)
                && archive.entry(*owner).kind != EntryKind::Symlink
            {
                found.insert(*owner, *id);
            }
        }
    }
    found
}
