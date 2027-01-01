//! Reads RAR archives.
//!
//! libarchive reads RAR archives, but not all of their functions:
//!
//! - It cannot decrypt the headers and the data.
//! - It does not compare the files without a compression with their checksums.
//! - It ignores the copy of another file, and returns an empty file.
//! - It does not read all records with more than one time or with a long target of a link.
//!
//! The module therefore reads the headers itself. Then it describes the same content to
//! libarchive as an archive without encryption and without parts, and decrypts the data on
//! demand. libarchive decompresses the data.
//!
//! The module follows these descriptions of the formats:
//!
//! - RAR 5: The technical note of the format, <https://www.rarlab.com/technote.htm>. It
//!   describes the headers and the encryption records.
//! - RAR 4: The Python library rarfile, <https://github.com/markokr/rarfile> (ISC). It describes
//!   the headers, and the calculation of the keys with the change of a long password.
//! - Both: The Go library rardecode, <https://github.com/nwaples/rardecode> (BSD-2-Clause). It
//!   describes the value that proves a password, the changed checksums of RAR 5, and the blocks
//!   of compressed data.

mod data;
mod decoder;
mod keys;
mod rar4;
mod rar5;
mod scan;

use std::ops::Range;

pub(super) use decoder::list;
use keys::{Iv, KeyParameters};

/// The content of an archive.
#[derive(Debug)]
struct Layout {
    version: Version,
    items: Vec<Item>,
    /// The reason why the list is incomplete.
    damage: Option<String>,
    /// The first encrypted header, if the archive hides the names. It proves a password.
    hidden: Option<HiddenHeader>,
}

/// The version of the format. The versions share only the start of the signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Version {
    /// RAR 1.5 to RAR 4.
    Rar4,
    /// RAR 5 and later versions.
    Rar5,
}

/// The position of the first encrypted header.
#[derive(Clone, Copy, Debug)]
struct HiddenHeader {
    position: u64,
    /// The parameters of RAR 5. In RAR 4, they stand before each header.
    parameters: Option<KeyParameters>,
}

/// A file, a folder, or a link.
#[derive(Debug)]
struct Item {
    header: Header,
    /// The size of the content in bytes.
    size: u64,
    /// Whether the archive contains the content without a compression.
    is_stored: bool,
    /// Whether the decompression needs the content of the files before this one.
    is_solid: bool,
    /// The positions of the stored data. Each part of an archive can contain some of it.
    data: Vec<Range<u64>>,
    /// Whether the archive contains all data.
    is_complete: bool,
    lock: Option<Lock>,
    checksums: Checksums,
    /// Whether libarchive did not find the target of a link. It returns an empty file instead.
    is_lost_link: bool,
}

/// The fields of a header that libarchive needs.
#[derive(Debug)]
enum Header {
    Rar4(rar4::FileHeader),
    Rar5(rar5::FileHeader),
}

/// The encryption of an item.
#[derive(Clone, Copy, Debug)]
struct Lock {
    parameters: KeyParameters,
    /// The first value of CBC. In RAR 4, it comes from the password.
    iv: Option<Iv>,
}

/// The checksums of the content.
#[derive(Debug, Default)]
struct Checksums {
    crc: Option<u32>,
    /// The hash BLAKE2sp.
    hash: Option<[u8; 32]>,
    /// The parameters of the key that changed the checksums.
    key: Option<KeyParameters>,
}

impl Header {
    /// Returns the stored bytes of the name.
    fn name(&self) -> &[u8] {
        match self {
            Self::Rar4(header) => &header.name,
            Self::Rar5(header) => &header.name,
        }
    }

    /// Returns the number of bytes that the header needs in the memory.
    fn length(&self) -> usize {
        match self {
            Self::Rar4(header) => header.name.len() + header.extended_time.len(),
            Self::Rar5(header) => header.name.len() + header.records.len(),
        }
    }
}

impl Layout {
    /// Returns the first compressed item whose content a compressed item needs.
    fn group_start(&self, index: usize) -> usize {
        let items = &self.items;
        let is_first = |index: &usize| items[*index].is_compressed() && !items[*index].is_solid;
        let first = (0..=index).rev().find(is_first);
        first
            .or_else(|| (0..=index).find(|index| items[*index].is_compressed()))
            .unwrap_or(index)
    }
}

impl Item {
    /// Returns the size of the data in the archive.
    fn stored_size(&self) -> u64 {
        data::length(&self.data)
    }

    /// Returns whether the item has no content, so it needs no password.
    fn is_empty(&self) -> bool {
        self.size == 0 || self.stored_size() == 0
    }

    /// Returns the reason why no password can open the item.
    fn problem(&self) -> Option<&'static str> {
        let is_block = self.stored_size().is_multiple_of(keys::BLOCK_SIZE as u64);
        if self.is_lost_link {
            Some("the target of the link is invalid")
        } else if !self.is_complete {
            Some("the archive does not contain all data")
        } else if self.lock.is_some() && !self.is_empty() && !is_block {
            Some("the size of the encrypted data is invalid")
        } else {
            None
        }
    }

    /// Returns whether the right content proves the password.
    fn proves_password(&self) -> bool {
        let has_checksum = self.checksums.crc.is_some() || self.checksums.hash.is_some();
        self.lock.is_some() && !self.is_empty() && has_checksum && self.link().is_none()
    }

    /// Returns the type of a link of RAR 5. In RAR 4, the data is the target of a link.
    fn link(&self) -> Option<rar5::Link> {
        match &self.header {
            Header::Rar4(_) => None,
            Header::Rar5(header) => header.link,
        }
    }

    /// Returns whether libarchive must decompress the item.
    fn is_compressed(&self) -> bool {
        !self.is_stored && self.stored_size() > 0
    }
}
