//! The items of an archive in the order of the list.

use std::{cmp::Ordering, collections::HashSet};

use valise_core::{Archive, Entry, EntryId, EntryKind};

use super::kind::{Content, describe};

/// The items of an archive with everything that the list needs to be fast.
///
/// The creation sorts all names, so create the value in a background thread.
#[derive(Debug)]
pub struct Listing {
    archive: Archive,
    /// One value for each entry of the archive.
    facts: Vec<Facts>,
    files: usize,
    folders: usize,
    bytes: Option<u64>,
}

/// What the app adds to an [`Entry`].
#[derive(Debug)]
struct Facts {
    content: Content,
    kind: String,
    /// The position in the order of all names.
    rank: u32,
    /// The text for a search.
    lowercase: String,
    /// Whether macOS made the item, or a folder around it, for its own use.
    is_metadata: bool,
    compressed: Option<u64>,
}

/// A visible line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: EntryId,
    /// The number of folders around the item. A search shows no tree.
    pub depth: usize,
}

/// A column of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Column {
    #[default]
    Name,
    Size,
    Compressed,
    Modified,
    Kind,
}

/// The order of the items in each folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub is_descending: bool,
}

impl Column {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Size => "Size",
            Self::Compressed => "Compressed",
            Self::Modified => "Modified",
            Self::Kind => "Kind",
        }
    }
}

impl Sort {
    /// Returns the order after a click on the head of a column.
    pub fn click(self, column: Column) -> Self {
        Self {
            column,
            is_descending: if self.column == column {
                !self.is_descending
            } else {
                // The largest and the latest items are the interesting ones.
                matches!(column, Column::Size | Column::Compressed | Column::Modified)
            },
        }
    }
}

impl Listing {
    /// Prepares the items of an archive.
    pub fn new(archive: Archive) -> Self {
        let entries = archive.entries();
        let mut facts: Vec<Facts> = Vec::with_capacity(entries.len());
        for entry in entries {
            let (content, kind) = describe(entry);
            // A folder always stands before its content.
            let in_metadata = entry.parent.is_some_and(|id| facts[id.index()].is_metadata);
            facts.push(Facts {
                content,
                kind,
                rank: 0,
                lowercase: entry.name.to_lowercase(),
                is_metadata: in_metadata || entry.is_mac_metadata(),
                compressed: entry
                    .compressed_size
                    .filter(|_| entry.kind != EntryKind::Folder),
            });
        }
        let mut order: Vec<usize> = (0..facts.len()).collect();
        order.sort_by(|&a, &b| natural_order(&facts[a].lowercase, &facts[b].lowercase));
        for (rank, index) in (0..).zip(order) {
            facts[index].rank = rank;
        }
        for (index, entry) in entries.iter().enumerate().rev() {
            if let (Some(size), Some(parent)) = (facts[index].compressed, entry.parent) {
                *facts[parent.index()].compressed.get_or_insert(0) += size;
            }
        }
        let visible = || {
            entries
                .iter()
                .zip(&facts)
                .filter(|(_, facts)| !facts.is_metadata)
        };
        let folders = visible()
            .filter(|(entry, _)| entry.kind == EntryKind::Folder)
            .count();
        let files = visible().count() - folders;
        let bytes = visible()
            .filter(|(entry, _)| entry.kind == EntryKind::File)
            .map(|(entry, _)| entry.size)
            .sum();
        Self {
            facts,
            files,
            folders,
            bytes,
            archive,
        }
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn entry(&self, id: EntryId) -> &Entry {
        self.archive.entry(id)
    }

    /// Returns the number of files and links without the metadata of macOS.
    pub fn files(&self) -> usize {
        self.files
    }

    /// Returns the number of folders without the metadata of macOS.
    pub fn folders(&self) -> usize {
        self.folders
    }

    /// Returns the size of all files without the metadata of macOS.
    pub fn bytes(&self) -> Option<u64> {
        self.bytes
    }

    pub fn content(&self, id: EntryId) -> Content {
        self.facts[id.index()].content
    }

    /// Returns the name of the type, such as "PNG image".
    pub fn kind(&self, id: EntryId) -> &str {
        &self.facts[id.index()].kind
    }

    /// Returns the size in the archive. The size of a folder is the sum of its
    /// content.
    pub fn compressed(&self, id: EntryId) -> Option<u64> {
        self.facts[id.index()].compressed
    }

    /// Returns whether macOS made the item for its own use.
    pub fn is_metadata(&self, id: EntryId) -> bool {
        self.facts[id.index()].is_metadata
    }

    /// Returns the folder that is open at the start: a folder that contains
    /// everything else.
    pub fn only_folder(&self) -> Option<EntryId> {
        let mut roots = self
            .archive
            .roots()
            .iter()
            .filter(|id| !self.is_metadata(**id));
        match (roots.next(), roots.next()) {
            (Some(id), None) if !self.entry(*id).children.is_empty() => Some(*id),
            _ => None,
        }
    }

    /// Returns the visible lines of the tree.
    pub fn tree(&self, open: &HashSet<EntryId>, sort: Sort, shows_metadata: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        let sorted = |ids: &[EntryId], depth| {
            let ids = ids.iter().copied();
            let mut ids: Vec<EntryId> = ids
                .filter(|id| shows_metadata || !self.is_metadata(*id))
                .collect();
            self.sort(&mut ids, sort);
            // The stack returns the last item first.
            ids.into_iter()
                .rev()
                .map(move |id| Row { id, depth })
                .collect::<Vec<_>>()
        };
        let mut stack = sorted(self.archive.roots(), 0);
        while let Some(row) = stack.pop() {
            rows.push(row);
            if open.contains(&row.id) {
                stack.extend(sorted(&self.entry(row.id).children, row.depth + 1));
            }
        }
        rows
    }

    /// Returns all items whose names contain a text.
    pub fn search(&self, query: &str, sort: Sort, shows_metadata: bool) -> Vec<Row> {
        let query = query.to_lowercase();
        let mut ids: Vec<EntryId> = self
            .archive
            .ids()
            .filter(|id| {
                let facts = &self.facts[id.index()];
                (shows_metadata || !facts.is_metadata) && facts.lowercase.contains(&query)
            })
            .collect();
        self.sort(&mut ids, sort);
        ids.into_iter().map(|id| Row { id, depth: 0 }).collect()
    }

    fn sort(&self, ids: &mut [EntryId], sort: Sort) {
        let facts = |id: EntryId| &self.facts[id.index()];
        let compare = |&a: &EntryId, &b: &EntryId| {
            let order = match sort.column {
                Column::Name => Ordering::Equal,
                Column::Size => self.entry(a).size.cmp(&self.entry(b).size),
                Column::Compressed => facts(a).compressed.cmp(&facts(b).compressed),
                Column::Modified => self.entry(a).modified.cmp(&self.entry(b).modified),
                Column::Kind => facts(a).kind.cmp(&facts(b).kind),
            };
            let order = order.then(facts(a).rank.cmp(&facts(b).rank));
            if sort.is_descending {
                order.reverse()
            } else {
                order
            }
        };
        ids.sort_unstable_by(compare);
    }
}

/// Compares two names in the way of the Finder: "a 2" stands before "a 10".
fn natural_order(first: &str, second: &str) -> Ordering {
    let (mut a, mut b) = (first, second);
    loop {
        let (x, y) = (digits(a), digits(b));
        if x.is_empty() || y.is_empty() {
            let mut letters = (a.chars(), b.chars());
            match (letters.0.next(), letters.1.next()) {
                (Some(x), Some(y)) if x == y => (a, b) = (letters.0.as_str(), letters.1.as_str()),
                // Equal names keep the order of the archive.
                (x, y) => return x.cmp(&y),
            }
        } else {
            let value = |digits: &str| digits.trim_start_matches('0').to_owned();
            let (left, right) = (value(x), value(y));
            let order = left.len().cmp(&right.len()).then_with(|| left.cmp(&right));
            if order.is_ne() {
                return order;
            }
            (a, b) = (&a[x.len()..], &b[y.len()..]);
        }
    }
}

/// Returns the number at the start of a text.
fn digits(text: &str) -> &str {
    let end = text.bytes().take_while(u8::is_ascii_digit).count();
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::archive;

    fn names(listing: &Listing, rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), listing.entry(row.id).name))
            .collect()
    }

    /// The start of a file with the metadata of macOS.
    const METADATA: &[u8] = &[0, 5, 0x16, 7];

    fn sample() -> Listing {
        Listing::new(archive(&[
            ("Trip/photo 10.jpg", &[1; 30]),
            ("Trip/photo 2.jpg", &[1; 10]),
            ("Trip/Plan.txt", &[1; 20]),
            ("Trip/._Plan.txt", METADATA),
            ("__MACOSX/Trip/._x", METADATA),
        ]))
    }

    fn sorted(listing: &Listing, column: Column, is_descending: bool) -> Vec<String> {
        let open = listing.only_folder().into_iter().collect();
        let sort = Sort {
            column,
            is_descending,
        };
        names(listing, &listing.tree(&open, sort, false))
    }

    #[test]
    fn the_names_have_a_natural_order() {
        let listing = sample();
        assert_eq!(
            sorted(&listing, Column::Name, false),
            ["Trip", "  photo 2.jpg", "  photo 10.jpg", "  Plan.txt"]
        );
        assert_eq!(natural_order("a01", "a1"), Ordering::Equal);
        assert_eq!(natural_order("a", "a1"), Ordering::Less);
        assert_eq!(natural_order("1", "a"), Ordering::Less);
        assert_eq!(
            natural_order("99999999999999999999999", "100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn a_column_changes_the_order() {
        let listing = sample();
        assert_eq!(
            sorted(&listing, Column::Size, true),
            ["Trip", "  photo 10.jpg", "  Plan.txt", "  photo 2.jpg"]
        );
        assert_eq!(
            sorted(&listing, Column::Kind, false),
            ["Trip", "  photo 2.jpg", "  photo 10.jpg", "  Plan.txt"]
        );
        let sort = Sort::default().click(Column::Size);
        assert!(sort.is_descending);
        assert!(!sort.click(Column::Size).is_descending);
        assert!(!sort.click(Column::Kind).is_descending);
    }

    #[test]
    fn the_metadata_of_macos_is_hidden() {
        let listing = sample();
        assert_eq!((listing.files(), listing.folders()), (3, 1));
        assert_eq!(listing.bytes(), Some(60));
        let rows = listing.tree(&HashSet::new(), Sort::default(), true);
        assert_eq!(names(&listing, &rows), ["__MACOSX", "Trip"]);
        let found = listing.search("x", Sort::default(), false);
        assert_eq!(names(&listing, &found), ["Plan.txt"]);
        let found = listing.search("x", Sort::default(), true);
        assert_eq!(names(&listing, &found).len(), 4);
    }

    #[test]
    fn an_ordinary_file_with_the_name_of_metadata_is_visible() {
        let listing = Listing::new(archive(&[
            ("Trip/._Plan.txt", b"text"),
            ("__MACOSX/Trip/._x", METADATA),
            ("__MACOSX/Trip 2/._y", b"text"),
        ]));
        assert_eq!((listing.files(), listing.folders()), (2, 3));
        let found = listing.search("._", Sort::default(), false);
        assert_eq!(names(&listing, &found), ["._Plan.txt", "._y"]);
    }

    #[test]
    fn a_search_ignores_the_case() {
        let listing = sample();
        let found = listing.search("PHOTO", Sort::default(), false);
        assert_eq!(names(&listing, &found), ["photo 2.jpg", "photo 10.jpg"]);
        assert!(listing.search("nothing", Sort::default(), false).is_empty());
    }

    #[test]
    fn only_a_single_folder_is_open() {
        assert!(sample().only_folder().is_some());
        let listing = Listing::new(archive(&[("a/b", b""), ("c", b"")]));
        assert_eq!(listing.only_folder(), None);
        let listing = Listing::new(archive(&[("a", b"")]));
        assert_eq!(listing.only_folder(), None);
    }
}
