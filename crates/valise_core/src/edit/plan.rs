//! Decides what happens to each record of an archive.

use std::collections::{HashMap, HashSet};

use super::Changes;
use crate::{
    Archive, Control, EntryId, Error,
    format::{Flow, Wanted},
    mac_metadata::{self, FOLDER as METADATA_FOLDER, item_name},
    safety::split_path,
    tree::{RawName, Record, RecordKind},
};

/// What happens to a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The record stays without a change.
    Keep,
    /// The record gets another path.
    Rename(RawName),
    Remove,
}

/// The new state of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Same,
    /// The item has another path.
    Moved(String),
    Removed,
}

/// The changes of the records in the order of the archive.
#[derive(Debug)]
pub struct Plan<'a> {
    archive: &'a Archive,
    outcomes: Vec<Outcome>,
    /// The new targets of the hard links.
    targets: HashMap<usize, RawName>,
    /// The hard links with their own data whose file does not stay.
    detached: HashSet<usize>,
}

/// The type and the size of a record. A check of the new archive compares them.
pub type Description = (String, &'static str, Option<u64>);

impl<'a> Plan<'a> {
    /// The password lets the function read the metadata of the Mac.
    pub fn new(
        changes: &'a Changes,
        password: Option<&str>,
        control: &Control,
    ) -> Result<Self, Error> {
        let archive = changes.archive();
        let states = states(changes, password, control)?;
        let outcomes =
            archive
                .owners()
                .iter()
                .map(|owner| match owner.map(|id| &states[id.index()]) {
                    None | Some(State::Same) => Outcome::Keep,
                    Some(State::Moved(path)) => Outcome::Rename(RawName::Unicode(path.clone())),
                    Some(State::Removed) => Outcome::Remove,
                });
        let mut plan = Self {
            outcomes: outcomes.collect(),
            targets: HashMap::new(),
            detached: HashSet::new(),
            archive,
        };
        plan.follow_hard_links();
        Ok(plan)
    }

    /// Returns whether no item of the archive stays.
    pub fn is_empty(&self) -> bool {
        let mut outcomes = self.archive.owners().iter().zip(&self.outcomes);
        !outcomes.any(|(owner, outcome)| owner.is_some() && *outcome != Outcome::Remove)
    }

    pub fn outcome(&self, record: usize) -> &Outcome {
        &self.outcomes[record]
    }

    /// Returns the new path of a record, or `None` if the record does not stay.
    pub fn name(&self, record: usize) -> Option<&RawName> {
        match &self.outcomes[record] {
            Outcome::Keep => Some(&self.records()[record].name),
            Outcome::Rename(name) => Some(name),
            Outcome::Remove => None,
        }
    }

    /// Returns the new target of a hard link, or `None` if the target stays.
    pub fn target(&self, record: usize) -> Option<&RawName> {
        self.targets.get(&record)
    }

    /// Returns whether a hard link must become a file, because its target does not stay.
    pub fn is_detached(&self, record: usize) -> bool {
        self.detached.contains(&record)
    }

    pub fn records(&self) -> &'a [Record] {
        self.archive.records()
    }

    /// Returns the size of the data that the new archive takes from the old one.
    pub fn size(&self) -> u64 {
        let records = self.records().iter().enumerate();
        records
            .filter(|(index, _)| self.outcomes[*index] != Outcome::Remove)
            .filter_map(|(_, record)| record.size)
            .sum()
    }

    /// Describes the records that the new archive must contain.
    pub fn descriptions(&self) -> Vec<Description> {
        let encoding = self.archive.current_encoding();
        let records = self.records().iter().enumerate();
        records
            .filter_map(|(index, record)| {
                let mut description = describe(record, self.name(index)?.decode(encoding));
                if has_own_data(record) {
                    description.1 = FILE;
                }
                Some(description)
            })
            .collect()
    }

    /// Changes the targets of the hard links to renamed files. If a file does not stay, its
    /// first remaining link gets the data, and a link with its own data becomes a file.
    fn follow_hard_links(&mut self) {
        let records = self.records();
        let is_link = |record: &Record| matches!(record.kind, RecordKind::HardLink(_));
        if !records.iter().any(is_link) {
            return;
        }
        let encoding = self.archive.current_encoding();
        let readable = |name: &RawName| RawName::Unicode(name.decode(encoding)).path();
        // The latest record with each path, and the links to each file.
        let mut latest: HashMap<Box<[u8]>, usize> = HashMap::new();
        // A target can have another Unicode form than the name of the file.
        let mut latest_readable: HashMap<Box<[u8]>, usize> = HashMap::new();
        let mut files: HashMap<usize, usize> = HashMap::new();
        let mut links: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut positions: HashMap<usize, usize> = HashMap::new();
        let mut links_with_data: Vec<(usize, usize)> = Vec::new();
        for (index, record) in records.iter().enumerate() {
            let path = record.name.path();
            let found = match &record.kind {
                RecordKind::HardLink(target) if target.path() != path => latest
                    .get(&target.path())
                    .or_else(|| latest_readable.get(&readable(target))),
                // GNU tar writes a link to itself if the user names a file twice.
                RecordKind::HardLink(_) if !has_own_data(record) => {
                    if let Outcome::Rename(name) = &self.outcomes[index] {
                        self.targets.insert(index, name.clone());
                    }
                    continue;
                }
                _ => None,
            };
            if let Some(&found) = found {
                if has_own_data(record) {
                    links_with_data.push((index, found));
                } else {
                    let file = files.get(&found).copied().unwrap_or(found);
                    files.insert(index, file);
                    let position = *positions.entry(file).or_insert_with(|| {
                        links.push((file, Vec::new()));
                        links.len() - 1
                    });
                    links[position].1.push(index);
                }
            }
            if !path.is_ascii() {
                latest_readable.insert(readable(&record.name), index);
            }
            latest.insert(path, index);
        }
        for (file, links) in links {
            let is_kept = |link: &usize| self.outcomes[*link] != Outcome::Remove;
            let remaining: Vec<usize> = links.into_iter().filter(is_kept).collect();
            let mut remaining = remaining.into_iter();
            if self.outcomes[file] == Outcome::Remove {
                let Some(heir) = remaining.next() else {
                    continue;
                };
                let name = self.name(heir).cloned().expect("the link stays");
                self.outcomes[file] = Outcome::Rename(name);
                self.outcomes[heir] = Outcome::Remove;
            }
            if let Outcome::Rename(name) = &self.outcomes[file] {
                let name = name.clone();
                self.targets
                    .extend(remaining.map(|link| (link, name.clone())));
            }
        }
        for (link, file) in links_with_data {
            match &self.outcomes[file] {
                Outcome::Keep => {}
                Outcome::Rename(name) => {
                    self.targets.insert(link, name.clone());
                }
                Outcome::Remove => {
                    self.detached.insert(link);
                }
            }
        }
    }
}

/// Finds the new state of each item. A folder always stands before its content.
fn states(
    changes: &Changes,
    password: Option<&str>,
    control: &Control,
) -> Result<Vec<State>, Error> {
    let archive = changes.archive();
    let mut states: Vec<State> = Vec::with_capacity(archive.entries().len());
    for id in archive.ids() {
        let entry = archive.entry(id);
        let parent = entry.parent.map(|parent| &states[parent.index()]);
        let name = changes.new_name(id);
        let state = match parent {
            _ if changes.removed.contains(&id) => State::Removed,
            Some(State::Removed) => State::Removed,
            Some(State::Moved(parent)) => {
                State::Moved(format!("{parent}/{}", name.unwrap_or(&entry.name)))
            }
            None | Some(State::Same) => match (name, entry.parent) {
                (None, _) => State::Same,
                (Some(name), Some(parent)) => {
                    State::Moved(format!("{}/{name}", archive.entry_path(parent)))
                }
                (Some(name), None) => State::Moved(name.to_owned()),
            },
        };
        states.push(state);
    }
    follow_metadata(changes, &mut states, password, control)?;
    for state in &states {
        if let State::Moved(path) = state
            && split_path(path).is_err()
        {
            return Err(Error::InvalidName(path.clone()));
        }
    }
    Ok(states)
}

/// Moves and removes the metadata of the Mac together with its item. The user can hide the
/// metadata, and would not know that it stays.
fn follow_metadata(
    changes: &Changes,
    states: &mut [State],
    password: Option<&str>,
    control: &Control,
) -> Result<(), Error> {
    let archive = changes.archive();
    let is_changed = |id: EntryId| changes.is_removed(id) || changes.new_name(id).is_some();
    let mut found = mac_metadata::find(archive);
    found.retain(|owner, item| !is_changed(*item) && states[owner.index()] != State::Same);
    let metadata = apple_doubles(archive, found.values().copied(), password, control)?;
    for (owner, item) in found {
        if !metadata.contains(&item) {
            continue;
        }
        let is_adjacent = archive.entry(item).parent == archive.entry(owner).parent;
        states[item.index()] = match &states[owner.index()] {
            State::Same => continue,
            State::Removed => State::Removed,
            State::Moved(path) => State::Moved(item_name(path, is_adjacent)),
        };
    }
    // The folders for the metadata have the same paths as the folders of the items.
    let folder = archive
        .roots()
        .iter()
        .find(|id| archive.entry(**id).name == METADATA_FOLDER);
    let mut rest: Vec<(EntryId, &[EntryId])> = folder
        .map(|id| (*id, archive.roots()))
        .into_iter()
        .collect();
    while let Some((folder, owners)) = rest.pop() {
        for &id in &archive.entry(folder).children {
            let name = &archive.entry(id).name;
            let mut owners = owners.iter();
            let owner = owners.find(|owner| {
                let owner = archive.entry(**owner);
                owner.name == *name && !owner.children.is_empty()
            });
            let Some(&owner) = owner.filter(|_| !archive.entry(id).children.is_empty()) else {
                continue;
            };
            rest.push((id, &archive.entry(owner).children));
            if !is_changed(id) {
                states[id.index()] = match &states[owner.index()] {
                    State::Same => State::Same,
                    State::Removed => State::Removed,
                    State::Moved(path) => State::Moved(format!("{METADATA_FOLDER}/{path}")),
                };
            }
        }
    }
    Ok(())
}

/// Returns the items whose data has the format of the metadata. A user can give the name of
/// such an item to an ordinary file, and an unreadable item can be such a file.
fn apple_doubles(
    archive: &Archive,
    items: impl Iterator<Item = EntryId>,
    password: Option<&str>,
    control: &Control,
) -> Result<HashSet<EntryId>, Error> {
    let items: HashMap<usize, EntryId> = items
        .filter_map(|id| {
            let source = archive.entry(id).original.unwrap_or(id);
            Some((archive.entry(source).record?, id))
        })
        .collect();
    let mut found = HashSet::new();
    if items.is_empty() {
        return Ok(found);
    }
    let reader = archive.volumes().reader(control);
    let mut wanted = Wanted::new(items.keys().copied());
    let result = archive.visit(
        reader,
        &mut wanted,
        password,
        control,
        false,
        &mut |record, read| {
            let mut start = [0; mac_metadata::MAGIC.len()];
            let mut length = 0;
            while length < start.len() {
                match read(&mut start[length..]) {
                    Ok(0) => break,
                    Ok(count) => length += count,
                    Err(Error::Damaged { .. } | Error::Unsupported(_)) => return Ok(Flow::Broken),
                    Err(error) => return Err(error),
                }
            }
            if start[..length] == mac_metadata::MAGIC {
                found.insert(items[&record]);
            }
            Ok(Flow::Next)
        },
    );
    match result {
        Ok(()) | Err(Error::Damaged { .. } | Error::Unsupported(_)) => Ok(found),
        Err(error) => Err(error),
    }
}

/// The types in a [`Description`].
pub const FILE: &str = "file";
pub const FOLDER: &str = "folder";
pub const LINK: &str = "link";

/// Returns whether a hard link repeats the data of its file. The new archive then contains
/// it as another file.
pub fn has_own_data(record: &Record) -> bool {
    matches!(record.kind, RecordKind::HardLink(_)) && record.size.is_some_and(|size| size > 0)
}

/// Describes a record with the given path.
pub fn describe(record: &Record, path: String) -> Description {
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let path = parts.collect::<Vec<_>>().join("/");
    let (kind, size) = match &record.kind {
        RecordKind::File => (FILE, record.size),
        RecordKind::Folder => (FOLDER, None),
        RecordKind::Symlink(_) => (LINK, None),
        RecordKind::HardLink(_) if has_own_data(record) => (FILE, record.size),
        RecordKind::HardLink(_) => ("hard link", None),
        RecordKind::Special => ("device", None),
    };
    (path, kind, size)
}
