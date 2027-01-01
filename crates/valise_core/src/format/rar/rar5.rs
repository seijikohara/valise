//! The headers of RAR 5 and of later versions.

use std::io;

use flate2::Crc;

use super::{
    Checksums, Header, Item, Lock,
    keys::{CHECK_SIZE, KeyParameters, MAXIMUM_ROUNDS, is_intact_check},
    scan::{Block, Content, FileBlock, HeaderBytes},
};
use crate::Error;

/// The size of the checksum at the start of a header.
const CHECKSUM_SIZE: usize = 4;
/// The largest number of bytes in the size of a header, and in all other numbers.
const LONGEST_SIZE: usize = 3;
const LONGEST_NUMBER: usize = 10;

/// The types of the headers.
const ARCHIVE: u64 = 1;
const FILE: u64 = 2;
const ENCRYPTION: u64 = 4;
const END: u64 = 5;

/// The flags of a header.
const HAS_RECORDS: u64 = 1;
const HAS_DATA: u64 = 2;
const CONTINUES_BEFORE: u64 = 8;
const CONTINUES_AFTER: u64 = 0x10;

/// The flag of an archive whose files can need the content of earlier files.
const IS_SOLID_ARCHIVE: u64 = 4;
/// The flag of an end with another part after it.
const HAS_NEXT_PART: u64 = 1;

/// The flags of a file.
const HAS_TIME: u64 = 2;
const HAS_CRC: u64 = 4;
/// The bits of a method.
const IS_SOLID: u64 = 0x40;
const METHOD: u64 = 0x380;

/// The types of the additional records of a file.
const FILE_ENCRYPTION: u64 = 1;
const FILE_HASH: u64 = 2;
const FILE_TIME: u64 = 3;
const FILE_VERSION: u64 = 4;
const FILE_LINK: u64 = 5;
const FILE_OWNER: u64 = 6;

/// The only hash in a record: BLAKE2sp.
const BLAKE2SP: u64 = 0;
/// The types of a link: a symbolic link of Unix and of Windows, another name of a file, and a
/// copy of a file.
const UNIX_SYMLINK: u64 = 1;
const WINDOWS_SYMLINK: u64 = 2;
const HARD_LINK: u64 = 4;
const FILE_COPY: u64 = 5;

/// The flags of a record with times. The order of the times is the order of the flags.
const IS_UNIX_TIME: u64 = 1;
const HAS_MODIFIED: u64 = 2;
const HAS_CREATED: u64 = 4;
const HAS_ACCESSED: u64 = 8;
const HAS_NANOSECONDS: u64 = 0x10;
/// The sizes of a time of Unix and of Windows, and of its nanoseconds in bytes.
const UNIX_TIME_SIZE: usize = 4;
const WINDOWS_TIME_SIZE: usize = 8;
const NANOSECONDS_SIZE: usize = 4;

/// The only encryption: AES-256.
const AES_256: u64 = 0;
/// The flags of an encryption.
const HAS_CHECK: u64 = 1;
const CHANGES_CHECKSUMS: u64 = 2;

/// The header of a file without the fields that other types contain.
#[derive(Debug)]
pub(super) struct FileHeader {
    flags: u64,
    attributes: u64,
    time: Option<[u8; 4]>,
    /// The method, and the size of the dictionary.
    compression: u64,
    system: u64,
    pub name: Vec<u8>,
    /// The additional records that libarchive knows.
    pub records: Vec<u8>,
    /// The number of bytes in the records that libarchive does not count. It assumes that the
    /// size of a target has one byte, and would read the same number of bytes after the records.
    uncounted: usize,
    /// The type of a link. The records contain its target.
    pub link: Option<Link>,
}

/// The type of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    Symbolic,
    /// Another name of a file.
    Hard,
    /// A copy of a file. libarchive ignores its type, and returns an empty file. The records
    /// therefore describe a hard link.
    Copy,
    /// A type that libarchive does not support.
    Other,
}

impl FileHeader {
    /// Creates the header for an item without an encryption. libarchive rejects a file that
    /// needs earlier content if it did not read this content. `is_independent` hides that, so a
    /// list needs no data.
    pub fn to_bytes(&self, size: u64, data_size: u64, is_independent: bool) -> Vec<u8> {
        let compression = match is_independent {
            true => self.compression & !IS_SOLID,
            false => self.compression,
        };
        let mut fields = Vec::new();
        push_number(&mut fields, self.flags);
        push_number(&mut fields, size);
        push_number(&mut fields, self.attributes);
        fields.extend(self.time.iter().flatten());
        for number in [compression, self.system, self.name.len() as u64] {
            push_number(&mut fields, number);
        }
        fields.extend(&self.name);
        let records = (self.records.as_slice(), self.records.len() - self.uncounted);
        block(FILE, &fields, records, Some(data_size))
    }
}

/// Creates a header. The second part of `records` is their size for libarchive.
fn block(
    kind: u64,
    fields: &[u8],
    (records, records_size): (&[u8], usize),
    data_size: Option<u64>,
) -> Vec<u8> {
    let mut header = Vec::new();
    push_number(&mut header, kind);
    let has_records = u64::from(!records.is_empty()) * HAS_RECORDS;
    push_number(&mut header, has_records | data_size.map_or(0, |_| HAS_DATA));
    if !records.is_empty() {
        push_number(&mut header, records_size as u64);
    }
    if let Some(data_size) = data_size {
        push_number(&mut header, data_size);
    }
    header.extend(fields);
    header.extend(records);
    let mut sized = Vec::new();
    push_number(&mut sized, header.len() as u64);
    sized.extend(header);
    [&checksum(&sized), sized.as_slice()].concat()
}

/// Creates the start of an archive with a single part.
pub(super) fn start(is_solid: bool) -> Vec<u8> {
    let mut bytes = b"Rar!\x1a\x07\x01\x00".to_vec();
    let mut flags = Vec::new();
    push_number(&mut flags, u64::from(is_solid) * IS_SOLID_ARCHIVE);
    bytes.extend(block(ARCHIVE, &flags, (&[], 0), None));
    bytes
}

pub(super) fn end() -> Vec<u8> {
    block(END, &[0], (&[], 0), None)
}

fn checksum(bytes: &[u8]) -> [u8; CHECKSUM_SIZE] {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum().to_le_bytes()
}

/// Appends a number. Each byte contains seven bits, and the highest bit announces another byte.
fn push_number(bytes: &mut Vec<u8>, mut number: u64) {
    loop {
        let [low, ..] = number.to_le_bytes();
        number >>= 7;
        if number == 0 {
            bytes.push(low & 0x7f);
            return;
        }
        bytes.push(low | 0x80);
    }
}

/// Takes a number from the start of the data.
fn number(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for index in 0..LONGEST_NUMBER.min(bytes.len()) {
        let byte = bytes[index];
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            *bytes = &bytes[index + 1..];
            return Some(value);
        }
    }
    None
}

/// Takes bytes from the start of the data.
fn take<const SIZE: usize>(bytes: &mut &[u8]) -> Option<[u8; SIZE]> {
    let (first, rest) = bytes.split_first_chunk()?;
    *bytes = rest;
    Some(*first)
}

/// Takes bytes with their size from the start of the data.
fn take_sized<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let size = usize::try_from(number(bytes)?).ok()?;
    bytes.split_off(..size)
}

/// Reads a header. Returns `None` if it is invalid.
pub(super) fn read_block(header: &mut HeaderBytes<'_>) -> io::Result<Option<Block>> {
    for length in 1..=LONGEST_SIZE {
        header.fill(CHECKSUM_SIZE + length)?;
        let mut rest = &header.bytes[CHECKSUM_SIZE..CHECKSUM_SIZE + length];
        let Some(size) = number(&mut rest) else {
            continue;
        };
        let Ok(size) = usize::try_from(size) else {
            break;
        };
        let start = CHECKSUM_SIZE + length;
        header.fill(start + size)?;
        let (expected, checked) = header.bytes[..start + size].split_at(CHECKSUM_SIZE);
        if checksum(checked) != expected {
            break;
        }
        return Ok(parse(&checked[length..]));
    }
    Ok(None)
}

fn parse(mut bytes: &[u8]) -> Option<Block> {
    let kind = number(&mut bytes)?;
    let flags = number(&mut bytes)?;
    let mut optional = |flag| match flags & flag {
        0 => Some(0),
        _ => number(&mut bytes),
    };
    let records_size = usize::try_from(optional(HAS_RECORDS)?).ok()?;
    let data_size = optional(HAS_DATA)?;
    let (mut fields, records) = bytes.split_at_checked(bytes.len().checked_sub(records_size)?)?;
    Some(Block {
        data_size,
        content: match kind {
            ARCHIVE => Content::Archive { hides_names: false },
            FILE => parse_file(flags, fields, records)?,
            ENCRYPTION => match parse_encryption(&mut fields, |_| Some(()))? {
                Some((parameters, ..)) => Content::Encryption(parameters),
                None => Content::Unsupported(Error::unsupported_encryption()),
            },
            END => Content::End {
                has_next: number(&mut fields)? & HAS_NEXT_PART != 0,
            },
            _ => Content::Other,
        },
    })
}

/// Reads the parameters of an encryption. `between` reads the fields between the salt and the
/// bytes that prove the password. Returns also its result, and the flags.
///
/// The outer `None` stands for invalid data, and the inner one for an unknown encryption.
#[expect(clippy::option_option, reason = "the two cases have different errors")]
fn parse_encryption<T>(
    fields: &mut &[u8],
    between: impl FnOnce(&mut &[u8]) -> Option<T>,
) -> Option<Option<(KeyParameters, T, u64)>> {
    let method = number(fields)?;
    let flags = number(fields)?;
    let [rounds] = take(fields)?;
    if method != AES_256 || rounds > MAXIMUM_ROUNDS {
        return Some(None);
    }
    let salt = take(fields)?;
    let between = between(fields)?;
    let check = match flags & HAS_CHECK {
        0 => None,
        _ => {
            let check: [u8; CHECK_SIZE] = take(fields)?;
            let hash: [u8; 4] = take(fields)?;
            Some(check).filter(|check| is_intact_check(check, &hash))
        }
    };
    let parameters = KeyParameters::Rar5 {
        salt,
        rounds,
        check,
    };
    Some(Some((parameters, between, flags)))
}

fn parse_file(block_flags: u64, mut fields: &[u8], mut records: &[u8]) -> Option<Content> {
    let fields = &mut fields;
    let flags = number(fields)?;
    let size = number(fields)?;
    let attributes = number(fields)?;
    let time = match flags & HAS_TIME {
        0 => None,
        _ => Some(take(fields)?),
    };
    let crc = match flags & HAS_CRC {
        0 => None,
        _ => Some(u32::from_le_bytes(take(fields)?)),
    };
    let compression = number(fields)?;
    let system = number(fields)?;
    let name = take_sized(fields)?.to_vec();
    let mut header = FileHeader {
        flags: flags & !HAS_CRC,
        attributes,
        time,
        compression,
        system,
        name,
        records: Vec::new(),
        uncounted: 0,
        link: None,
    };
    let mut lock = None;
    let mut checksums = Checksums {
        crc,
        ..Checksums::default()
    };
    while let Some(record) = take_sized(&mut records) {
        let mut rest = record;
        let Some(kind) = number(&mut rest) else {
            break;
        };
        match kind {
            FILE_ENCRYPTION => {
                let Some((parameters, iv, flags)) = parse_encryption(&mut rest, take)? else {
                    return Some(Content::Unsupported(Error::unsupported_encryption()));
                };
                lock = Some(Lock {
                    parameters,
                    iv: Some(iv),
                });
                checksums.key = (flags & CHANGES_CHECKSUMS != 0).then_some(parameters);
            }
            FILE_HASH => {
                if number(&mut rest)? == BLAKE2SP {
                    checksums.hash = Some(take(&mut rest)?);
                }
            }
            FILE_LINK => {
                // libarchive loses the records after one that it does not understand, so the
                // target stands first.
                let (link, record, uncounted) = parse_link(rest)?;
                header.link = Some(link);
                header.uncounted += uncounted;
                let mut records = Vec::new();
                push_record(&mut records, &record);
                records.append(&mut header.records);
                header.records = records;
            }
            FILE_TIME => {
                if let Some(record) = modified_time(rest) {
                    push_record(&mut header.records, &record);
                }
            }
            FILE_VERSION | FILE_OWNER => push_record(&mut header.records, record),
            // libarchive ignores all records after an unknown one.
            _ => {}
        }
    }
    Some(Content::File(Box::new(FileBlock {
        item: Item {
            size,
            is_stored: compression & METHOD == 0,
            is_solid: compression & IS_SOLID != 0,
            header: Header::Rar5(header),
            data: Vec::new(),
            is_complete: false,
            is_lost_link: false,
            lock,
            checksums,
        },
        continues_before: block_flags & CONTINUES_BEFORE != 0,
        continues_after: block_flags & CONTINUES_AFTER != 0,
    })))
}

fn push_record(records: &mut Vec<u8>, record: &[u8]) {
    push_number(records, record.len() as u64);
    records.extend(record);
}

/// Reads the fields of a link. Returns its type, the record for libarchive, and the number of bytes
/// that libarchive does not count.
fn parse_link(mut fields: &[u8]) -> Option<(Link, Vec<u8>, usize)> {
    let kind = number(&mut fields)?;
    let flags = number(&mut fields)?;
    let target = take_sized(&mut fields)?;
    let (link, kind) = match kind {
        UNIX_SYMLINK | WINDOWS_SYMLINK => (Link::Symbolic, kind),
        HARD_LINK => (Link::Hard, kind),
        FILE_COPY => (Link::Copy, HARD_LINK),
        _ => (Link::Other, kind),
    };
    let mut record = Vec::new();
    for field in [FILE_LINK, kind, flags] {
        push_number(&mut record, field);
    }
    let start = record.len();
    push_number(&mut record, target.len() as u64);
    let uncounted = record.len() - start - 1;
    record.extend(target);
    Some((link, record, uncounted))
}

/// Returns a record with only the time of the last change. libarchive expects a single number of
/// nanoseconds for all times, and reads the other ones as the next record. `fields` is the record
/// without its type. Returns `None` if the time is missing or invalid.
fn modified_time(mut fields: &[u8]) -> Option<Vec<u8>> {
    let flags = number(&mut fields)?;
    if flags & HAS_MODIFIED == 0 {
        return None;
    }
    let is_unix = flags & IS_UNIX_TIME != 0;
    let size = match is_unix {
        true => UNIX_TIME_SIZE,
        false => WINDOWS_TIME_SIZE,
    };
    let time = fields.split_off(..size)?;
    for flag in [HAS_CREATED, HAS_ACCESSED] {
        if flags & flag != 0 {
            fields.split_off(..size)?;
        }
    }
    let nanoseconds = match is_unix && flags & HAS_NANOSECONDS != 0 {
        true => fields.split_off(..NANOSECONDS_SIZE)?,
        false => &[],
    };
    let mut flags = flags & IS_UNIX_TIME | HAS_MODIFIED;
    if !nanoseconds.is_empty() {
        flags |= HAS_NANOSECONDS;
    }
    let mut record = Vec::new();
    push_number(&mut record, FILE_TIME);
    push_number(&mut record, flags);
    record.extend(time);
    record.extend(nanoseconds);
    Some(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_has_seven_bits_in_each_byte() {
        let mut bytes: &[u8] = &[0x81, 0x02, 0x7f, 0x80];
        assert_eq!(number(&mut bytes), Some(0x101));
        assert_eq!(number(&mut bytes), Some(0x7f));
        assert_eq!(number(&mut bytes), None);
        // The last byte of a number with 64 bits has only one bit.
        let largest = [[0xff; 9].as_slice(), &[1]].concat();
        assert_eq!(number(&mut largest.as_slice()), Some(u64::MAX));
        assert_eq!(number(&mut [0x80; 11].as_slice()), None);

        for value in [0, 0x7f, 0x80, 0x101, u64::MAX] {
            let mut bytes = Vec::new();
            push_number(&mut bytes, value);
            assert_eq!(number(&mut bytes.as_slice()), Some(value));
        }
    }

    #[test]
    fn a_header_with_invalid_records_is_invalid() {
        // The records are longer than the header.
        assert!(parse(&[2, 1, 9, 1, 1]).is_none());
        // The last field of a file is its name.
        let file = |records: &[u8]| {
            let size = u8::try_from(records.len()).unwrap();
            let header = [&[2, 1, size, 0, 0, 0, 0, 0, 1, b'a'], records].concat();
            parse(&header).map(|block| block.content)
        };
        let is_encrypted = |content| match content {
            Some(Content::File(block)) => block.item.lock.is_some(),
            _ => panic!("the header describes a file"),
        };
        assert!(!is_encrypted(file(&[])));
        // The record is longer than all records together.
        assert!(!is_encrypted(file(&[9, 1])));
        let encryption = [&[36, 1, 0, 0, 15], [7; 32].as_slice()].concat();
        assert!(is_encrypted(file(&encryption)));
        // The record ends before the salt.
        assert!(file(&[4, 1, 0, 0, 15]).is_none());
        let unknown = [&[36, 1, 1, 0, 15], [7; 32].as_slice()].concat();
        assert!(matches!(file(&unknown), Some(Content::Unsupported(_))));
        let too_slow = [&[36, 1, 0, 0, 25], [7; 32].as_slice()].concat();
        assert!(matches!(file(&too_slow), Some(Content::Unsupported(_))));
    }
}
