//! Reads the data of an item, and decrypts it.

use std::{
    cell::RefCell,
    io::{self, Read, Seek as _, SeekFrom},
    ops::Range,
    rc::Rc,
};

use super::keys::{BLOCK_SIZE, Decryptor, Iv, Key};
use crate::{format::read_fully, volumes::VolumeReader};

/// The size of the buffer with decrypted data in bytes.
const BUFFER_SIZE: usize = 256 * 1024;

/// The flag of the last block of compressed data in a file of RAR 5, and the constant in the
/// checksum of a block.
const LAST_BLOCK: u8 = 0x40;
const BLOCK_CHECKSUM: u8 = 0x5a;
/// The largest number of bytes before the compressed data of a block: The flags, the checksum,
/// and the size.
const LONGEST_BLOCK_HEADER: usize = 5;

/// The files of an archive. More than one reader can use them.
#[derive(Clone)]
pub(super) struct Source(Rc<RefCell<VolumeReader>>);

impl Source {
    pub fn new(reader: VolumeReader) -> Self {
        Self(Rc::new(RefCell::new(reader)))
    }

    fn read_at(&self, position: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let mut reader = self.0.borrow_mut();
        reader.seek(SeekFrom::Start(position))?;
        read_fully(&mut *reader, buffer)
    }
}

/// The key and the first value of CBC for encrypted data.
pub(super) type Unlocked = (Rc<Key>, Iv);

/// The data of an item. A split archive contains it in several parts, and the encryption
/// continues from one part to the next.
#[derive(Clone)]
pub(super) struct ItemData<'a> {
    source: Source,
    parts: &'a [Range<u64>],
    /// The position after each part in the data of the item. An item can have many parts, so a
    /// read finds its part with a binary search.
    ends: Rc<[u64]>,
    lock: Option<Unlocked>,
}

impl<'a> ItemData<'a> {
    pub fn new(source: Source, parts: &'a [Range<u64>], lock: Option<Unlocked>) -> Self {
        let ends = parts.iter().scan(0, |end, part| {
            *end += part.end - part.start;
            Some(*end)
        });
        Self {
            source,
            parts,
            ends: ends.collect(),
            lock,
        }
    }

    /// Returns the size of the data with the padding of the encryption.
    pub fn length(&self) -> u64 {
        self.ends.last().copied().unwrap_or_default()
    }

    /// Reads from the start to the end.
    pub fn into_reader(self) -> ItemReader<'a> {
        ItemReader {
            decryptor: self.lock.as_ref().map(|(key, iv)| key.decryptor(iv)),
            data: self,
            position: 0,
            buffer: Vec::new(),
            ready: 0..0,
        }
    }

    /// Reads stored bytes until the buffer is full or the data ends.
    fn read_stored(&self, mut offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let first = self.ends.partition_point(|end| *end <= offset);
        let mut count = 0;
        for (part, end) in self.parts[first..].iter().zip(&self.ends[first..]) {
            let length = end - offset;
            let rest = &mut buffer[count..];
            let limit = usize::try_from(length).map_or(rest.len(), |n| n.min(rest.len()));
            let found = self.source.read_at(part.end - length, &mut rest[..limit])?;
            count += found;
            if found < limit {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if count == buffer.len() {
                break;
            }
            offset = *end;
        }
        Ok(count)
    }

    /// Reads and decrypts a few bytes at any position. Returns fewer bytes at the end.
    fn read_at<const SIZE: usize>(&self, offset: u64) -> io::Result<Vec<u8>> {
        let Some((key, iv)) = &self.lock else {
            let mut bytes = vec![0; SIZE];
            let count = self.read_stored(offset, &mut bytes)?;
            bytes.truncate(count);
            return Ok(bytes);
        };
        let block = BLOCK_SIZE as u64;
        let start = offset - offset % block;
        let skipped = usize::try_from(offset % block).expect("a block is small");
        // CBC needs the encrypted block before the first one.
        let mut iv = *iv;
        if let Some(before) = start.checked_sub(block) {
            self.read_stored(before, &mut iv)?;
        }
        let mut bytes = vec![0; (skipped + SIZE).next_multiple_of(BLOCK_SIZE)];
        let count = self.read_stored(start, &mut bytes)?;
        bytes.truncate(count - count % BLOCK_SIZE);
        key.decryptor(&iv).decrypt(&mut bytes);
        bytes.truncate(skipped + SIZE);
        bytes.drain(..skipped.min(bytes.len()));
        Ok(bytes)
    }

    /// Finds the end of the compressed data of RAR 5 without the padding of the encryption.
    /// The data consists of blocks, and each one starts with its size. Returns `None` for
    /// invalid data.
    pub fn compressed_length(&self) -> io::Result<Option<u64>> {
        let mut offset = 0;
        loop {
            let header = self.read_at::<LONGEST_BLOCK_HEADER>(offset)?;
            let [flags, checksum, sizes @ ..] = header.as_slice() else {
                return Ok(None);
            };
            let count = usize::from(flags >> 3 & 3) + 1;
            let Some(sizes) = sizes.get(..count) else {
                return Ok(None);
            };
            let found = sizes.iter().fold(BLOCK_CHECKSUM ^ flags, |sum, n| sum ^ n);
            if found != *checksum {
                return Ok(None);
            }
            let size = sizes
                .iter()
                .rev()
                .fold(0, |size, byte| size << 8 | u64::from(*byte));
            offset += 2 + count as u64 + size;
            if offset > self.length() {
                return Ok(None);
            }
            if flags & LAST_BLOCK != 0 {
                return Ok(Some(offset));
            }
        }
    }
}

/// Returns the size of all parts.
pub(super) fn length(parts: &[Range<u64>]) -> u64 {
    parts.iter().map(|part| part.end - part.start).sum()
}

/// Reads the data of an item from the start to the end.
pub(super) struct ItemReader<'a> {
    data: ItemData<'a>,
    decryptor: Option<Decryptor>,
    /// The position of the next stored byte.
    position: u64,
    buffer: Vec<u8>,
    /// The decrypted bytes in the buffer that the caller did not read yet.
    ready: Range<usize>,
}

impl Read for ItemReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(decryptor) = &mut self.decryptor else {
            let count = self.data.read_stored(self.position, buffer)?;
            self.position += count as u64;
            return Ok(count);
        };
        if self.ready.is_empty() {
            let rest = self.data.length() - self.position;
            let size = usize::try_from(rest).map_or(BUFFER_SIZE, |rest| rest.min(BUFFER_SIZE));
            self.buffer.resize(size, 0);
            let count = self.data.read_stored(self.position, &mut self.buffer)?;
            let whole = count - count % BLOCK_SIZE;
            if whole < count {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the size of the encrypted data is invalid",
                ));
            }
            decryptor.decrypt(&mut self.buffer);
            self.position += count as u64;
            self.ready = 0..count;
        }
        let count = self.ready.len().min(buffer.len());
        let ready = self.ready.start..self.ready.start + count;
        buffer[..count].copy_from_slice(&self.buffer[ready]);
        self.ready.start += count;
        Ok(count)
    }
}
