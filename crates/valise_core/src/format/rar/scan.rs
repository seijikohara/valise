//! Reads the headers of all parts of an archive.

use std::{
    io::{self, BufReader, Read as _, Seek as _, SeekFrom},
    ops::Range,
};

use super::{
    HiddenHeader, Item, Layout, Version,
    keys::{BLOCK_SIZE, Decryptor, KeyParameters, Keys},
    rar4, rar5,
};
use crate::{
    Control, Error,
    format::MAXIMUM_TEXT,
    tree::MAXIMUM_ENTRIES,
    volumes::{VolumeReader, Volumes},
};

/// The first bytes of an archive and of each of its parts.
const RAR4_SIGNATURE: &[u8] = b"Rar!\x1a\x07\x00";
const RAR5_SIGNATURE: &[u8] = b"Rar!\x1a\x07\x01\x00";
/// The first bytes of a program for Windows, and of a program for Linux. An archive can
/// follow the program that extracts it.
const PROGRAMS: [&[u8]; 2] = [b"MZ", b"\x7fELF"];
/// The largest size of a program before an archive in bytes.
const LONGEST_PROGRAM: u64 = 1 << 20;
/// The largest number of signatures that the module examines in a program. Each one can lead to
/// a header of 2 MB, so a malicious program with many signatures would need too much time.
const MAXIMUM_SIGNATURES: usize = 64;

/// The reason for a header or for data across the end of a part.
const ENDS_TOO_EARLY: &str = "the archive ends too early";

/// A header, and the size of the data after it.
pub(super) struct Block {
    pub content: Content,
    pub data_size: u64,
}

pub(super) enum Content {
    Archive {
        /// Whether all headers after this one are encrypted. Only RAR 4 uses the value.
        hides_names: bool,
    },
    /// All headers after this one are encrypted. Only RAR 5 uses the type.
    Encryption(KeyParameters),
    File(Box<FileBlock>),
    End {
        /// Whether the archive has another part.
        has_next: bool,
    },
    Other,
    /// An encryption that the module does not know.
    Unsupported(Error),
}

/// A part of an item.
pub(super) struct FileBlock {
    /// The item without its data.
    pub item: Item,
    pub continues_before: bool,
    pub continues_after: bool,
}

/// The decrypted bytes of a header.
pub(super) struct HeaderBytes<'a> {
    reader: &'a mut BufReader<VolumeReader>,
    decryptor: Option<Decryptor>,
    pub bytes: Vec<u8>,
}

impl HeaderBytes<'_> {
    /// Reads until at least `length` bytes are available.
    pub fn fill(&mut self, length: usize) -> io::Result<()> {
        let start = self.bytes.len();
        let mut missing = length.saturating_sub(start);
        if self.decryptor.is_some() {
            missing = missing.next_multiple_of(BLOCK_SIZE);
        }
        self.bytes.resize(start + missing, 0);
        self.reader.read_exact(&mut self.bytes[start..])?;
        if let Some(decryptor) = &mut self.decryptor {
            decryptor.decrypt(&mut self.bytes[start..]);
        }
        Ok(())
    }
}

/// Reads single headers.
struct HeaderReader<'a, 'k> {
    volumes: &'a Volumes,
    control: &'a Control,
    keys: &'k Keys<'a>,
    reader: BufReader<VolumeReader>,
}

impl<'a, 'k> HeaderReader<'a, 'k> {
    fn new(volumes: &'a Volumes, control: &'a Control, keys: &'k Keys<'a>) -> Self {
        Self {
            volumes,
            control,
            keys,
            reader: BufReader::new(volumes.reader(control)),
        }
    }

    fn position(&mut self) -> Result<u64, Error> {
        self.reader
            .stream_position()
            .map_err(|error| self.volumes.read_error(self.control, error))
    }

    /// Changes the position, and keeps the buffer if it contains the new position.
    fn seek(&mut self, position: u64) -> Result<(), Error> {
        let current = self.position()?;
        match i64::try_from(i128::from(position) - i128::from(current)) {
            Ok(offset) => self.reader.seek_relative(offset),
            Err(_) => self.reader.seek(SeekFrom::Start(position)).map(|_| ()),
        }
        .map_err(|error| self.volumes.read_error(self.control, error))
    }

    /// Reads at most `length` bytes.
    fn read_start(&mut self, position: u64, length: u64) -> Result<Vec<u8>, Error> {
        self.seek(position)?;
        let mut bytes = Vec::new();
        self.reader
            .by_ref()
            .take(length)
            .read_to_end(&mut bytes)
            .map_err(|error| self.volumes.read_error(self.control, error))?;
        Ok(bytes)
    }

    /// Reads a header, and returns also the position after it. `hidden` describes the
    /// encryption of the header.
    fn read(
        &mut self,
        version: Version,
        position: u64,
        hidden: Option<&HiddenHeader>,
    ) -> Result<(Block, u64), Error> {
        self.seek(position)?;
        let read_error = |error| self.volumes.read_error(self.control, error);
        let decryptor = match hidden {
            None => None,
            // The salt or the first value of CBC stands before each header.
            Some(HiddenHeader {
                parameters: None, ..
            }) => {
                let mut salt = [0; _];
                self.reader.read_exact(&mut salt).map_err(read_error)?;
                let (key, _) = self.keys.get(&KeyParameters::Rar4 { salt })?;
                Some(key.decryptor(&key.iv.unwrap_or_default()))
            }
            Some(HiddenHeader {
                parameters: Some(parameters),
                ..
            }) => {
                let (key, _) = self.keys.get(parameters)?;
                let mut iv = [0; _];
                self.reader.read_exact(&mut iv).map_err(read_error)?;
                Some(key.decryptor(&iv))
            }
        };
        let mut header = HeaderBytes {
            reader: &mut self.reader,
            decryptor,
            bytes: Vec::new(),
        };
        let block = match version {
            Version::Rar4 => rar4::read_block(&mut header),
            Version::Rar5 => rar5::read_block(&mut header),
        };
        let block = block
            .map_err(read_error)?
            .ok_or_else(|| Error::damaged("a header of the archive is invalid"))?;
        Ok((block, self.position()?))
    }

    /// Finds the signature. Returns the version, and the position after the signature.
    fn find_start(&mut self) -> Result<Option<(Version, u64)>, Error> {
        let start = self.read_start(0, RAR5_SIGNATURE.len() as u64)?;
        if let Some(found) = signature(&start) {
            return Ok(Some(found));
        }
        if !PROGRAMS.iter().any(|program| start.starts_with(program)) {
            return Ok(None);
        }
        let program = self.read_start(0, LONGEST_PROGRAM + RAR5_SIGNATURE.len() as u64)?;
        // The program itself can contain the signature, too.
        let found = (0..program.len()).filter_map(|offset| {
            let (version, length) = signature(&program[offset..])?;
            Some((version, offset as u64 + length))
        });
        for (version, position) in found.take(MAXIMUM_SIGNATURES) {
            match self.read(version, position, None) {
                Ok((block, _)) => match block.content {
                    Content::Archive { .. } | Content::Encryption(_) | Content::Unsupported(_) => {
                        return Ok(Some((version, position)));
                    }
                    _ => {}
                },
                Err(Error::Damaged { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Returns the positions of the headers in each part of the archive.
    fn parts(&mut self, version: Version, first: u64) -> Result<Vec<Range<u64>>, Error> {
        let mut parts = Vec::new();
        let mut position = first;
        for start in self.volumes.starts().into_iter().skip(1) {
            let bytes = self.read_start(start, RAR5_SIGNATURE.len() as u64)?;
            // A program can also split a file without a new signature in each part.
            if let Some((found, length)) = signature(&bytes)
                && found == version
            {
                parts.push(position..start);
                position = start + length;
            }
        }
        parts.push(position..self.volumes.length());
        Ok(parts)
    }
}

/// Returns the version of a signature, and the length of the signature.
fn signature(bytes: &[u8]) -> Option<(Version, u64)> {
    [
        (Version::Rar4, RAR4_SIGNATURE),
        (Version::Rar5, RAR5_SIGNATURE),
    ]
    .into_iter()
    .find(|(_, signature)| bytes.starts_with(signature))
    .map(|(version, signature)| (version, signature.len() as u64))
}

/// Collects the items of an archive.
struct Scan<'a, 'k> {
    headers: HeaderReader<'a, 'k>,
    layout: Layout,
    /// The number of file headers.
    files: usize,
    /// The number of bytes that are still free for names and records.
    free_text: usize,
    /// Whether the last item continues in the next part.
    is_open: bool,
}

/// Reads the headers of an archive. Returns `None` for a file that is not a RAR archive, and for a
/// damaged archive without encryption. libarchive reads the start of such an archive itself.
pub(super) fn scan<'a>(
    volumes: &'a Volumes,
    control: &'a Control,
    keys: &Keys<'a>,
) -> Result<Option<Layout>, Error> {
    let mut headers = HeaderReader::new(volumes, control, keys);
    let Some((version, first)) = headers.find_start()? else {
        return Ok(None);
    };
    let parts = headers.parts(version, first)?;
    let mut scan = Scan {
        headers,
        layout: Layout {
            version,
            items: Vec::new(),
            damage: None,
            hidden: None,
        },
        files: 0,
        free_text: MAXIMUM_TEXT,
        is_open: false,
    };
    let mut has_next = false;
    for part in parts {
        match scan.read_part(&part) {
            Ok(value) => has_next = value,
            Err(Error::Damaged { reason, .. }) => {
                scan.layout.damage.get_or_insert(reason);
                has_next = false;
                break;
            }
            Err(error) => return Err(error),
        }
    }
    let mut layout = scan.layout;
    if has_next {
        layout
            .damage
            .get_or_insert_with(|| "the next part of the archive is missing".to_owned());
    }
    let is_encrypted =
        layout.hidden.is_some() || layout.items.iter().any(|item| item.lock.is_some());
    let is_readable = is_encrypted || (layout.damage.is_none() && !layout.items.is_empty());
    Ok(is_readable.then_some(layout))
}

/// Checks the password of an archive with encrypted names.
pub(super) fn check_password<'a>(
    volumes: &'a Volumes,
    control: &'a Control,
    keys: &Keys<'a>,
    version: Version,
    hidden: &HiddenHeader,
) -> Result<(), Error> {
    HeaderReader::new(volumes, control, keys)
        .read(version, hidden.position, Some(hidden))
        .map(|_| ())
        .map_err(|error| hidden.explain(error))
}

impl HiddenHeader {
    /// Returns the reason why the first encrypted header is not readable. A wrong password
    /// results in an invalid header unless other bytes of the archive prove the password.
    fn explain(&self, error: Error) -> Error {
        let is_proven = matches!(
            self.parameters,
            Some(KeyParameters::Rar5 { check: Some(_), .. })
        );
        match error {
            Error::Damaged { .. } if !is_proven => Error::WrongPassword,
            error => error,
        }
    }
}

impl Scan<'_, '_> {
    /// Reads the headers of a part. Returns whether another part follows.
    fn read_part(&mut self, part: &Range<u64>) -> Result<bool, Error> {
        let mut position = part.start;
        let mut hidden: Option<HiddenHeader> = None;
        while position < part.end {
            self.headers.control.check()?;
            let result = self
                .headers
                .read(self.layout.version, position, hidden.as_ref());
            let (block, next) = match hidden {
                // The first encrypted header proves the password.
                Some(header) if self.layout.hidden.is_none() => {
                    let found = result.map_err(|error| header.explain(error))?;
                    self.layout.hidden = Some(header);
                    found
                }
                _ => result?,
            };
            if next > part.end {
                return Err(Error::damaged(ENDS_TOO_EARLY));
            }
            hidden = match block.content {
                Content::Archive { hides_names: true } => Some(HiddenHeader {
                    position: next,
                    parameters: None,
                }),
                Content::Encryption(parameters) => Some(HiddenHeader {
                    position: next,
                    parameters: Some(parameters),
                }),
                Content::File(file) => {
                    let data = next..next.saturating_add(block.data_size);
                    self.add(*file, data, part.end)?;
                    hidden
                }
                Content::End { has_next } => return Ok(has_next),
                Content::Unsupported(error) => return Err(error),
                Content::Archive { hides_names: false } | Content::Other => hidden,
            };
            position = next
                .checked_add(block.data_size)
                .filter(|position| *position <= part.end)
                .ok_or_else(|| Error::damaged(ENDS_TOO_EARLY))?;
        }
        Ok(false)
    }

    /// Adds a part of an item.
    fn add(&mut self, file: FileBlock, data: Range<u64>, end: u64) -> Result<(), Error> {
        self.files += 1;
        if self.files > MAXIMUM_ENTRIES {
            return Err(Error::TooManyItems);
        }
        let is_complete = data.end <= end && !file.continues_after;
        let data = data.start..data.end.min(end);
        let was_open = std::mem::replace(&mut self.is_open, file.continues_after);
        let mut item = file.item;
        if file.continues_before {
            // The checksums of the last part concern the whole content.
            match self.layout.items.last_mut() {
                Some(last) if was_open && last.header.name() == item.header.name() => {
                    last.data.push(data);
                    last.checksums = item.checksums;
                    last.is_complete = is_complete;
                }
                _ => {
                    let reason = "the start of an item is missing";
                    self.layout.damage.get_or_insert(reason.to_owned());
                }
            }
            return Ok(());
        }
        self.free_text = self
            .free_text
            .checked_sub(item.header.length())
            .ok_or(Error::TooMuchText)?;
        item.data = vec![data];
        item.is_complete = is_complete;
        self.layout.items.push(item);
        Ok(())
    }
}
