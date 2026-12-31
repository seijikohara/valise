//! Finds the files for a new archive.

use std::{
    borrow::Cow,
    collections::HashSet,
    fmt,
    fs::{self, File, Metadata},
    io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
};

use jiff::Timestamp;

use super::CreateOptions;
use crate::{
    Control, Error,
    edit::plan::{Description, FILE, FOLDER, LINK},
    files::{identity, numbered},
    format::permissions,
    tree::to_nfc,
};

/// The time of all items in a reproducible archive: 1980-01-01 in UTC. ZIP cannot
/// store an earlier time.
const FIXED_TIME: i64 = 315_532_800;
/// The permissions in a reproducible archive.
const FIXED_FILE_MODE: u16 = 0o644;
const FIXED_PROGRAM_MODE: u16 = 0o755;
/// The permission of the owner to run a file.
const OWNER_CAN_RUN: u16 = 0o100;

/// The type of a [`Source`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
    File {
        size: u64,
    },
    Folder,
    /// A symbolic link with its target.
    Symlink(String),
}

/// An item for a new archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    /// The path in the archive.
    pub name: String,
    pub kind: SourceKind,
    pub modified: Timestamp,
    pub mode: u16,
}

impl Source {
    /// Returns the size of the data in the archive.
    pub fn size(&self) -> u64 {
        match &self.kind {
            SourceKind::File { size } => *size,
            SourceKind::Folder => 0,
            SourceKind::Symlink(target) => target.len() as u64,
        }
    }

    /// Describes the item for the check of a changed archive.
    pub fn description(&self) -> Description {
        let kind = match self.kind {
            SourceKind::File { .. } => FILE,
            SourceKind::Folder => FOLDER,
            SourceKind::Symlink(_) => LINK,
        };
        (
            to_nfc(Cow::Borrowed(&self.name)),
            kind,
            (kind == FILE).then(|| self.size()),
        )
    }
}

/// An item on the disk that stays outside of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOutItem {
    /// The path on the disk. The content of a folder that stays outside has no own item.
    pub path: PathBuf,
    /// The path that the item would have in the archive.
    pub name: String,
    /// The reason that the user sees.
    pub reason: LeftOutReason,
}

/// Explains why a [`LeftOutItem`] stays outside. The text completes the sentence "The item
/// stays outside, because …".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LeftOutReason {
    /// A pattern in the options excludes the name.
    Excluded,
    /// The user has no permission to read the item.
    NoPermission,
    /// The item is a socket, a pipe, or a device.
    Special,
}

impl fmt::Display for LeftOutReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Excluded => "the settings exclude the name",
            Self::NoPermission => "you have no permission to read the item",
            Self::Special => "an archive cannot contain a socket, a pipe, or a device",
        })
    }
}

/// What happens to an item without the permission to read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// The operation ends with an error.
    Fails,
    /// The item stays outside.
    StaysOutside,
}

/// The items for a new archive.
#[derive(Debug, Default)]
pub struct Sources {
    /// A folder always stands before its content. The names in a folder have a
    /// fixed order.
    pub items: Vec<Source>,
    pub left_out: Vec<LeftOutItem>,
}

impl Sources {
    /// Finds all items. The new archive replaces the files in `outputs`, so the function
    /// returns an error if one of them is an item.
    pub fn find(
        paths: &[PathBuf],
        options: &CreateOptions,
        outputs: &[PathBuf],
        control: &Control,
    ) -> Result<Self, Error> {
        let items = top_items(paths, options.converts_names);
        Self::collect(items, options, outputs, Unreadable::Fails, control)
    }

    /// Finds the items in `rest` and their content. See [`Self::find`]. The function returns
    /// [`Error::NotAdded`] if a required item stays outside.
    pub fn collect(
        mut rest: Vec<FoundItem>,
        options: &CreateOptions,
        outputs: &[PathBuf],
        unreadable: Unreadable,
        control: &Control,
    ) -> Result<Self, Error> {
        let outputs: HashSet<(u64, u64)> = outputs
            .iter()
            .filter_map(|path| Some(identity(&path.symlink_metadata().ok()?)))
            .collect();
        let mut sources = Self::default();
        rest.reverse();
        while let Some(FoundItem {
            path,
            original,
            name,
            is_required,
        }) = rest.pop()
        {
            control.check()?;
            let mut patterns = options.exclusions.iter();
            if !is_required && patterns.any(|pattern| matches_pattern(pattern, &original)) {
                sources.left_out.push(LeftOutItem {
                    path,
                    name,
                    reason: LeftOutReason::Excluded,
                });
                continue;
            }
            let content = Content::read(&path, unreadable);
            let reason = match &content {
                Ok((_, Content::Special)) => Some(LeftOutReason::Special),
                Err(error)
                    if unreadable == Unreadable::StaysOutside
                        && error.kind() == io::ErrorKind::PermissionDenied =>
                {
                    Some(LeftOutReason::NoPermission)
                }
                _ => None,
            };
            if let Some(reason) = reason {
                if is_required {
                    return Err(Error::NotAdded { path, reason });
                }
                sources.left_out.push(LeftOutItem { path, name, reason });
                continue;
            }
            let (metadata, content) = content.map_err(Error::file(&path))?;
            if outputs.contains(&identity(&metadata)) {
                return Err(Error::ReplacesSource(path));
            }
            let kind = match content {
                Content::Folder(children) => {
                    let children = name_items(children, Some(&name), options.converts_names);
                    rest.extend(children.into_iter().rev());
                    SourceKind::Folder
                }
                Content::Symlink(target) => {
                    SourceKind::Symlink(convert(target.to_string_lossy(), options.converts_names))
                }
                Content::File | Content::Special => SourceKind::File {
                    size: metadata.len(),
                },
            };
            let (modified, mode) = attributes(&metadata, options.is_reproducible);
            sources.items.push(Source {
                path,
                name,
                kind,
                modified,
                mode,
            });
        }
        Ok(sources)
    }

    /// Returns the items that an archive cannot contain.
    pub fn special(&self) -> Vec<PathBuf> {
        let items = self.left_out.iter();
        let items = items.filter(|item| item.reason == LeftOutReason::Special);
        items.map(|item| item.path.clone()).collect()
    }

    /// Returns the size of all data in bytes.
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(Source::size).sum()
    }

    /// Returns the number of files and links.
    pub fn files(&self) -> usize {
        let items = self.items.iter();
        items.filter(|item| item.kind != SourceKind::Folder).count()
    }
}

/// The content of an item on the disk.
enum Content {
    File,
    /// The sorted paths of the items in a folder.
    Folder(Vec<PathBuf>),
    /// The target of a symbolic link.
    Symlink(PathBuf),
    /// A socket, a pipe, or a device.
    Special,
}

impl Content {
    /// Reads the attributes and the type of an item. A file must be readable if an unreadable
    /// one stays outside, because the later reader of the file ends the operation.
    fn read(path: &Path, unreadable: Unreadable) -> io::Result<(Metadata, Self)> {
        let metadata = path.symlink_metadata()?;
        let file_type = metadata.file_type();
        let content = if file_type.is_dir() {
            let children = fs::read_dir(path)?.map(|item| item.map(|item| item.path()));
            let mut children = children.collect::<io::Result<Vec<_>>>()?;
            children.sort_unstable();
            Self::Folder(children)
        } else if file_type.is_symlink() {
            Self::Symlink(fs::read_link(path)?)
        } else if file_type.is_file() {
            if unreadable == Unreadable::StaysOutside {
                File::open(path)?;
            }
            Self::File
        } else {
            Self::Special
        };
        Ok((metadata, content))
    }
}

/// An item on the disk with its name in the archive.
#[derive(Debug, PartialEq, Eq)]
pub struct FoundItem {
    pub path: PathBuf,
    /// The name on the disk.
    pub original: String,
    /// The path in the archive.
    pub name: String,
    /// Whether the operation must not leave the item out. The exclusions do not concern it.
    pub is_required: bool,
}

/// Returns the selected items without duplicates.
fn top_items(paths: &[PathBuf], converts_names: bool) -> Vec<FoundItem> {
    let mut paths = paths.to_vec();
    paths.sort_by(|a, b| (a.file_name(), a).cmp(&(b.file_name(), b)));
    paths.dedup();
    name_items(paths, None, converts_names)
}

/// Returns the items for a folder in the archive. Each name occurs only once, also after
/// the change to NFC.
fn name_items(paths: Vec<PathBuf>, folder: Option<&str>, converts_names: bool) -> Vec<FoundItem> {
    let mut names = HashSet::new();
    paths
        .into_iter()
        .filter_map(|path| {
            let original = path.file_name()?.to_string_lossy().into_owned();
            let first = convert(Cow::Borrowed(&original), converts_names);
            let mut name = first.clone();
            let mut number = 2;
            while !names.insert(name.clone()) {
                let next = numbered(Path::new(&first), number, path.is_dir());
                name = next.to_string_lossy().into_owned();
                number += 1;
            }
            if let Some(folder) = folder {
                name = format!("{folder}/{name}");
            }
            Some(FoundItem {
                path,
                original,
                name,
                is_required: false,
            })
        })
        .collect()
}

fn convert(text: Cow<'_, str>, converts_names: bool) -> String {
    match converts_names {
        true => to_nfc(text),
        false => text.into_owned(),
    }
}

fn attributes(metadata: &Metadata, is_reproducible: bool) -> (Timestamp, u16) {
    let mode = permissions(metadata.mode());
    if is_reproducible {
        let time = Timestamp::from_second(FIXED_TIME).expect("the time is valid");
        let is_program = metadata.is_dir() || mode & OWNER_CAN_RUN != 0;
        let mode = match is_program {
            true => FIXED_PROGRAM_MODE,
            false => FIXED_FILE_MODE,
        };
        return (time, mode);
    }
    let nanoseconds = i32::try_from(metadata.mtime_nsec()).unwrap_or_default();
    let time = Timestamp::new(metadata.mtime(), nanoseconds).unwrap_or_default();
    (time, mode)
}

/// Returns whether a name matches a pattern. "*" stands for any text.
fn matches_pattern(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(index) = rest.find(part) else {
            return false;
        };
        rest = &rest[index + part.len()..];
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_matches_the_whole_name() {
        assert!(matches_pattern(".git", ".git"));
        assert!(!matches_pattern(".git", ".github"));
        assert!(!matches_pattern(".git", "a.git"));
        assert!(matches_pattern("._*", "._a"));
        assert!(matches_pattern("._*", "._"));
        assert!(!matches_pattern("._*", ".a"));
        assert!(matches_pattern("*.o", "a.o"));
        assert!(!matches_pattern("*.o", "a.out"));
        assert!(matches_pattern("a*b*c", "a-b-c"));
        assert!(!matches_pattern("a*b*c", "a-c"));
        // The parts must not overlap.
        assert!(!matches_pattern("ab*ba", "aba"));
        assert!(matches_pattern("*", "a"));
        assert!(!matches_pattern("", "a"));
    }

    /// Returns the paths of the items with their names in the archive.
    fn names(items: Vec<FoundItem>) -> Vec<(String, String)> {
        let items = items.into_iter();
        items
            .map(|item| (item.path.to_str().unwrap().to_owned(), item.name))
            .collect()
    }

    fn pairs<const N: usize>(pairs: [(&str, &str); N]) -> Vec<(String, String)> {
        pairs.map(|(a, b)| (a.to_owned(), b.to_owned())).to_vec()
    }

    #[test]
    fn equal_names_get_a_number() {
        let paths = ["/x/a.txt", "/b/a.txt", "/b/a.txt", "/c", "/"].map(PathBuf::from);
        let expected = [("/b/a.txt", "a.txt"), ("/x/a.txt", "a 2.txt"), ("/c", "c")];
        assert_eq!(names(top_items(&paths, true)), pairs(expected));
    }

    #[test]
    fn names_that_the_conversion_makes_equal_get_a_number() {
        // A network volume can contain both names in one folder.
        let paths = ["/d/か\u{3099}.txt", "/d/が.txt"]
            .map(PathBuf::from)
            .to_vec();
        let items = |converts| names(name_items(paths.clone(), Some("d"), converts));
        let expected = [
            ("/d/か\u{3099}.txt", "d/が.txt"),
            ("/d/が.txt", "d/が 2.txt"),
        ];
        assert_eq!(items(true), pairs(expected));
        let expected = [
            ("/d/か\u{3099}.txt", "d/か\u{3099}.txt"),
            ("/d/が.txt", "d/が.txt"),
        ];
        assert_eq!(items(false), pairs(expected));
    }
}
