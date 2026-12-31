//! Reads ZIP archives.

use std::{
    io::{BufReader, Read, Seek, SeekFrom},
    sync::Arc,
};

use jiff::{Timestamp, civil, tz::TimeZone};
use valise_libarchive::Seekable;
use zip::{
    ZipArchive,
    read::{ZipArchiveMetadata, ZipReadOptions},
    result::ZipError,
};

use super::{
    Container, Data, Decoder, Flow, LONGEST_TEXT, Listing, RecordList, Request, TYPE_FILE,
    TYPE_FOLDER, TYPE_MASK, TYPE_SYMLINK, Wanted, permissions, windows_time,
    zip_volumes::{FLAG_UNICODE, JoinedDirectory, read_u16, read_u32, read_u64},
};
use crate::{
    Control, Error,
    mac_metadata::{Start, has_metadata_name},
    tree::{RawName, Record, RecordKind},
    volumes::{VolumeReader, Volumes},
};

pub(crate) use super::zip_volumes::extra_fields;

/// The size of the buffer between the file and the decoder.
const BUFFER_SIZE: usize = 128 * 1024;
/// The size of the buffer for the first bytes of many files.
const START_BUFFER_SIZE: usize = 4096;
/// The first bytes of a record in the central directory.
const RECORD_START: &[u8] = b"PK\x01\x02";
/// The length of a record without its texts.
const RECORD_LENGTH: usize = 46;

/// The bits of the general purpose flags.
const FLAG_ENCRYPTED: u16 = 1;
const FLAG_STRONG_ENCRYPTION: u16 = 1 << 6;
/// The systems that store a Unix mode: Unix and macOS.
const UNIX_SYSTEMS: [u8; 2] = [3, 19];
/// The systems with "\" as the separator: MS-DOS, NTFS, and VFAT.
const WINDOWS_SYSTEMS: [u8; 3] = [0, 10, 14];
/// The bit for a folder in the attributes of MS-DOS.
const ATTRIBUTE_FOLDER: u32 = 0x10;
/// The method number that replaces the real one in an entry with AES.
const METHOD_AES: u16 = 99;

/// The types of the extra fields.
const FIELD_NTFS: u16 = 0x000a;
const FIELD_TIME: u16 = 0x5455;
const FIELD_UNICODE_PATH: u16 = 0x7075;

pub(crate) type ZipReader = BufReader<Box<dyn Seekable>>;

#[derive(Debug)]
struct ZipDecoder {
    metadata: Arc<ZipArchiveMetadata>,
    /// The rewritten directory of a split archive.
    joined: Option<JoinedDirectory>,
    /// Whether each record has the old encryption. It cannot detect every wrong
    /// password, so invalid data is a sign for one.
    has_weak_encryption: Vec<bool>,
    /// Whether a record has the encryption of PKZIP with certificates. No free
    /// program supports it.
    has_strong_encryption: bool,
}

fn open(reader: VolumeReader, joined: Option<&JoinedDirectory>) -> ZipReader {
    let reader: Box<dyn Seekable> = match joined {
        Some(joined) => Box::new(joined.attach(reader)),
        None => Box::new(reader),
    };
    BufReader::with_capacity(BUFFER_SIZE, reader)
}

pub(super) fn list(
    volumes: &Volumes,
    mut reader: VolumeReader,
    control: &Control,
) -> Result<Listing, Error> {
    let read_error = |error| volumes.read_error(control, error);
    let joined = volumes
        .is_split_zip
        .then(|| JoinedDirectory::read(&mut reader, &volumes.starts()))
        .transpose()
        .map_err(read_error)?;
    let to_error = |error| to_error(volumes, control, error);
    let mut archive = ZipArchive::new(open(reader, joined.as_ref())).map_err(to_error)?;
    let metadata = archive.metadata();
    let directory_start = archive.central_directory_start();

    let mut reader = open(volumes.reader(control), joined.as_ref());
    reader
        .seek(SeekFrom::Start(directory_start))
        .map_err(read_error)?;
    let mut directory = Vec::new();
    reader.read_to_end(&mut directory).map_err(read_error)?;

    let mut starts = BufReader::with_capacity(START_BUFFER_SIZE, reader.into_inner());
    let mut list = RecordList::new();
    let mut has_weak_encryption = Vec::with_capacity(metadata.len());
    let mut has_strong_encryption = false;
    for index in 0..metadata.len() {
        control.check()?;
        let entry = metadata.entry(index).map_err(to_error)?;
        // The crate does not return the extra fields without a read of the entry.
        let raw = usize::try_from(entry.central_header_start() - directory_start)
            .ok()
            .and_then(|offset| RawRecord::read(&directory, offset))
            .ok_or_else(|| Error::damaged("the list of the content is invalid"))?;
        let mut record = raw.to_record();
        record.size = Some(entry.size());
        record.compressed_size = Some(entry.compressed_size());
        if matches!(record.kind, RecordKind::Symlink(_)) && !record.is_encrypted {
            let mut target = Vec::new();
            let result = archive
                .by_index(index)
                .and_then(|file| Ok(file.take(LONGEST_TEXT as u64).read_to_end(&mut target)?));
            if result.is_ok() {
                record.kind = RecordKind::Symlink(Some(raw.text(target)));
            }
        }
        if record.kind == RecordKind::File
            && !record.is_encrypted
            && has_metadata_name(&record.name)
        {
            // An unreadable file stays unknown.
            let file = entry.with_reader(&mut starts, ZipReadOptions::new());
            let start = file.map_err(to_error).and_then(|mut file| {
                Start::read(&mut |buffer| file.read(buffer).map_err(read_error))
            });
            record.is_apple_double = start.ok().map(|start| start.is_apple_double());
        }
        has_weak_encryption.push(record.is_encrypted && raw.method != METHOD_AES);
        has_strong_encryption |= raw.flags & FLAG_STRONG_ENCRYPTION != 0;
        list.push(record)?;
    }
    Ok(Listing {
        records: list.records,
        format: "ZIP".to_owned(),
        damage: None,
        container: Container::Zip {
            earlier_items: count_records(&directory).saturating_sub(metadata.len()),
        },
        decoder: Box::new(ZipDecoder {
            metadata,
            joined,
            has_weak_encryption,
            has_strong_encryption,
        }),
    })
}

/// Returns the number of records at the start of a central directory.
fn count_records(directory: &[u8]) -> usize {
    let mut rest = directory;
    let mut count = 0;
    while rest.starts_with(RECORD_START) {
        let texts = [28, 30, 32].map(|position| read_u16(rest, position).map(usize::from));
        let length = texts.into_iter().flatten().sum::<usize>() + RECORD_LENGTH;
        let Some(next) = rest.get(length..) else {
            break;
        };
        rest = next;
        count += 1;
    }
    count
}

/// Opens an archive in one file for a copy of its compressed data.
pub(crate) fn open_raw(
    volumes: &Volumes,
    control: &Control,
) -> Result<ZipArchive<ZipReader>, Error> {
    ZipArchive::new(open(volumes.reader(control), None))
        .map_err(|error| to_error(volumes, control, error))
}

/// Opens an archive in one file as if it contained only the given entries, and as if they had
/// the given names. A copy then keeps all other bytes of an entry. The crate `zip` changes the
/// encoding of the comment if it gives a new name to an entry itself.
pub(crate) fn open_renamed(
    volumes: &Volumes,
    entries: &[(usize, String)],
    control: &Control,
) -> Result<ZipArchive<ZipReader>, Error> {
    let to_error = |error| to_error(volumes, control, error);
    let read_error = |error| volumes.read_error(control, error);
    let source = open_raw(volumes, control)?;
    let metadata = source.metadata();
    let start = source.central_directory_start();
    let mut reader = open(volumes.reader(control), None);
    reader.seek(SeekFrom::Start(start)).map_err(read_error)?;
    let mut old = Vec::new();
    reader.read_to_end(&mut old).map_err(read_error)?;
    let mut records = Vec::with_capacity(entries.len());
    let invalid = || Error::damaged("the list of the content is invalid");
    for (index, name) in entries {
        let entry = metadata.entry(*index).map_err(to_error)?;
        let record = usize::try_from(entry.central_header_start() - start).ok();
        let record = record.and_then(|offset| old.get(offset..));
        records.push((record.ok_or_else(invalid)?, name.as_str()));
    }
    let directory =
        JoinedDirectory::renamed(&records, start, source.offset()).ok_or_else(invalid)?;
    ZipArchive::new(open(volumes.reader(control), Some(&directory))).map_err(to_error)
}

impl Decoder for ZipDecoder {
    fn supports_encryption(&self) -> bool {
        !self.has_strong_encryption
    }

    fn visit(
        &self,
        request: Request<'_>,
        wanted: &mut Wanted,
        each: &mut dyn FnMut(usize, &mut Data<'_>) -> Result<Flow, Error>,
    ) -> Result<(), Error> {
        let Request {
            volumes, control, ..
        } = request;
        let mut reader = open(request.reader, self.joined.as_ref());
        let indices: Vec<usize> = wanted.iter().collect();
        for index in indices {
            wanted.take(index);
            let options = ZipReadOptions::new().password(request.password.map(str::as_bytes));
            let file = self
                .metadata
                .entry(index)
                .and_then(|entry| entry.with_reader(&mut reader, options));
            let flow = match file {
                Ok(mut file) => each(index, &mut |buffer| {
                    file.read(buffer).map_err(|error| {
                        if let Some(error) = unsupported_method(&error) {
                            return error;
                        }
                        let is_invalid = error.raw_os_error().is_none() && !control.is_canceled();
                        if is_invalid && self.has_weak_encryption[index] {
                            Error::WrongPassword
                        } else {
                            volumes.read_error(control, error)
                        }
                    })
                })?,
                Err(error) => {
                    let mut error = Some(to_error(volumes, control, error));
                    // The function reads once, and gets the reason.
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
}

pub(crate) fn to_error(volumes: &Volumes, control: &Control, error: ZipError) -> Error {
    match error {
        ZipError::Io(error) => volumes.read_error(control, error),
        ZipError::InvalidPassword => Error::WrongPassword,
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => Error::PasswordRequired,
        ZipError::UnsupportedArchive(reason) => {
            Error::Unsupported(format!("Valise cannot read this ZIP archive: {reason}"))
        }
        ZipError::CompressionMethodNotSupported(method) => unsupported(method),
        ZipError::InvalidArchive(reason) => Error::damaged(reason),
        error => Error::damaged(error.to_string()),
    }
}

/// Returns the error of a decoder for a method that the crate `zip` does not support. The
/// decoder reports it at the first read.
fn unsupported_method(error: &std::io::Error) -> Option<Error> {
    match error.get_ref()?.downcast_ref()? {
        ZipError::CompressionMethodNotSupported(method) => Some(unsupported(*method)),
        _ => None,
    }
}

fn unsupported(method: u16) -> Error {
    Error::Unsupported(format!(
        "Valise does not support the compression method {method} of this ZIP archive"
    ))
}

/// A record of the central directory.
struct RawRecord<'a> {
    system: u8,
    flags: u16,
    method: u16,
    time: u16,
    date: u16,
    attributes: u32,
    name: &'a [u8],
    extra: &'a [u8],
}

impl<'a> RawRecord<'a> {
    fn read(directory: &'a [u8], offset: usize) -> Option<Self> {
        let data = directory.get(offset..)?;
        let name_length = usize::from(read_u16(data, 28)?);
        let extra_start = RECORD_LENGTH + name_length;
        let extra_length = usize::from(read_u16(data, 30)?);
        Some(Self {
            system: *data.get(5)?,
            flags: read_u16(data, 8)?,
            method: read_u16(data, 10)?,
            time: read_u16(data, 12)?,
            date: read_u16(data, 14)?,
            attributes: read_u32(data, 38)?,
            name: data.get(RECORD_LENGTH..extra_start)?,
            extra: data.get(extra_start..extra_start + extra_length)?,
        })
    }

    fn field(&self, kind: u16) -> Option<&'a [u8]> {
        extra_fields(self.extra).find_map(|(other, content)| (other == kind).then_some(content))
    }

    /// Returns a record without the sizes and without the target of a link.
    fn to_record(&self) -> Record {
        let mode = (UNIX_SYSTEMS.contains(&self.system))
            .then_some(self.attributes >> 16)
            .filter(|mode| *mode != 0);
        let is_folder = self.attributes & ATTRIBUTE_FOLDER != 0 || self.name.ends_with(b"/");
        let kind = match mode.map(|mode| mode & TYPE_MASK) {
            _ if is_folder => RecordKind::Folder,
            None | Some(0 | TYPE_FILE) => RecordKind::File,
            Some(TYPE_FOLDER) => RecordKind::Folder,
            Some(TYPE_SYMLINK) => RecordKind::Symlink(None),
            Some(_) => RecordKind::Special,
        };
        Record {
            name: self
                .unicode_path()
                .unwrap_or_else(|| self.text(self.name.to_vec())),
            kind,
            size: None,
            compressed_size: None,
            modified: self.modified(),
            mode: mode.map(permissions),
            is_encrypted: self.flags & FLAG_ENCRYPTED != 0,
            is_from_windows: WINDOWS_SYSTEMS.contains(&self.system),
            is_apple_double: None,
        }
    }

    /// Returns a text in the encoding that the record declares.
    fn text(&self, text: Vec<u8>) -> RawName {
        if self.flags & FLAG_UNICODE == 0 {
            return RawName::Bytes(text);
        }
        String::from_utf8(text)
            .map_or_else(|error| RawName::Bytes(error.into_bytes()), RawName::Unicode)
    }

    /// Reads the field with a Unicode copy of the name. The field is only valid for
    /// the name that it was made for.
    fn unicode_path(&self) -> Option<RawName> {
        let field = self.field(FIELD_UNICODE_PATH)?;
        let is_current = field.first() == Some(&1) && read_u32(field, 1)? == crc32(self.name);
        let name = String::from_utf8(field.get(5..)?.to_vec()).ok()?;
        (is_current && !name.is_empty()).then_some(RawName::Unicode(name))
    }

    /// Returns the most exact time of the record.
    fn modified(&self) -> Option<Timestamp> {
        let unix = || {
            let field = self.field(FIELD_TIME)?;
            let has_time = field.first()? & 1 != 0;
            let seconds = read_u32(field, 1)?.cast_signed();
            has_time.then(|| Timestamp::from_second(seconds.into()).ok())?
        };
        let windows = || {
            let field = self.field(FIELD_NTFS)?;
            // The field starts with four unused bytes. The attribute 1 has the times.
            let (_, times) = extra_fields(field.get(4..)?).find(|(kind, _)| *kind == 1)?;
            windows_time(read_u64(times, 0)?)
        };
        unix()
            .or_else(windows)
            .or_else(|| dos_time(self.date, self.time))
    }
}

/// Converts the time of MS-DOS, which has no time zone. The sender probably lives
/// in the same zone as the user.
fn dos_time(date: u16, time: u16) -> Option<Timestamp> {
    let bits = |value: u16, shift: u32, count: u32| {
        i8::try_from((value >> shift) & ((1 << count) - 1)).expect("at most six bits")
    };
    let year = 1980 + i16::try_from(date >> 9).expect("seven bits");
    let time = civil::DateTime::new(
        year,
        bits(date, 5, 4),
        bits(date, 0, 5),
        bits(time, 11, 5),
        bits(time, 5, 6),
        // The unit is two seconds.
        (bits(time, 0, 5) * 2).min(59),
        0,
    );
    TimeZone::system().to_timestamp(time.ok()?).ok()
}

/// Returns the checksum that ZIP uses.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw<'a>(name: &'a [u8], extra: &'a [u8]) -> RawRecord<'a> {
        RawRecord {
            system: 0,
            flags: 0,
            method: 0,
            time: 0,
            date: 0,
            attributes: 0,
            name,
            extra,
        }
    }

    #[test]
    fn calculates_the_checksum() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn prefers_the_unicode_field() {
        let mut extra = vec![0x75, 0x70, 8, 0, 1];
        extra.extend_from_slice(&crc32(b"\x8e\x91").to_le_bytes());
        extra.extend_from_slice("資".as_bytes());
        let name = |name| raw(name, &extra).to_record().name;
        assert_eq!(name(b"\x8e\x91"), RawName::Unicode("資".to_owned()));
        // Another program renamed the entry, and did not know the field.
        assert_eq!(name(b"new"), RawName::Bytes(b"new".to_vec()));
    }

    #[test]
    fn the_flag_declares_unicode() {
        let record = |name| RawRecord {
            flags: FLAG_UNICODE,
            ..raw(name, &[])
        };
        let name = record("資".as_bytes()).to_record().name;
        assert_eq!(name, RawName::Unicode("資".to_owned()));
        // Some programs set the flag for other encodings.
        let name = record(b"\x8e\x91").to_record().name;
        assert_eq!(name, RawName::Bytes(b"\x8e\x91".to_vec()));
    }

    #[test]
    fn reads_the_times() {
        let time = |extra: &[u8]| raw(b"a", extra).modified();
        let mut unix = vec![0x55, 0x54, 5, 0, 1];
        unix.extend_from_slice(&1_700_000_000_u32.to_le_bytes());
        let expected = Timestamp::from_second(1_700_000_000).unwrap();
        assert_eq!(time(&unix), Some(expected));

        let mut windows = vec![0x0a, 0, 32, 0, 0, 0, 0, 0, 1, 0, 24, 0];
        windows.extend_from_slice(&133_444_736_000_000_000_u64.to_le_bytes());
        windows.extend_from_slice(&[0; 16]);
        assert_eq!(time(&windows), Some(expected));

        // The month 0 does not exist.
        assert_eq!(time(&[]), None);
        let noon = dos_time((44 << 9) | (5 << 5) | 6, (12 << 11) | (30 << 5) | 5).unwrap();
        let noon = TimeZone::system().to_datetime(noon);
        assert_eq!(noon, civil::date(2024, 5, 6).at(12, 30, 10, 0));
    }

    #[test]
    fn only_unix_has_a_mode() {
        let record = |system, attributes| {
            RawRecord {
                system,
                attributes,
                ..raw(b"a", &[])
            }
            .to_record()
        };
        assert_eq!(record(3, 0o100_755 << 16).mode, Some(0o755));
        assert_eq!(record(3, 0o104_755 << 16).mode, Some(0o755));
        assert_eq!(record(0, 0o100_755 << 16).mode, None);
        assert_eq!(record(0, ATTRIBUTE_FOLDER).kind, RecordKind::Folder);
        assert_eq!(record(3, 0o120_777 << 16).kind, RecordKind::Symlink(None));
        assert_eq!(record(3, 0o010_644 << 16).kind, RecordKind::Special);
    }
}
