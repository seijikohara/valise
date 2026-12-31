//! Finds encrypted data in RAR 5 archives.
//!
//! libarchive returns random data for some encrypted files instead of an error. The module
//! follows the public description of the format, <https://www.rarlab.com/technote.htm>. It
//! reads only the types of the headers and the types of their additional records.

use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

use flate2::Crc;

use crate::{Control, Error, volumes::Volumes};

/// The first bytes of an archive and of each of its parts.
const SIGNATURE: &[u8] = b"Rar!\x1a\x07\x01\x00";
/// The first bytes of a program for Windows, and of a program for Linux. An archive can
/// follow the program that extracts it.
const PROGRAMS: [&[u8]; 2] = [b"MZ", b"\x7fELF"];
/// The largest size of a program before an archive in bytes.
const LONGEST_PROGRAM: u64 = 1 << 20;
/// The largest number of bytes in the size of a header, and in all other numbers.
const LONGEST_SIZE: usize = 3;
const LONGEST_NUMBER: usize = 10;

/// The types of the headers.
const FILE: u64 = 2;
const SERVICE: u64 = 3;
const ENCRYPTION: u64 = 4;
const END: u64 = 5;

/// The flags of a header with additional records, and of a header with data after it.
const HAS_RECORDS: u64 = 1;
const HAS_DATA: u64 = 2;

/// The type of the additional record that describes the encryption of a file.
const FILE_ENCRYPTION: u64 = 1;

/// Returns the error about an archive with a password.
pub fn encryption_error() -> Error {
    Error::Unsupported(
        "Valise cannot open RAR archives with a password. Extract the archive with the program \
         that created it"
            .to_owned(),
    )
}

/// Returns an error if a RAR 5 archive contains encrypted data. The function ignores
/// damaged headers, because libarchive explains them.
pub fn check_encryption(volumes: &Volumes, control: &Control) -> Result<(), Error> {
    let mut reader = BufReader::new(volumes.reader(control));
    let ends = volumes.starts().into_iter().skip(1);
    let ends: Vec<u64> = ends.chain([volumes.length()]).collect();
    for (start, end) in volumes.starts().into_iter().zip(ends) {
        match is_encrypted(&mut reader, start, end) {
            Ok(false) => {}
            Ok(true) => return Err(encryption_error()),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(error) => return Err(volumes.read_error(control, error)),
        }
    }
    Ok(())
}

/// Reads the headers of one part.
fn is_encrypted(reader: &mut (impl BufRead + Seek), start: u64, end: u64) -> io::Result<bool> {
    let Some(mut position) = first_header(reader, start)? else {
        return Ok(false);
    };
    while position < end {
        reader.seek(SeekFrom::Start(position))?;
        let mut checksum = [0; 4];
        reader.read_exact(&mut checksum)?;
        let Some((size, size_bytes)) = read_size(reader)? else {
            return Ok(false);
        };
        let mut header = vec![0; size];
        reader.read_exact(&mut header)?;
        let mut found = Crc::new();
        found.update(&size_bytes);
        found.update(&header);
        if found.sum() != u32::from_le_bytes(checksum) {
            return Ok(false);
        }
        let Some(header) = Header::parse(&header) else {
            return Ok(false);
        };
        if header.is_encrypted() {
            return Ok(true);
        }
        let length = (checksum.len() + size_bytes.len() + size) as u64;
        let next = position + length;
        match next.checked_add(header.data_size) {
            Some(next) if header.kind != END => position = next,
            _ => return Ok(false),
        }
    }
    Ok(false)
}

/// Returns the position after the signature.
fn first_header(reader: &mut (impl BufRead + Seek), start: u64) -> io::Result<Option<u64>> {
    reader.seek(SeekFrom::Start(start))?;
    let mut magic = Vec::new();
    let length = SIGNATURE.len() as u64;
    reader.take(length).read_to_end(&mut magic)?;
    if magic == SIGNATURE {
        return Ok(Some(start + length));
    }
    if !PROGRAMS.iter().any(|program| magic.starts_with(program)) {
        return Ok(None);
    }
    let mut program = magic;
    reader.take(LONGEST_PROGRAM).read_to_end(&mut program)?;
    let mut windows = program.windows(SIGNATURE.len());
    let position = windows.position(|window| window == SIGNATURE);
    Ok(position.map(|position| start + position as u64 + length))
}

/// Reads the size of a header, and returns also its bytes. Returns `None` if the size is too
/// large.
fn read_size(reader: &mut impl Read) -> io::Result<Option<(usize, Vec<u8>)>> {
    let mut bytes = Vec::new();
    while bytes.len() < LONGEST_SIZE {
        let mut byte = [0];
        reader.read_exact(&mut byte)?;
        bytes.push(byte[0]);
        if let Some(size) = number(&mut bytes.as_slice()) {
            return Ok(usize::try_from(size).ok().map(|size| (size, bytes)));
        }
    }
    Ok(None)
}

/// The parts of a header that all types have.
#[derive(Debug, PartialEq, Eq)]
struct Header<'a> {
    kind: u64,
    /// The additional records at the end of the header.
    records: &'a [u8],
    /// The size of the data after the header in bytes.
    data_size: u64,
}

impl<'a> Header<'a> {
    fn parse(mut bytes: &'a [u8]) -> Option<Self> {
        let kind = number(&mut bytes)?;
        let flags = number(&mut bytes)?;
        let mut optional = |flag| match flags & flag {
            0 => Some(0),
            _ => number(&mut bytes),
        };
        let records_size = usize::try_from(optional(HAS_RECORDS)?).ok()?;
        let data_size = optional(HAS_DATA)?;
        let start = bytes.len().checked_sub(records_size)?;
        Some(Self {
            kind,
            records: &bytes[start..],
            data_size,
        })
    }

    fn is_encrypted(&self) -> bool {
        match self.kind {
            ENCRYPTION => true,
            FILE | SERVICE => record_types(self.records).any(|kind| kind == FILE_ENCRYPTION),
            _ => false,
        }
    }
}

/// Returns the types of the additional records. An invalid record is the last one.
fn record_types(mut records: &[u8]) -> impl Iterator<Item = u64> {
    std::iter::from_fn(move || {
        let size = usize::try_from(number(&mut records)?).ok()?;
        let (mut record, rest) = records.split_at_checked(size)?;
        records = rest;
        number(&mut record)
    })
}

/// Takes a number from the start of the data. Each byte contains seven bits, and the highest
/// bit announces another byte.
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
        let mut largest: &[u8] = &[[0xff; 9].as_slice(), &[1]].concat();
        assert_eq!(number(&mut largest), Some(u64::MAX));
        assert_eq!(number(&mut [0x80; 11].as_slice()), None);
    }

    #[test]
    fn a_header_with_invalid_records_is_not_encrypted() {
        // The records are longer than the header.
        assert_eq!(Header::parse(&[2, 1, 9, 1, 1]), None);
        // The first record is longer than all records together.
        let header = Header::parse(&[2, 1, 2, 9, 1]).unwrap();
        assert!(!header.is_encrypted());
        let header = Header::parse(&[2, 3, 2, 70, 0, 1, 1]).unwrap();
        assert!(header.is_encrypted());
        assert_eq!(header.data_size, 70);
        // The type 1 has another meaning in the header of the archive.
        assert!(!Header::parse(&[1, 1, 2, 1, 1]).unwrap().is_encrypted());
    }
}
