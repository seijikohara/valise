//! Joins the parts of a split ZIP archive.
//!
//! The central directory of a split archive stores the number of a part and the
//! position in the part. The crate `zip` supports only one file. This module
//! rewrites the directory for the joined parts, and leaves the files unchanged.

use std::io::{self, Read, Seek, SeekFrom};

const RECORD_SIGNATURE: u32 = 0x0201_4b50;
const RECORD_LENGTH: usize = 46;
/// The bit of the general purpose flags for a name and a comment in UTF-8.
pub const FLAG_UNICODE: u16 = 1 << 11;
const END_SIGNATURE: u32 = 0x0605_4b50;
const END_LENGTH: usize = 22;
const END64_SIGNATURE: u32 = 0x0606_4b50;
const END64_LENGTH: usize = 56;
const LOCATOR_SIGNATURE: u32 = 0x0706_4b50;
const LOCATOR_LENGTH: usize = 20;
/// The type of the extra field with 64-bit numbers.
const ZIP64_FIELD: u16 = 1;
/// The longest comment after the end record.
const LONGEST_COMMENT: u64 = u16::MAX as u64;
/// The version of the format that introduced 64-bit numbers.
const ZIP64_VERSION: u16 = 45;

pub fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..)?.first_chunk()?;
    Some(u16::from_le_bytes(*bytes))
}

pub fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

pub fn read_u64(data: &[u8], offset: usize) -> Option<u64> {
    let bytes = data.get(offset..)?.first_chunk()?;
    Some(u64::from_le_bytes(*bytes))
}

/// Returns the extra fields of a record as pairs of type and content.
pub fn extra_fields(mut data: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let kind = read_u16(data, 0)?;
        let length = usize::from(read_u16(data, 2)?);
        let content = data.get(4..4 + length)?;
        data = &data[4 + length..];
        Some((kind, content))
    })
}

/// The position of the central directory in the joined parts.
struct Directory {
    start: u64,
    length: u64,
    records: u64,
}

/// The central directory for the joined parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinedDirectory {
    /// The position in the joined parts where the new directory starts.
    start: u64,
    content: Vec<u8>,
}

impl JoinedDirectory {
    /// Reads the directory of a split archive. `starts` contains the position of
    /// each part.
    pub fn read(reader: &mut (impl Read + Seek), starts: &[u64]) -> io::Result<Self> {
        let directory = find_directory(reader, starts)?;
        reader.seek(SeekFrom::Start(directory.start))?;
        let mut old = Vec::new();
        reader.take(directory.length).read_to_end(&mut old)?;
        let mut content = Vec::with_capacity(old.len() + END_LENGTH);
        let mut rest = old.as_slice();
        for _ in 0..directory.records {
            let length = join_record(rest, starts, &mut content).ok_or_else(invalid)?;
            rest = &rest[length..];
        }
        let length = content.len() as u64;
        write_end(&mut content, directory.start, length, directory.records);
        Ok(Self {
            start: directory.start,
            content,
        })
    }

    /// Creates a directory with some records of an archive in one file. Each record gets a new
    /// name. `start` is the position of the old directory, and `offset` is the size of the
    /// data before the archive. Returns `None` if a record is invalid.
    pub fn renamed(records: &[(&[u8], &str)], start: u64, offset: u64) -> Option<Self> {
        let mut content = Vec::new();
        for (old, name) in records {
            let name_length = usize::from(read_u16(old, 28)?);
            let mut record = old.get(..RECORD_LENGTH)?.to_vec();
            record.extend_from_slice(name.as_bytes());
            record.extend_from_slice(old.get(RECORD_LENGTH + name_length..)?);
            let length = u16::try_from(name.len()).ok()?;
            record[28..30].copy_from_slice(&length.to_le_bytes());
            // The flag also concerns the comment, so an ASCII name leaves it alone.
            if !name.is_ascii() {
                let flags = read_u16(old, 8)? | FLAG_UNICODE;
                record[8..10].copy_from_slice(&flags.to_le_bytes());
            }
            join_record(&record, &[offset], &mut content)?;
        }
        let length = content.len() as u64;
        write_end(&mut content, start, length, records.len() as u64);
        Some(Self { start, content })
    }

    /// Returns a stream with the data of the parts and with the new directory.
    pub fn attach<R: Read + Seek>(&self, reader: R) -> Joined<R> {
        Joined {
            reader,
            directory: self.clone(),
            position: 0,
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the list of the content is invalid",
    )
}

/// Reads the records at the end of the last part.
fn find_directory(reader: &mut (impl Read + Seek), starts: &[u64]) -> io::Result<Directory> {
    let length = reader.seek(SeekFrom::End(0))?;
    let tail_length = LONGEST_COMMENT + (END_LENGTH + LOCATOR_LENGTH) as u64;
    reader.seek(SeekFrom::Start(length.saturating_sub(tail_length)))?;
    let mut tail = Vec::new();
    reader.read_to_end(&mut tail)?;
    let end = tail
        .windows(4)
        .rposition(|window| window == END_SIGNATURE.to_le_bytes())
        .ok_or_else(invalid)?;
    let position = |part: usize, offset: u64| -> Option<u64> {
        starts
            .get(part)?
            .checked_add(offset)
            .filter(|_| part < starts.len())
    };
    let locator = end
        .checked_sub(LOCATOR_LENGTH)
        .filter(|&offset| read_u32(&tail, offset) == Some(LOCATOR_SIGNATURE));
    let directory = if let Some(locator) = locator {
        let end64 = read_u32(&tail, locator + 4)
            .zip(read_u64(&tail, locator + 8))
            .and_then(|(part, offset)| position(part as usize, offset))
            .ok_or_else(invalid)?;
        reader.seek(SeekFrom::Start(end64))?;
        let mut end64 = [0; END64_LENGTH];
        reader.read_exact(&mut end64)?;
        (read_u32(&end64, 0) == Some(END64_SIGNATURE))
            .then(|| {
                let part = read_u32(&end64, 20)? as usize;
                Some(Directory {
                    records: read_u64(&end64, 32)?,
                    length: read_u64(&end64, 40)?,
                    start: position(part, read_u64(&end64, 48)?)?,
                })
            })
            .flatten()
    } else {
        let end = &tail[end..];
        (|| {
            let part = usize::from(read_u16(end, 6)?);
            Some(Directory {
                records: read_u16(end, 10)?.into(),
                length: read_u32(end, 12)?.into(),
                start: position(part, read_u32(end, 16)?.into())?,
            })
        })()
    };
    directory.ok_or_else(invalid)
}

/// Copies a record with the position in the joined parts. Returns the length of
/// the old record.
fn join_record(old: &[u8], starts: &[u64], new: &mut Vec<u8>) -> Option<usize> {
    if read_u32(old, 0)? != RECORD_SIGNATURE {
        return None;
    }
    let name_length = usize::from(read_u16(old, 28)?);
    let extra_length = usize::from(read_u16(old, 30)?);
    let comment_length = usize::from(read_u16(old, 32)?);
    let name = old.get(RECORD_LENGTH..RECORD_LENGTH + name_length)?;
    let extra_start = RECORD_LENGTH + name_length;
    let extra = old.get(extra_start..extra_start + extra_length)?;
    let comment_start = extra_start + extra_length;
    let comment = old.get(comment_start..comment_start + comment_length)?;

    // The 64-bit field contains only the numbers that do not fit, in this order.
    let mut large = extra_fields(extra)
        .find_map(|(kind, content)| (kind == ZIP64_FIELD).then_some(content))
        .unwrap_or_default();
    let mut number = |offset: usize| -> Option<u64> {
        let small = read_u32(old, offset)?;
        if small != u32::MAX {
            return Some(small.into());
        }
        let number = read_u64(large, 0)?;
        large = &large[8..];
        Some(number)
    };
    let size = number(24)?;
    let compressed_size = number(20)?;
    let offset = number(42)?;
    let part = match read_u16(old, 34)? {
        u16::MAX => read_u32(large, 0)? as usize,
        part => part.into(),
    };
    let position = starts.get(part)?.checked_add(offset)?;

    let mut new_extra = Vec::new();
    let mut small = |number: u64| {
        u32::try_from(number)
            .ok()
            .filter(|&number| number != u32::MAX)
            .unwrap_or_else(|| {
                new_extra.extend_from_slice(&number.to_le_bytes());
                u32::MAX
            })
    };
    let small_size = small(size);
    let small_compressed_size = small(compressed_size);
    let small_position = small(position);
    if !new_extra.is_empty() {
        let length = u16::try_from(new_extra.len()).ok()?;
        let header = [ZIP64_FIELD.to_le_bytes(), length.to_le_bytes()].concat();
        new_extra.splice(0..0, header);
    }
    for (kind, content) in extra_fields(extra).filter(|(kind, _)| *kind != ZIP64_FIELD) {
        new_extra.extend_from_slice(&kind.to_le_bytes());
        new_extra.extend_from_slice(&u16::try_from(content.len()).ok()?.to_le_bytes());
        new_extra.extend_from_slice(content);
    }

    let mut header: [u8; RECORD_LENGTH] = *old.first_chunk()?;
    header[20..24].copy_from_slice(&small_compressed_size.to_le_bytes());
    header[24..28].copy_from_slice(&small_size.to_le_bytes());
    header[30..32].copy_from_slice(&u16::try_from(new_extra.len()).ok()?.to_le_bytes());
    header[34..36].fill(0);
    header[42..46].copy_from_slice(&small_position.to_le_bytes());
    for part in [&header[..], name, &new_extra, comment] {
        new.extend_from_slice(part);
    }
    Some(comment_start + comment_length)
}

/// Writes the end records for one file.
fn write_end(output: &mut Vec<u8>, start: u64, length: u64, records: u64) {
    let is_large = records >= u16::MAX.into() || start + length >= u32::MAX.into();
    if is_large {
        let end64 = start + length;
        output.extend_from_slice(&END64_SIGNATURE.to_le_bytes());
        // The length does not include the signature and itself.
        output.extend_from_slice(&(END64_LENGTH as u64 - 12).to_le_bytes());
        output.extend_from_slice(&ZIP64_VERSION.to_le_bytes());
        output.extend_from_slice(&ZIP64_VERSION.to_le_bytes());
        output.extend_from_slice(&[0; 8]);
        for number in [records, records, length, start] {
            output.extend_from_slice(&number.to_le_bytes());
        }
        output.extend_from_slice(&LOCATOR_SIGNATURE.to_le_bytes());
        output.extend_from_slice(&0_u32.to_le_bytes());
        output.extend_from_slice(&end64.to_le_bytes());
        output.extend_from_slice(&1_u32.to_le_bytes());
    }
    let small = |number: u64| u32::try_from(number).unwrap_or(u32::MAX).to_le_bytes();
    let records = u16::try_from(records).unwrap_or(u16::MAX).to_le_bytes();
    output.extend_from_slice(&END_SIGNATURE.to_le_bytes());
    output.extend_from_slice(&[0; 4]);
    output.extend_from_slice(&records);
    output.extend_from_slice(&records);
    output.extend_from_slice(&small(length));
    output.extend_from_slice(&small(start));
    output.extend_from_slice(&[0; 2]);
}

/// Reads the parts up to the old directory, and then the new directory.
#[derive(Debug)]
pub struct Joined<R> {
    reader: R,
    directory: JoinedDirectory,
    position: u64,
}

impl<R: Read + Seek> Read for Joined<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = if let Some(offset) = self.position.checked_sub(self.directory.start) {
            let offset = usize::try_from(offset).unwrap_or(usize::MAX);
            let content = self.directory.content.get(offset..).unwrap_or_default();
            let count = content.len().min(buffer.len());
            buffer[..count].copy_from_slice(&content[..count]);
            count
        } else {
            let rest = self.directory.start - self.position;
            let limit = usize::try_from(rest)
                .unwrap_or(usize::MAX)
                .min(buffer.len());
            self.reader.seek(SeekFrom::Start(self.position))?;
            self.reader.read(&mut buffer[..limit])?
        };
        self.position += count as u64;
        Ok(count)
    }
}

impl<R> Seek for Joined<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let length = self.directory.start + self.directory.content.len() as u64;
        let position = match position {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => length.checked_add_signed(offset),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Creates a record. A number above 32 bits uses the 64-bit field.
    fn record(name: &str, part: u16, offset: u64, size: u64) -> Vec<u8> {
        let mut large = Vec::new();
        let mut small = |number: u64| {
            u32::try_from(number).unwrap_or_else(|_| {
                large.extend_from_slice(&number.to_le_bytes());
                u32::MAX
            })
        };
        let mut record = vec![0; RECORD_LENGTH];
        record[..4].copy_from_slice(&RECORD_SIGNATURE.to_le_bytes());
        record[24..28].copy_from_slice(&small(size).to_le_bytes());
        record[20..24].copy_from_slice(&small(size).to_le_bytes());
        record[42..46].copy_from_slice(&small(offset).to_le_bytes());
        record[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        record[34..36].copy_from_slice(&part.to_le_bytes());
        record.extend_from_slice(name.as_bytes());
        let mut extra = b"\x55\x54\x01\x00\x07".to_vec();
        if !large.is_empty() {
            extra.extend_from_slice(&ZIP64_FIELD.to_le_bytes());
            extra.extend_from_slice(&(large.len() as u16).to_le_bytes());
            extra.extend_from_slice(&large);
        }
        record[30..32].copy_from_slice(&(extra.len() as u16).to_le_bytes());
        record.extend_from_slice(&extra);
        record
    }

    #[test]
    fn the_position_counts_from_the_first_part() {
        let mut new = Vec::new();
        let old = record("a", 2, 7, 5);
        let length = join_record(&old, &[0, 100, 200], &mut new).unwrap();
        assert_eq!(length, old.len());
        assert_eq!(new, record("a", 0, 207, 5), "only the position changes");
    }

    #[test]
    fn a_large_position_needs_the_64_bit_field() {
        const LARGE: u64 = 5 << 30;
        let mut new = Vec::new();
        join_record(&record("a", 1, 7, 5), &[0, LARGE], &mut new).unwrap();
        assert_eq!(read_u32(&new, 42), Some(u32::MAX));
        let extra = &new[RECORD_LENGTH + 1..];
        let field = extra_fields(extra).find(|(kind, _)| *kind == ZIP64_FIELD);
        assert_eq!(field.unwrap().1, (LARGE + 7).to_le_bytes());

        // The old field disappears if the joined numbers are the same.
        let mut new = Vec::new();
        join_record(&record("a", 0, LARGE, LARGE), &[0], &mut new).unwrap();
        let extra = &new[RECORD_LENGTH + 1..];
        let field = extra_fields(extra).find(|(kind, _)| *kind == ZIP64_FIELD);
        assert_eq!(field.unwrap().1.len(), 24);
    }

    #[test]
    fn an_invalid_record_is_an_error() {
        let old = record("a", 5, 0, 0);
        assert_eq!(join_record(&old, &[0], &mut Vec::new()), None);
        assert_eq!(join_record(&old[..20], &[0], &mut Vec::new()), None);
        assert_eq!(join_record(&[0; 100], &[0], &mut Vec::new()), None);
    }
}
