//! The decoders for the archive formats.
//!
//! - The crate `zip` reads ZIP archives. It can start at any item, and supports
//!   more compression methods than libarchive.
//! - The crate `sevenz-rust2` reads 7z archives. libarchive does not support their
//!   encryption.
//! - libarchive reads all other formats. The module `rar` decrypts RAR archives for
//!   libarchive.

pub(crate) mod library;
mod rar;
pub(crate) mod seven_zip;
pub(crate) mod tar;
pub(crate) mod zip;
mod zip_volumes;

use std::{
    fmt::Debug,
    io::{self, Read, Seek},
    sync::Arc,
};

use jiff::Timestamp;

use crate::{
    Control, CreateFormat, Error,
    safety::LONGEST_PATH,
    tree::{MAXIMUM_ENTRIES, RawName, Record, RecordKind},
    volumes::{VolumeReader, Volumes},
};

/// The number of 100-nanosecond intervals from 1601 to 1970. Windows counts the
/// time from 1601.
const WINDOWS_EPOCH: i128 = 116_444_736_000_000_000;

/// The longest name or target of a link that a list keeps, in bytes. The rest has no
/// use, because macOS cannot store such a name. The decoding and the change to NFC
/// shorten a text at most to a sixth, so the kept part is still too long for macOS.
const LONGEST_TEXT: usize = 8 * LONGEST_PATH;
/// The largest size of all names and targets together, in bytes. It limits the memory
/// for a malicious archive.
pub(crate) const MAXIMUM_TEXT: usize = 250_000_000;

/// The type bits of a Unix mode.
const TYPE_MASK: u32 = 0o170_000;
pub(crate) const TYPE_FILE: u32 = 0o100_000;
pub(crate) const TYPE_FOLDER: u32 = 0o040_000;
pub(crate) const TYPE_SYMLINK: u32 = 0o120_000;

/// The result of a function that received the data of a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    /// Continue with the next record.
    Next,
    /// The data has an error. Continue with the next record that is readable.
    Broken,
    /// Do not read more records.
    Stop,
}

/// Reads the data of a record. Returns 0 at the end.
pub(crate) type Data<'a> = dyn FnMut(&mut [u8]) -> Result<usize, Error> + 'a;

/// The records that a function needs.
#[derive(Debug)]
pub(crate) struct Wanted {
    records: Vec<bool>,
    /// The number of wanted records that are not found yet.
    rest: usize,
}

impl Wanted {
    pub fn new(records: impl IntoIterator<Item = usize>) -> Self {
        let mut wanted = Self {
            records: Vec::new(),
            rest: 0,
        };
        for index in records {
            if index >= wanted.records.len() {
                wanted.records.resize(index + 1, false);
            }
            if !std::mem::replace(&mut wanted.records[index], true) {
                wanted.rest += 1;
            }
        }
        wanted
    }

    pub fn is_empty(&self) -> bool {
        self.rest == 0
    }

    pub fn contains(&self, index: usize) -> bool {
        self.records.get(index).copied().unwrap_or(false)
    }

    /// Returns the wanted records that are not found yet.
    pub fn iter(&self) -> impl Iterator<Item = usize> {
        self.records
            .iter()
            .enumerate()
            .filter_map(|(index, is_wanted)| is_wanted.then_some(index))
    }

    /// Returns whether the caller wants the record, and forgets it.
    fn take(&mut self, index: usize) -> bool {
        let is_wanted = self.contains(index);
        if is_wanted {
            self.records[index] = false;
            self.rest -= 1;
        }
        is_wanted
    }
}

/// The parameters for [`Decoder::visit`].
#[derive(Debug)]
pub(crate) struct Request<'a> {
    pub volumes: &'a Volumes,
    pub reader: VolumeReader,
    pub password: Option<&'a str>,
    pub control: &'a Control,
    /// Whether to check the end of a compressed archive after the last record. Only
    /// the end contains the checksum.
    pub checks_end: bool,
}

/// Reads the data of an archive.
pub(crate) trait Decoder: Debug + Send + Sync {
    /// Returns whether a password can decrypt all records.
    fn supports_encryption(&self) -> bool;

    /// Calls `each` with the data of the wanted records in the order of the
    /// archive. The function removes the records from `wanted`, so the rest are
    /// the records that it could not reach.
    fn visit(
        &self,
        request: Request<'_>,
        wanted: &mut Wanted,
        each: &mut dyn FnMut(usize, &mut Data<'_>) -> Result<Flow, Error>,
    ) -> Result<(), Error>;

    /// Checks the password of a record, or of any record without a number. A caller that reads
    /// only the start of a record does not reach the checksum, which can be the only proof.
    ///
    /// Returns `false` if the decoder cannot tell. The start of the data then tells whether the
    /// password is right.
    fn check_password(
        &self,
        _volumes: &Volumes,
        _password: &str,
        _control: &Control,
        _record: Option<usize>,
    ) -> Result<bool, Error> {
        Ok(false)
    }
}

/// The content of an archive without its data.
#[derive(Debug)]
pub(crate) struct Listing {
    pub records: Vec<Record>,
    /// The name of the format.
    pub format: String,
    /// The reason why the list is incomplete.
    pub damage: Option<String>,
    pub container: Container,
    pub decoder: Box<dyn Decoder>,
}

/// The structure of the file. It tells how to write a changed copy of the archive.
#[derive(Clone, Debug)]
pub(crate) enum Container {
    Zip {
        /// The number of items whose path a later item also has. The crate `zip` returns
        /// only the latest item with a path.
        earlier_items: usize,
    },
    SevenZip {
        archive: Arc<sevenz_rust2::Archive>,
        /// Whether the list of the content is encrypted.
        hides_names: bool,
    },
    Tar {
        /// The format with the same compression. `None` means no compression.
        format: Option<CreateFormat>,
        /// The position of each record in the decompressed archive, and the position of the
        /// end marker.
        positions: Arc<[u64]>,
    },
    /// A tar archive with a compression that Valise cannot write.
    OtherTar,
    /// A format that Valise can only read.
    ReadOnly,
}

/// Collects the records of a list, and limits their memory.
struct RecordList {
    records: Vec<Record>,
    /// The number of bytes that are still free for names and targets.
    free_text: usize,
}

impl RecordList {
    fn new() -> Self {
        Self {
            records: Vec::new(),
            free_text: MAXIMUM_TEXT,
        }
    }

    fn push(&mut self, mut record: Record) -> Result<(), Error> {
        if self.records.len() >= MAXIMUM_ENTRIES {
            return Err(Error::TooManyItems);
        }
        let target = match &mut record.kind {
            RecordKind::Symlink(target) => target.as_mut(),
            RecordKind::HardLink(target) | RecordKind::Copy(target) => Some(target),
            RecordKind::File | RecordKind::Folder | RecordKind::Special => None,
        };
        for text in std::iter::once(&mut record.name).chain(target) {
            shorten(text);
            self.free_text = self
                .free_text
                .checked_sub(text.len())
                .ok_or(Error::TooMuchText)?;
        }
        self.records.push(record);
        Ok(())
    }
}

/// Removes the part of a text after [`LONGEST_TEXT`].
fn shorten(text: &mut RawName) {
    match text {
        RawName::Unicode(text) if text.len() > LONGEST_TEXT => {
            text.truncate(text.floor_char_boundary(LONGEST_TEXT));
            text.shrink_to_fit();
        }
        RawName::Bytes(text) if text.len() > LONGEST_TEXT => {
            text.truncate(LONGEST_TEXT);
            text.shrink_to_fit();
        }
        _ => {}
    }
}

/// Lists the content of an archive.
pub(crate) fn list(
    volumes: &Volumes,
    mut reader: VolumeReader,
    password: Option<&str>,
    control: &Control,
) -> Result<Listing, Error> {
    let mut magic = [0; 6];
    let count = read_fully(&mut reader, &mut magic)
        .and_then(|count| reader.rewind().map(|()| count))
        .map_err(|error| volumes.read_error(control, error))?;
    let magic = &magic[..count];
    if volumes.is_split_zip || matches!(magic, [b'P', b'K', 3 | 5 | 7, 4 | 6 | 8, ..]) {
        let error = match zip::list(volumes, reader, control) {
            Err(error @ Error::Damaged { .. }) => error,
            result => return result,
        };
        // libarchive can read the start of an incomplete file.
        return library::list(volumes, volumes.reader(control), password, control)
            .ok()
            .filter(|listing| !listing.records.is_empty())
            .map(|listing| Listing {
                damage: Some(error_reason(&error)),
                ..listing
            })
            .ok_or(error);
    }
    if magic == b"7z\xbc\xaf\x27\x1c" {
        return seven_zip::list(volumes, reader, password, control);
    }
    if let Some(listing) = rar::list(volumes, password, control)? {
        return Ok(listing);
    }
    let listing = library::list(volumes, reader, password, control)?;
    // The module `rar` ignores an archive with a damaged header before the encrypted files.
    // libarchive would return random data for these files.
    if listing.format == library::RAR && listing.records.iter().any(|record| record.is_encrypted) {
        return Err(Error::unsupported_encryption());
    }
    Ok(listing)
}

/// Returns the explanation without the advice for the user.
pub(crate) fn error_reason(error: &Error) -> String {
    match error {
        Error::Damaged { reason, .. } => reason.clone(),
        error => error.to_string(),
    }
}

/// Reads until the buffer is full or the data ends.
pub(crate) fn read_fully(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut count = 0;
    while count < buffer.len() {
        match reader.read(&mut buffer[count..]) {
            Ok(0) => break,
            Ok(read) => count += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(count)
}

/// Converts the time of Windows.
fn windows_time(time: u64) -> Option<Timestamp> {
    let nanoseconds = (i128::from(time) - WINDOWS_EPOCH) * 100;
    Timestamp::from_nanosecond(nanoseconds).ok()
}

/// Converts a time to the time of Windows.
pub(crate) fn to_windows_time(time: Timestamp) -> u64 {
    let intervals = time.as_nanosecond() / 100 + WINDOWS_EPOCH;
    u64::try_from(intervals).unwrap_or_default()
}

/// Returns the permissions of a Unix mode without the special bits.
pub(crate) fn permissions(mode: u32) -> u16 {
    u16::try_from(mode & 0o777).expect("nine bits fit")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: RawName, kind: RecordKind) -> Record {
        Record {
            name,
            kind,
            size: None,
            compressed_size: None,
            modified: None,
            mode: None,
            is_encrypted: false,
            is_from_windows: false,
            is_apple_double: None,
        }
    }

    #[test]
    fn a_list_limits_the_size_of_its_names() {
        let name = || RawName::Bytes(b"abc".to_vec());
        let mut list = RecordList {
            free_text: 10,
            ..RecordList::new()
        };
        list.push(record(name(), RecordKind::File)).unwrap();
        let link = RecordKind::Symlink(Some(RawName::Unicode("abcd".to_owned())));
        list.push(record(name(), link)).unwrap();
        list.push(record(RawName::Bytes(Vec::new()), RecordKind::File))
            .unwrap();
        let error = list.push(record(name(), RecordKind::File)).unwrap_err();
        assert!(matches!(error, Error::TooMuchText));
        assert_eq!(list.records.len(), 3);
    }

    #[test]
    fn a_list_shortens_names_that_macos_cannot_store() {
        let mut list = RecordList::new();
        let long = "あ".repeat(LONGEST_TEXT);
        let names = [
            RawName::Unicode(long.clone()),
            RawName::Bytes(long.clone().into_bytes()),
        ];
        for name in names {
            let link = RecordKind::HardLink(name.clone());
            list.push(record(name, link)).unwrap();
        }
        for record in &list.records {
            let RecordKind::HardLink(target) = &record.kind else {
                unreachable!("all records are links");
            };
            for text in [&record.name, target] {
                assert!((LONGEST_TEXT - 2..=LONGEST_TEXT).contains(&text.len()));
            }
        }
    }
}
