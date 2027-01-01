//! Describes an archive to libarchive, and returns the content.

use std::{
    io::{self, Cursor, Read},
    rc::Rc,
};

use blake2s_simd::blake2sp;
use flate2::Crc;
use valise_libarchive::Reader;

use super::{
    Header, Item, Layout, Version,
    data::{ItemData, ItemReader, Source},
    keys::{BLOCK_SIZE, Key, Keys},
    rar4, rar5,
    scan::{check_password, scan},
};
use crate::{
    Control, Error,
    format::{
        Container, Data, Decoder, Flow, LONGEST_TEXT, Listing, RecordList, Request, Wanted,
        error_reason, library,
    },
    tree::RecordKind,
    volumes::Volumes,
};

/// Lists the content of an archive. Returns `None` for a file that only libarchive can read.
pub(in crate::format) fn list(
    volumes: &Volumes,
    password: Option<&str>,
    control: &Control,
) -> Result<Option<Listing>, Error> {
    let Some(mut layout) = scan(volumes, control, &mut Keys::new(password, control))? else {
        return Ok(None);
    };
    let (list, damage) = read_list(&layout, volumes, control)?;
    let damage = damage.or(layout.damage.take());
    if let Some(reason) = damage.as_ref().filter(|_| list.records.is_empty()) {
        return Err(Error::damaged(reason));
    }
    Ok(Some(Listing {
        records: list.records,
        format: library::RAR.to_owned(),
        damage,
        container: Container::ReadOnly,
        decoder: Box::new(RarDecoder { layout }),
    }))
}

/// Reads the names and the properties of all items with libarchive. Returns also the reason if
/// the list is incomplete.
fn read_list(
    layout: &Layout,
    volumes: &Volumes,
    control: &Control,
) -> Result<(RecordList, Option<String>), Error> {
    let to_error = |error| library::to_error(volumes, control, error);
    let source = Source::new(volumes.reader(control));
    let members = layout.items.iter().map(move |item| Member {
        item,
        data: has_plain_target(item).then(|| ItemData::new(source.clone(), &item.data, None)),
        is_last: false,
    });
    let archive = PlainArchive::new(layout.version, false, members);
    let mut reader = Reader::from_stream(archive, None).map_err(to_error)?;
    let mut list = RecordList::new();
    for item in &layout.items {
        control.check()?;
        let header = match reader.next_header().map_err(to_error) {
            Ok(Some(header)) => header,
            Ok(None) => break,
            Err(error @ Error::Damaged { .. }) if !list.records.is_empty() => {
                return Ok((list, Some(error_reason(&error))));
            }
            Err(error) => return Err(error),
        };
        let mut record = library::to_record(header, &reader.format_name());
        record.is_encrypted = item.lock.is_some() && item.stored_size() > 0;
        if is_rar4_symlink(item) && !has_plain_target(item) {
            record.kind = RecordKind::Symlink(None);
        }
        list.push(record)?;
    }
    Ok((list, None))
}

/// Returns whether the data of the item is the target of a link. RAR 5 has the target in the
/// header instead.
fn is_rar4_symlink(item: &Item) -> bool {
    matches!(&item.header, Header::Rar4(header) if header.is_symlink())
}

/// Returns whether libarchive can read the target of a link.
fn has_plain_target(item: &Item) -> bool {
    is_rar4_symlink(item)
        && item.lock.is_none()
        && item.is_stored
        && item.is_complete
        && (1..=LONGEST_TEXT as u64).contains(&item.stored_size())
}

/// An item in an archive for libarchive.
struct Member<'a> {
    item: &'a Item,
    /// The data that libarchive needs. Without it, the archive contains only the header.
    data: Option<ItemData<'a>>,
    /// Whether libarchive reads no item after this one.
    is_last: bool,
}

/// An archive without an encryption and without parts. libarchive reads it from the start to the
/// end, so it creates each header on demand.
struct PlainArchive<'a, I> {
    version: Version,
    members: I,
    bytes: Cursor<Vec<u8>>,
    data: Option<io::Take<ItemReader<'a>>>,
    has_end: bool,
}

impl<'a, I: Iterator<Item = Member<'a>>> PlainArchive<'a, I> {
    fn new(version: Version, is_solid: bool, members: I) -> Self {
        Self {
            version,
            members,
            bytes: Cursor::new(match version {
                Version::Rar4 => rar4::start(),
                Version::Rar5 => rar5::start(is_solid),
            }),
            data: None,
            has_end: false,
        }
    }

    /// Continues with the next item or with the end. Returns `false` after the end.
    fn advance(&mut self) -> io::Result<bool> {
        let Some(member) = self.members.next() else {
            self.bytes = Cursor::new(match self.version {
                Version::Rar4 => rar4::end(),
                Version::Rar5 => rar5::end(),
            });
            return Ok(!std::mem::replace(&mut self.has_end, true));
        };
        let Member {
            item,
            data,
            is_last,
        } = member;
        let has_data = data.is_some();
        let mut length = 0;
        if let Some(data) = data {
            length = data.length();
            // libarchive decompresses an item until the end of its data before it continues
            // with the next one. The padding of the encryption would be invalid data.
            if !is_last && self.version == Version::Rar5 && item.lock.is_some() {
                length = data.compressed_length()?.unwrap_or(length);
            }
            self.data = Some(data.into_reader().take(length));
        }
        self.bytes = Cursor::new(match &item.header {
            Header::Rar4(header) => header.to_bytes(item.size, length, !has_plain_target(item)),
            Header::Rar5(header) => header.to_bytes(item.size, length, !has_data),
        });
        Ok(true)
    }
}

impl<'a, I: Iterator<Item = Member<'a>>> Read for PlainArchive<'a, I> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.bytes.read(buffer)?;
            if count > 0 || buffer.is_empty() {
                return Ok(count);
            }
            if let Some(data) = &mut self.data {
                let count = data.read(buffer)?;
                if count > 0 {
                    return Ok(count);
                }
                self.data = None;
            }
            if !self.advance()? {
                return Ok(0);
            }
        }
    }
}

#[derive(Debug)]
struct RarDecoder {
    layout: Layout,
}

impl Decoder for RarDecoder {
    fn supports_encryption(&self) -> bool {
        true
    }

    fn visit(
        &self,
        request: Request<'_>,
        wanted: &mut Wanted,
        each: &mut dyn FnMut(usize, &mut Data<'_>) -> Result<Flow, Error>,
    ) -> Result<(), Error> {
        let Request {
            volumes,
            reader,
            password,
            control,
            ..
        } = request;
        let layout = &self.layout;
        let mut keys = Keys::new(password, control);
        // The password can differ from the one that opened the list.
        if let Some(hidden) = &layout.hidden {
            check_password(volumes, control, &mut keys, layout.version, hidden)?;
        }
        let mut session = Session {
            layout,
            volumes,
            control,
            source: Source::new(reader),
            keys,
            is_proven: layout.hidden.is_some(),
            group: None,
        };
        for index in 0..layout.items.len() {
            if wanted.is_empty() {
                break;
            }
            if !wanted.contains(index) || session.is_unreachable(index) {
                continue;
            }
            control.check()?;
            wanted.take(index);
            let mut is_right = false;
            let flow = match session.open(index, wanted) {
                Ok(mut content) => {
                    let flow = each(index, &mut |buffer| content.read(buffer))?;
                    is_right = content.proves_password;
                    flow
                }
                Err(error) => {
                    let mut error = Some(error);
                    each(index, &mut |_| match error.take() {
                        Some(error) => Err(error),
                        None => Ok(0),
                    })?
                }
            };
            session.is_proven |= is_right;
            if flow == Flow::Stop {
                break;
            }
        }
        Ok(())
    }
}

/// Reads the content of several items.
struct Session<'a> {
    layout: &'a Layout,
    volumes: &'a Volumes,
    control: &'a Control,
    source: Source,
    keys: Keys<'a>,
    /// Whether the password is right. A wrong password results in invalid data, so all errors
    /// before the proof concern the password.
    is_proven: bool,
    group: Option<Group<'a>>,
}

/// Compressed items that libarchive reads together, because each one needs the content of the
/// items before it. In most archives, a group has only one item.
struct Group<'a> {
    reader: Reader<'a>,
    /// The sorted numbers of the items.
    members: Vec<usize>,
    /// The number of members that libarchive reached.
    reached: usize,
    /// Whether libarchive cannot continue after an error.
    is_broken: bool,
    /// Whether the archive has an encrypted member, but no value that proves its password.
    has_unproven_password: bool,
}

impl Group<'_> {
    /// Returns whether libarchive reaches an item later.
    fn follows(&self, index: usize) -> bool {
        self.members[self.reached..].binary_search(&index).is_ok()
    }
}

/// The content of an item.
struct Content<'s, 'a> {
    source: ContentSource<'s, 'a>,
    version: Version,
    /// Turns an error of libarchive into an error of this crate.
    volumes: &'a Volumes,
    control: &'a Control,
    /// The comparison with the size and the checksums. It is `None` after the end.
    check: Option<Check>,
    /// Whether an error means that the password is wrong.
    doubts_password: bool,
    /// Whether the content proved the password.
    proves_password: bool,
}

enum ContentSource<'s, 'a> {
    Empty,
    Stored(Box<ItemReader<'a>>),
    Compressed(&'s mut Group<'a>),
}

impl<'a> Session<'a> {
    /// Returns whether an error in an earlier item prevents that libarchive reaches an item.
    fn is_unreachable(&self, index: usize) -> bool {
        self.group
            .as_ref()
            .is_some_and(|group| group.is_broken && group.follows(index))
    }

    /// Starts to read an item. `wanted` contains the items that the caller needs later.
    fn open(&mut self, index: usize, wanted: &Wanted) -> Result<Content<'_, 'a>, Error> {
        let item = &self.layout.items[index];
        let (volumes, control, is_proven) = (self.volumes, self.control, self.is_proven);
        let version = self.layout.version;
        let stored_size = item.stored_size();
        if !item.is_complete {
            return Err(Error::damaged("the archive does not contain all data"));
        }
        if item.lock.is_some() && !stored_size.is_multiple_of(BLOCK_SIZE as u64) {
            return Err(Error::damaged("the size of the encrypted data is invalid"));
        }
        let (data, is_certain) = self.data(item)?;
        let key = match &item.checksums.key {
            Some(parameters) => Some(self.keys.get(parameters)?.0),
            None => None,
        };
        let mut doubts_password = !is_certain;
        let source = if item.size == 0 || stored_size == 0 {
            ContentSource::Empty
        } else if item.is_stored {
            ContentSource::Stored(Box::new(data.into_reader()))
        } else {
            let group = self.advance(index, wanted)?;
            doubts_password |= group.has_unproven_password;
            ContentSource::Compressed(group)
        };
        // The target of a link in RAR 5 is a part of the header.
        let is_link = matches!(&item.header, Header::Rar5(header) if header.is_link);
        Ok(Content {
            source,
            version,
            volumes,
            control,
            check: (!is_link).then(|| Check::new(item, key)),
            doubts_password: doubts_password && !is_proven,
            proves_password: false,
        })
    }

    /// Returns the data of an item, and whether its password is certain.
    fn data(&mut self, item: &'a Item) -> Result<(ItemData<'a>, bool), Error> {
        let (lock, is_certain) = match &item.lock {
            Some(lock) => {
                let (key, is_certain) = self.keys.get(&lock.parameters)?;
                let iv = lock.iv.or(key.iv).unwrap_or_default();
                (Some((key, iv)), is_certain)
            }
            None => (None, true),
        };
        let data = ItemData::new(self.source.clone(), &item.data, lock);
        Ok((data, is_certain))
    }

    /// Moves libarchive to a compressed item.
    fn advance(&mut self, index: usize, wanted: &Wanted) -> Result<&mut Group<'a>, Error> {
        let (volumes, control) = (self.volumes, self.control);
        let group = match self.group.take().filter(|group| group.follows(index)) {
            Some(group) => group,
            None => self.open_group(index, wanted)?,
        };
        let has_unproven_password = group.has_unproven_password && !self.is_proven;
        let group = self.group.insert(group);
        while let Some(&member) = group.members.get(group.reached) {
            group.reached += 1;
            let error = match group.reader.next_header() {
                Ok(Some(_)) if member == index => break,
                Ok(Some(_)) => continue,
                Ok(None) => Error::damaged("the data ends too early"),
                Err(error) => library::to_error(volumes, control, error),
            };
            group.is_broken = true;
            return Err(explain(error, self.layout.version, has_unproven_password));
        }
        Ok(group)
    }

    /// Starts a group with an item, and with all items that depend on the same content.
    fn open_group(&mut self, index: usize, wanted: &Wanted) -> Result<Group<'a>, Error> {
        let items = &self.layout.items;
        let is_first = |index: &usize| items[*index].is_compressed() && !items[*index].is_solid;
        let first = (0..=index).rev().find(is_first).unwrap_or(0);
        let mut members: Vec<usize> = (first..items.len())
            .filter(|member| items[*member].is_compressed())
            .take_while(|member| *member == first || !is_first(member))
            .collect();
        let last = members
            .iter()
            .rposition(|member| *member == index || wanted.contains(*member))
            .unwrap_or_default();
        members.truncate(last + 1);
        let mut has_unproven_password = false;
        let mut contents = Vec::new();
        for (position, member) in members.iter().enumerate() {
            let item = &items[*member];
            let (data, is_certain) = self.data(item)?;
            has_unproven_password |= !is_certain;
            contents.push(Member {
                item,
                data: Some(data),
                is_last: position == last,
            });
        }
        let is_solid = members.len() > 1;
        let archive = PlainArchive::new(self.layout.version, is_solid, contents.into_iter());
        let reader = Reader::from_stream(archive, None)
            .map_err(|error| library::to_error(self.volumes, self.control, error))?;
        Ok(Group {
            reader,
            members,
            reached: 0,
            is_broken: false,
            has_unproven_password,
        })
    }
}

/// Turns an error about the data into an error about the password if the password can be wrong.
fn explain(error: Error, version: Version, doubts_password: bool) -> Error {
    match (&error, version) {
        _ if !doubts_password => error,
        (Error::Damaged { .. }, _) => Error::WrongPassword,
        // RAR uses only the functions of RAR 5 that libarchive supports. Random data seems to
        // use other ones.
        (Error::Unsupported(_), Version::Rar5) => Error::WrongPassword,
        // libarchive does not support some functions of RAR 4. Random data seldom uses them.
        _ => error,
    }
}

impl Content<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let Some(check) = self.check.as_mut().filter(|_| !buffer.is_empty()) else {
            return Ok(0);
        };
        let limit = usize::try_from(check.rest).map_or(buffer.len(), |n| n.min(buffer.len()));
        let buffer = &mut buffer[..limit];
        let result = match &mut self.source {
            _ if buffer.is_empty() => Ok(0),
            ContentSource::Empty => Ok(0),
            ContentSource::Stored(reader) => reader
                .read(buffer)
                .map_err(|error| self.volumes.read_error(self.control, error)),
            ContentSource::Compressed(group) => group.reader.read_data(buffer).map_err(|error| {
                group.is_broken = true;
                library::to_error(self.volumes, self.control, error)
            }),
        };
        let count = result.map_err(|error| explain(error, self.version, self.doubts_password))?;
        check.update(&buffer[..count]);
        if count == 0 {
            let result = check.finish();
            self.check = None;
            self.proves_password =
                result.map_err(|error| explain(error, self.version, self.doubts_password))?;
        }
        Ok(count)
    }
}

/// Compares the content of an item with its size and its checksums. libarchive compares them only
/// for some data without a padding, and does not know the changed checksums.
struct Check {
    /// The number of bytes that are still missing.
    rest: u64,
    crc: Option<(Crc, u32)>,
    hash: Option<(Box<blake2sp::State>, [u8; 32])>,
    /// The key that changed the checksums.
    key: Option<Rc<Key>>,
    /// Whether the right checksums prove the password.
    concerns_password: bool,
}

impl Check {
    fn new(item: &Item, key: Option<Rc<Key>>) -> Self {
        Self {
            rest: item.size,
            crc: item.checksums.crc.map(|crc| (Crc::new(), crc)),
            hash: item
                .checksums
                .hash
                .map(|hash| (Box::new(blake2sp::State::new()), hash)),
            key,
            concerns_password: item.lock.is_some()
                && item.size > 0
                && (item.checksums.crc.is_some() || item.checksums.hash.is_some()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        self.rest = self.rest.saturating_sub(data.len() as u64);
        if let Some((crc, _)) = &mut self.crc {
            crc.update(data);
        }
        if let Some((hash, _)) = &mut self.hash {
            hash.update(data);
        }
    }

    /// Returns whether the content proves the password. The function fails for wrong content.
    fn finish(&self) -> Result<bool, Error> {
        if self.rest > 0 {
            return Err(Error::damaged("the data ends too early"));
        }
        let key = self.key.as_ref();
        let is_right = self.crc.as_ref().is_none_or(|(crc, expected)| {
            key.map_or(crc.sum(), |key| key.change_crc(crc.sum())) == *expected
        }) && self.hash.as_ref().is_none_or(|(hash, expected)| {
            let found = hash.finalize();
            key.map_or(*found.as_array(), |key| key.change_hash(found.as_array())) == *expected
        });
        if !is_right {
            return Err(Error::damaged("the checksum is wrong"));
        }
        Ok(self.concerns_password)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// Compares the list with the list of libarchive. Returns the first difference.
    fn difference(path: &Path) -> Option<String> {
        let control = Control::default();
        let volumes = Volumes::find(path).unwrap();
        let found = list(&volumes, None, &control).unwrap().unwrap();
        let expected = library::list(&volumes, volumes.reader(&control), None, &control).unwrap();
        if found.format != expected.format || found.records.len() != expected.records.len() {
            return Some(format!("{found:?} is not equal to {expected:?}"));
        }
        let mut records = found.records.iter().zip(&expected.records);
        let (found, expected) = records.find(|(found, expected)| found != expected)?;
        Some(format!("{found:?} is not equal to {expected:?}"))
    }

    #[test]
    fn the_list_is_equal_to_the_list_of_libarchive() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for name in [
            "rar4.rar",
            "rar4-unicode.rar",
            "rar5-hard-link.rar",
            "rar5-links.rar",
            "rar5-solid.rar",
            "volumes.part1.rar",
        ] {
            assert_eq!(difference(&folder.join(name)), None, "{name}");
        }
    }

    #[test]
    #[ignore = "needs the folder VALISE_RAR_ARCHIVES with the files of script/fetch-rar-archives"]
    fn the_lists_of_other_projects_are_equal_to_the_lists_of_libarchive() {
        let folder = PathBuf::from(std::env::var_os("VALISE_RAR_ARCHIVES").unwrap());
        let differences: Vec<(PathBuf, String)> = std::fs::read_dir(folder.join("plain"))
            .unwrap()
            .map(|file| file.unwrap().path())
            // libarchive ignores the copies in this archive.
            .filter(|path| !path.ends_with("rar5-dups.rar"))
            .filter_map(|path| difference(&path).map(|difference| (path, difference)))
            .collect();
        assert!(differences.is_empty(), "{differences:#?}");
    }
}
