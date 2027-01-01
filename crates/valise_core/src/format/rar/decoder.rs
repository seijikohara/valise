//! Describes an archive to libarchive, and returns the content.

use std::{
    cell::Cell,
    io::{self, Cursor, Read},
    rc::Rc,
};

use blake2s_simd::blake2sp;
use flate2::Crc;
use valise_libarchive::Reader;

use super::{
    Header, Item, Layout, Version,
    data::{ItemData, ItemReader, Source, Unlocked},
    keys::{BLOCK_SIZE, Key, Keys},
    rar4,
    rar5::{self, Link},
    scan::{check_password, scan},
};
use crate::{
    Control, Error,
    format::{
        Container, Data, Decoder, Flow, LONGEST_TEXT, Listing, RecordList, Request, Wanted,
        error_reason, library,
    },
    tree::RecordKind,
    volumes::{VolumeReader, Volumes},
};

/// The limits of the search for a file that proves a password: The number of files, and their
/// size in bytes. A wrong password does not lead to the decryption of a large archive.
const PROOF_FILES: usize = 16;
const PROOF_SIZE: u64 = 64 << 20;
/// The size of the buffer for the content of these files in bytes.
const PROOF_BUFFER_SIZE: usize = 64 * 1024;

/// Lists the content of an archive. Returns `None` for a file that only libarchive can read.
pub(in crate::format) fn list(
    volumes: &Volumes,
    password: Option<&str>,
    control: &Control,
) -> Result<Option<Listing>, Error> {
    let Some(mut layout) = scan(volumes, control, &Keys::new(password, control))? else {
        return Ok(None);
    };
    let (mut list, damage) = read_list(&layout, volumes, control)?;
    for (item, record) in layout.items.iter_mut().zip(&mut list.records) {
        let Some(link) = item.link() else {
            continue;
        };
        item.is_lost_link = link != Link::Other && record.kind == RecordKind::File;
        if let (Link::Copy, RecordKind::HardLink(target)) = (link, &mut record.kind) {
            record.kind = RecordKind::Copy(target.clone());
        }
    }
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
        is_first: false,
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
        record.is_encrypted = item.lock.is_some() && !item.is_empty();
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
    /// Whether the item needs no content of an earlier item. An archive can declare that the
    /// first compressed item needs some.
    is_first: bool,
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
            is_first,
            is_last,
        } = member;
        let is_independent = is_first || data.is_none();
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
            Header::Rar5(header) => header.to_bytes(item.size, length, is_independent),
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
        // The password can differ from the one that opened the list.
        let password = Password::new(layout, volumes, password, control)?;
        let mut session = Session::new(&password, reader);
        for index in 0..layout.items.len() {
            if wanted.is_empty() {
                break;
            }
            if !wanted.contains(index) || session.is_unreachable(index) {
                continue;
            }
            control.check()?;
            wanted.take(index);
            let flow = match session.open(index, wanted) {
                Ok(mut content) => each(index, &mut |buffer| content.read(buffer))?,
                Err(error) => {
                    let mut error = Some(error);
                    each(index, &mut |_| match error.take() {
                        Some(error) => Err(error),
                        None => Ok(0),
                    })?
                }
            };
            if flow == Flow::Stop {
                break;
            }
        }
        Ok(())
    }

    fn check_password(
        &self,
        volumes: &Volumes,
        password: &str,
        control: &Control,
        record: usize,
    ) -> Result<bool, Error> {
        let password = Password::new(&self.layout, volumes, Some(password), control)?;
        if password.is_certain(record)? || password.is_proven(None)? {
            Ok(true)
        } else {
            Err(Error::WrongPassword)
        }
    }
}

/// The password of an operation, and what the archive tells about it.
struct Password<'a> {
    layout: &'a Layout,
    volumes: &'a Volumes,
    control: &'a Control,
    keys: Keys<'a>,
    /// Whether the content of a file proved the password. `None` means that no search for such a
    /// file occurred.
    is_proven: Cell<Option<bool>>,
}

impl<'a> Password<'a> {
    /// Fails if the names are encrypted, and the password does not match.
    fn new(
        layout: &'a Layout,
        volumes: &'a Volumes,
        password: Option<&'a str>,
        control: &'a Control,
    ) -> Result<Self, Error> {
        let keys = Keys::new(password, control);
        if let Some(hidden) = &layout.hidden {
            check_password(volumes, control, &keys, layout.version, hidden)?;
        }
        Ok(Self {
            layout,
            volumes,
            control,
            keys,
            is_proven: Cell::new(None),
        })
    }

    /// Returns the key and the first value of CBC for an item, and whether the headers prove
    /// that the password is right.
    fn unlock(&self, item: &Item) -> Result<(Option<Unlocked>, bool), Error> {
        let Some(lock) = &item.lock else {
            return Ok((None, true));
        };
        let (key, is_certain) = self.keys.get(&lock.parameters)?;
        let iv = lock.iv.or(key.iv).unwrap_or_default();
        Ok((Some((key, iv)), is_certain || self.layout.hidden.is_some()))
    }

    /// Returns whether the headers prove the password of an item, and of all items whose content
    /// it needs.
    fn is_certain(&self, index: usize) -> Result<bool, Error> {
        let items = &self.layout.items;
        let first = match items[index].is_compressed() {
            true => self.layout.group_start(index),
            false => index,
        };
        for (number, item) in (first..).zip(&items[first..=index]) {
            self.control.check()?;
            if (number == index || item.is_compressed()) && !self.unlock(item)?.1 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Returns whether the content of a file proves the password. Reads files until the first one
    /// with the right checksum. `failed` is a file that the caller read without success.
    fn is_proven(&self, failed: Option<usize>) -> Result<bool, Error> {
        if let Some(is_proven) = self.is_proven.get() {
            return Ok(is_proven);
        }
        // An error during the search must not start another one.
        self.is_proven.set(Some(false));
        let mut buffer = vec![0; PROOF_BUFFER_SIZE];
        for index in self.candidates(failed) {
            let mut session = Session::new(self, self.volumes.reader(self.control));
            let result = session
                .open(index, &Wanted::new([]))
                .and_then(|mut content| {
                    while content.read(&mut buffer)? > 0 {
                        self.control.check()?;
                    }
                    Ok(())
                });
            match result {
                Ok(()) | Err(Error::Damaged { .. } | Error::Unsupported(_)) => {}
                // A file can have its own password.
                Err(Error::WrongPassword) => {}
                Err(error) => return Err(error),
            }
            if self.is_proven.get() == Some(true) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Returns the files that can prove the password within the limits of the search. The first
    /// ones need the least data.
    fn candidates(&self, failed: Option<usize>) -> Vec<usize> {
        let mut found = Vec::new();
        let mut group_size = 0_u64;
        for (index, item) in self.layout.items.iter().enumerate() {
            let mut size = item.size.max(item.stored_size());
            if item.is_compressed() {
                // The decompression starts with the first item of the group.
                group_size = if item.is_solid { group_size } else { 0 }.saturating_add(size);
                size = group_size;
            }
            if item.proves_password() && item.is_complete && Some(index) != failed {
                found.push((size, index));
            }
        }
        found.sort_unstable();
        // Without a failed file, the smallest file is the only way to check the password. Its
        // size is no reason to call a right password wrong.
        let mut rest = match (failed, found.first()) {
            (None, Some((smallest, _))) => PROOF_SIZE.max(*smallest),
            _ => PROOF_SIZE,
        };
        let is_in_limit = |(size, _): &(u64, usize)| {
            let free = rest.checked_sub(*size);
            rest = free.unwrap_or_default();
            free.is_some()
        };
        let found = found.into_iter().take(PROOF_FILES).take_while(is_in_limit);
        found.map(|(_, index)| index).collect()
    }

    /// Turns an error about the data of an item into an error about the password if the password
    /// can be wrong. A wrong password results in invalid data.
    fn explain(&self, error: Error, index: usize, is_certain: bool) -> Error {
        let reason = match (&error, self.layout.version) {
            _ if is_certain => return error,
            (Error::Damaged { reason, .. }, _) => reason.trim_end_matches('.'),
            // RAR uses only the functions of RAR 5 that libarchive supports. Random data seems
            // to use other ones.
            (Error::Unsupported(_), Version::Rar5) => "the compressed data is invalid",
            // libarchive does not support some functions of RAR 4. Random data seldom uses them.
            _ => return error,
        };
        match self.is_proven(Some(index)) {
            // Each file can have its own password, and nothing proves the one of this file.
            Ok(true) => Error::damaged(format!("{reason}, or the file has another password")),
            Ok(false) => Error::WrongPassword,
            Err(error) => error,
        }
    }
}

/// Reads the content of several items.
struct Session<'s, 'a> {
    password: &'s Password<'a>,
    source: Source,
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
    /// Whether the headers prove the passwords of all members.
    is_certain: bool,
}

impl Group<'_> {
    /// Returns whether libarchive reaches an item later.
    fn follows(&self, index: usize) -> bool {
        self.members[self.reached..].binary_search(&index).is_ok()
    }
}

/// The content of an item.
struct Content<'s, 'a> {
    index: usize,
    source: ContentSource<'s, 'a>,
    password: &'s Password<'a>,
    /// Whether the headers prove the password.
    is_certain: bool,
    /// The comparison with the size and the checksums. It is `None` after the end.
    check: Option<Check>,
}

enum ContentSource<'s, 'a> {
    Empty,
    Stored(Box<ItemReader<'a>>),
    Compressed(&'s mut Group<'a>),
}

impl<'p, 'a> Session<'p, 'a> {
    fn new(password: &'p Password<'a>, reader: VolumeReader) -> Self {
        Self {
            password,
            source: Source::new(reader),
            group: None,
        }
    }

    /// Returns whether an error in an earlier item prevents that libarchive reaches an item.
    fn is_unreachable(&self, index: usize) -> bool {
        self.group
            .as_ref()
            .is_some_and(|group| group.is_broken && group.follows(index))
    }

    /// Starts to read an item. `wanted` contains the items that the caller needs later.
    fn open(&mut self, index: usize, wanted: &Wanted) -> Result<Content<'_, 'a>, Error> {
        let password = self.password;
        let item = &password.layout.items[index];
        if item.is_lost_link {
            return Err(Error::damaged("the target of the link is invalid"));
        }
        if !item.is_complete {
            return Err(Error::damaged("the archive does not contain all data"));
        }
        // The target of a link in RAR 5 is a part of the header.
        let has_check = item.link().is_none();
        if item.is_empty() {
            return Ok(Content {
                index,
                source: ContentSource::Empty,
                password,
                is_certain: true,
                check: has_check.then(|| Check::new(item, None)),
            });
        }
        if item.lock.is_some() && !item.stored_size().is_multiple_of(BLOCK_SIZE as u64) {
            return Err(Error::damaged("the size of the encrypted data is invalid"));
        }
        let key = match &item.checksums.key {
            Some(parameters) => Some(password.keys.get(parameters)?.0),
            None => None,
        };
        let (source, is_certain) = if item.is_stored {
            let (data, is_certain) = self.data(item)?;
            (
                ContentSource::Stored(Box::new(data.into_reader())),
                is_certain,
            )
        } else {
            let group = self.advance(index, wanted)?;
            let is_certain = group.is_certain;
            (ContentSource::Compressed(group), is_certain)
        };
        Ok(Content {
            index,
            source,
            password,
            is_certain,
            check: has_check.then(|| Check::new(item, key)),
        })
    }

    /// Returns the data of an item, and whether the headers prove its password.
    fn data(&self, item: &'a Item) -> Result<(ItemData<'a>, bool), Error> {
        let (lock, is_certain) = self.password.unlock(item)?;
        let data = ItemData::new(self.source.clone(), &item.data, lock);
        Ok((data, is_certain))
    }

    /// Moves libarchive to a compressed item.
    fn advance(&mut self, index: usize, wanted: &Wanted) -> Result<&mut Group<'a>, Error> {
        let password = self.password;
        let group = match self.group.take().filter(|group| group.follows(index)) {
            Some(group) => group,
            None => self.open_group(index, wanted)?,
        };
        let group = self.group.insert(group);
        while let Some(&member) = group.members.get(group.reached) {
            group.reached += 1;
            let error = match group.reader.next_header() {
                Ok(Some(_)) if member == index => break,
                Ok(Some(_)) => continue,
                Ok(None) => Error::damaged("the data ends too early"),
                Err(error) => library::to_error(password.volumes, password.control, error),
            };
            group.is_broken = true;
            return Err(password.explain(error, index, group.is_certain));
        }
        Ok(group)
    }

    /// Starts a group with an item, and with all items that depend on the same content.
    fn open_group(&self, index: usize, wanted: &Wanted) -> Result<Group<'a>, Error> {
        let layout = self.password.layout;
        let items = &layout.items;
        let first = layout.group_start(index);
        let mut members: Vec<usize> = (first..items.len())
            .filter(|member| items[*member].is_compressed())
            .take_while(|member| *member <= index || items[*member].is_solid)
            .collect();
        let last = members
            .iter()
            .rposition(|member| *member == index || wanted.contains(*member))
            .unwrap_or_default();
        members.truncate(last + 1);
        let mut are_certain = true;
        let mut contents = Vec::new();
        for (position, member) in members.iter().enumerate() {
            let item = &items[*member];
            let (data, is_certain) = self.data(item)?;
            are_certain &= is_certain;
            contents.push(Member {
                item,
                data: Some(data),
                is_first: position == 0,
                is_last: position == last,
            });
        }
        let is_solid = members.len() > 1;
        let archive = PlainArchive::new(layout.version, is_solid, contents.into_iter());
        let reader = Reader::from_stream(archive, None).map_err(|error| {
            library::to_error(self.password.volumes, self.password.control, error)
        })?;
        Ok(Group {
            reader,
            members,
            reached: 0,
            is_broken: false,
            is_certain: are_certain,
        })
    }
}

impl Content<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let Some(check) = self.check.as_mut().filter(|_| !buffer.is_empty()) else {
            return Ok(0);
        };
        let password = self.password;
        let limit = usize::try_from(check.rest).map_or(buffer.len(), |n| n.min(buffer.len()));
        let buffer = &mut buffer[..limit];
        let result = match &mut self.source {
            _ if buffer.is_empty() => Ok(0),
            ContentSource::Empty => Ok(0),
            ContentSource::Stored(reader) => reader
                .read(buffer)
                .map_err(|error| password.volumes.read_error(password.control, error)),
            ContentSource::Compressed(group) => group.reader.read_data(buffer).map_err(|error| {
                group.is_broken = true;
                library::to_error(password.volumes, password.control, error)
            }),
        };
        let explain = |error| password.explain(error, self.index, self.is_certain);
        let count = result.map_err(explain)?;
        check.update(&buffer[..count]);
        if count == 0 {
            let result = check.finish();
            self.check = None;
            result.map_err(explain)?;
            if password.layout.items[self.index].proves_password() {
                password.is_proven.set(Some(true));
            }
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
}

impl Check {
    /// Prepares the comparison. Without the key, changed checksums tell nothing.
    fn new(item: &Item, key: Option<Rc<Key>>) -> Self {
        let has_key = key.is_some() || item.checksums.key.is_none();
        let crc = item.checksums.crc.filter(|_| has_key);
        let hash = item.checksums.hash.filter(|_| has_key);
        Self {
            rest: item.size,
            crc: crc.map(|crc| (Crc::new(), crc)),
            hash: hash.map(|hash| (Box::new(blake2sp::State::new()), hash)),
            key,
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

    /// Fails for wrong content.
    fn finish(&self) -> Result<(), Error> {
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
        Ok(())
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
