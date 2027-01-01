//! The headers of RAR 1.5 to RAR 4.

use std::io;

use flate2::Crc;

use super::{
    Checksums, Header, Item, Lock,
    keys::{KeyParameters, RAR4_SALT_SIZE},
    scan::{Block, Content, FileBlock, HeaderBytes},
};
use crate::Error;

/// The size of the fields that all headers have: The checksum, the type, the flags, and the
/// size. The size of the data follows in some headers.
const START_SIZE: usize = 7;
const DATA_SIZE_SIZE: usize = 4;

/// The types of the headers.
const ARCHIVE: u8 = 0x73;
const FILE: u8 = 0x74;
const AUTHENTICITY: u8 = 0x76;
const SIGNATURE: u8 = 0x79;
/// A block with more information, such as a comment. It has the same fields as a file.
const SERVICE: u8 = 0x7a;
const END: u8 = 0x7b;

/// The flag of a header with data after it.
const HAS_DATA: u16 = 0x8000;
/// The flag of a header that old versions can skip.
const CAN_SKIP: u16 = 0x4000;
/// The flag of an archive with encrypted headers.
const HIDES_NAMES: u16 = 0x80;
/// The flag of an end with another part after it.
const HAS_NEXT_PART: u16 = 1;

/// The flags of a file.
const CONTINUES_BEFORE: u16 = 1;
const CONTINUES_AFTER: u16 = 2;
const IS_ENCRYPTED: u16 = 4;
const HAS_COMMENT: u16 = 8;
const IS_SOLID: u16 = 0x10;
/// The size of the dictionary, or the value for a folder.
const DICTIONARY: u16 = 0xe0;
const IS_LARGE: u16 = 0x100;
const HAS_UNICODE: u16 = 0x200;
const HAS_SALT: u16 = 0x400;
const HAS_VERSION: u16 = 0x800;
const HAS_EXTENDED_TIME: u16 = 0x1000;
/// The flags that do not depend on the encryption, on the parts, and on the size.
const KEPT_FLAGS: u16 = IS_SOLID | DICTIONARY | HAS_UNICODE | HAS_VERSION | HAS_EXTENDED_TIME;

/// The number of bytes between the lower and the upper half of the data size in a file.
const BETWEEN_HALVES: usize = 21;

/// The method for a file without a compression.
const STORED: u8 = 0x30;
/// The first version with AES. The earlier versions have their own ciphers.
const FIRST_AES_VERSION: u8 = 29;

/// The types of the operating systems with the mode of Unix in the attributes.
const UNIX_SYSTEMS: std::ops::RangeInclusive<u8> = 3..=5;
const TYPE_MASK: u32 = 0o170_000;
const TYPE_FILE: u32 = 0o100_000;
const TYPE_SYMLINK: u32 = 0o120_000;

/// The largest size of the name and the times in a header. [`FileHeader::to_bytes`] adds fields,
/// and the size of a header has only 16 bits.
const LONGEST_TEXT: usize = u16::MAX as usize - 64;

/// The header of a file without the fields that other types contain.
#[derive(Debug)]
pub(super) struct FileHeader {
    flags: u16,
    system: u8,
    time: [u8; 4],
    version: u8,
    method: u8,
    attributes: u32,
    pub name: Vec<u8>,
    /// The times with a higher precision.
    pub extended_time: Vec<u8>,
}

impl FileHeader {
    pub fn is_symlink(&self) -> bool {
        UNIX_SYSTEMS.contains(&self.system) && self.attributes & TYPE_MASK == TYPE_SYMLINK
    }

    /// Creates the header for an item without an encryption. libarchive reads the target of a
    /// link together with the header. `hides_link` prevents that, and describes a file.
    pub fn to_bytes(&self, size: u64, data_size: u64, hides_link: bool) -> Vec<u8> {
        let halves = |number: u64| {
            let bytes = number.to_le_bytes();
            let [low, high] = [[0, 1, 2, 3], [4, 5, 6, 7]];
            [low, high].map(|half| half.map(|index: usize| bytes[index]))
        };
        let [low_data_size, high_data_size] = halves(data_size);
        let [low_size, high_size] = halves(size);
        let attributes = match hides_link && self.is_symlink() {
            true => self.attributes & !TYPE_MASK | TYPE_FILE,
            false => self.attributes,
        };
        let name_size = u16::try_from(self.name.len()).expect("the name comes from a header");
        let mut fields = Vec::new();
        fields.extend(low_data_size);
        fields.extend(low_size);
        fields.push(self.system);
        // The module compares the checksum itself.
        fields.extend([0; 4]);
        fields.extend(self.time);
        fields.extend([self.version, self.method]);
        fields.extend(name_size.to_le_bytes());
        fields.extend(attributes.to_le_bytes());
        fields.extend(high_data_size);
        fields.extend(high_size);
        fields.extend(&self.name);
        fields.extend(&self.extended_time);
        block(FILE, self.flags | IS_LARGE | HAS_DATA, &fields)
    }
}

/// Creates a header.
fn block(kind: u8, flags: u16, fields: &[u8]) -> Vec<u8> {
    let size = u16::try_from(START_SIZE + fields.len()).expect("the fields come from a header");
    let mut bytes = vec![0, 0, kind];
    bytes.extend(flags.to_le_bytes());
    bytes.extend(size.to_le_bytes());
    bytes.extend(fields);
    let checksum = checksum(&bytes[2..]);
    bytes[..2].copy_from_slice(&checksum);
    bytes
}

/// Creates the start of an archive with a single part.
pub(super) fn start() -> Vec<u8> {
    let mut bytes = b"Rar!\x1a\x07\x00".to_vec();
    bytes.extend(block(ARCHIVE, 0, &[0; 6]));
    bytes
}

pub(super) fn end() -> Vec<u8> {
    block(END, CAN_SKIP, &[])
}

fn checksum(bytes: &[u8]) -> [u8; 2] {
    let mut crc = Crc::new();
    crc.update(bytes);
    let [low, high, ..] = crc.sum().to_le_bytes();
    [low, high]
}

/// Reads a header. Returns `None` if it is invalid.
pub(super) fn read_block(header: &mut HeaderBytes<'_>) -> io::Result<Option<Block>> {
    header.fill(START_SIZE)?;
    let Some(start) = header.bytes.first_chunk::<START_SIZE>() else {
        return Ok(None);
    };
    let [_, _, kind, flag_low, flag_high, size_low, size_high] = *start;
    let flags = u16::from_le_bytes([flag_low, flag_high]);
    let size = usize::from(u16::from_le_bytes([size_low, size_high]));
    if size < START_SIZE || !(ARCHIVE..=END).contains(&kind) {
        return Ok(None);
    }
    header.fill(size)?;
    let bytes = &header.bytes[..size];
    let fields = match flags & HAS_DATA {
        0 => START_SIZE,
        _ => START_SIZE + DATA_SIZE_SIZE,
    };
    // The checksum of two types ignores the last fields.
    let checked = match kind {
        AUTHENTICITY => fields + 7,
        SIGNATURE => fields + 8,
        _ => size,
    };
    if bytes
        .get(2..checked)
        .is_none_or(|checked| checksum(checked) != bytes[..2])
    {
        return Ok(None);
    }
    Ok(parse(kind, flags, &bytes[START_SIZE..]))
}

fn parse(kind: u8, flags: u16, mut fields: &[u8]) -> Option<Block> {
    if kind == FILE {
        return parse_file(flags, fields);
    }
    let low_data_size = match flags & HAS_DATA {
        0 => 0,
        _ => u32::from_le_bytes(take(&mut fields)?),
    };
    // The flag has another meaning in the other types.
    let high_data_size =
        match kind == SERVICE && flags & (HAS_DATA | IS_LARGE) == HAS_DATA | IS_LARGE {
            true => {
                fields.split_off(..BETWEEN_HALVES)?;
                u32::from_le_bytes(take(&mut fields)?)
            }
            false => 0,
        };
    let data_size = join(high_data_size, low_data_size);
    Some(Block {
        data_size,
        content: match kind {
            ARCHIVE => Content::Archive {
                hides_names: flags & HIDES_NAMES != 0,
            },
            END => Content::End {
                has_next: flags & HAS_NEXT_PART != 0,
            },
            _ => Content::Other,
        },
    })
}

/// Returns a number from its upper and its lower half.
fn join(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// Takes bytes from the start of the data.
fn take<const SIZE: usize>(bytes: &mut &[u8]) -> Option<[u8; SIZE]> {
    let (first, rest) = bytes.split_first_chunk()?;
    *bytes = rest;
    Some(*first)
}

fn parse_file(flags: u16, mut fields: &[u8]) -> Option<Block> {
    let has = |flag| flags & flag != 0;
    let fields = &mut fields;
    let low_data_size = u32::from_le_bytes(take(fields)?);
    let low_size = u32::from_le_bytes(take(fields)?);
    let [system] = take(fields)?;
    let crc = u32::from_le_bytes(take(fields)?);
    let time = take(fields)?;
    let [version, method] = take(fields)?;
    let name_size = u16::from_le_bytes(take(fields)?);
    let attributes = u32::from_le_bytes(take(fields)?);
    let (high_data_size, high_size) = match has(IS_LARGE) {
        true => (
            u32::from_le_bytes(take(fields)?),
            u32::from_le_bytes(take(fields)?),
        ),
        false => (0, 0),
    };
    let name = fields.split_off(..usize::from(name_size))?.to_vec();
    let salt: Option<[u8; RAR4_SALT_SIZE]> = match has(HAS_SALT) {
        true => Some(take(fields)?),
        false => None,
    };
    // A comment in the header belongs to RAR 2, which has no times with a higher precision.
    let has_time = has(HAS_EXTENDED_TIME) && !has(HAS_COMMENT);
    let data_size = join(high_data_size, low_data_size);
    let lock = match (has(IS_ENCRYPTED), salt) {
        (false, _) => None,
        (true, Some(salt)) if version >= FIRST_AES_VERSION => Some(Lock {
            parameters: KeyParameters::Rar4 { salt },
            iv: None,
        }),
        (true, _) => {
            return Some(Block {
                data_size,
                content: Content::Unsupported(old_encryption_error()),
            });
        }
    };
    if name.len() + fields.len() > LONGEST_TEXT {
        return None;
    }
    let header = FileHeader {
        flags: match has_time {
            true => flags & KEPT_FLAGS,
            false => flags & KEPT_FLAGS & !HAS_EXTENDED_TIME,
        },
        system,
        time,
        version,
        method,
        attributes,
        name,
        extended_time: match has_time {
            true => fields.to_vec(),
            false => Vec::new(),
        },
    };
    Some(Block {
        data_size,
        content: Content::File(Box::new(FileBlock {
            item: Item {
                header: Header::Rar4(header),
                size: join(high_size, low_size),
                is_stored: method == STORED,
                is_solid: has(IS_SOLID),
                data: Vec::new(),
                is_complete: false,
                is_lost_link: false,
                lock,
                checksums: Checksums {
                    crc: Some(crc),
                    ..Checksums::default()
                },
            },
            continues_before: has(CONTINUES_BEFORE),
            continues_after: has(CONTINUES_AFTER),
        })),
    })
}

fn old_encryption_error() -> Error {
    Error::Unsupported(
        "Valise cannot open an archive that RAR 2 or an earlier version encrypted. Extract the \
         archive with the program that created it"
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_block_can_have_more_than_4_gb() {
        let fields: Vec<u8> = (0..33).collect();
        let size = |kind, flags| parse(kind, flags, &fields).unwrap().data_size;
        assert_eq!(size(SERVICE, HAS_DATA | IS_LARGE), 0x1c1b_1a19_0302_0100);
        assert_eq!(size(SERVICE, HAS_DATA), 0x0302_0100);
        assert_eq!(size(SERVICE, IS_LARGE), 0);
        // The flag of an archive tells that it is the first part.
        assert_eq!(size(ARCHIVE, HAS_DATA | IS_LARGE), 0x0302_0100);
        assert!(parse(SERVICE, HAS_DATA | IS_LARGE, &fields[..28]).is_none());
    }
}
