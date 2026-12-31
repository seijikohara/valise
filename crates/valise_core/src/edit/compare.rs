//! Compares the copied data of a changed archive with the data of the old one.
//!
//! The comparison needs no decoder, so an archive with an unsupported method or with damaged
//! data can change, too. The copy is then as good as the original.

use std::io::{self, Read, Write};

use flate2::Crc;

use crate::{
    Archive, Control, Error, archive::BUFFER_SIZE, control::Meter, format::read_fully,
    volumes::VolumeReader,
};

/// Compares two archives, and reports the progress.
pub struct Comparison<'a> {
    pub old: &'a Archive,
    pub new: &'a Archive,
    pub control: &'a Control,
    meter: Meter,
    /// The size of the compared data without its compression, in bytes.
    size: u64,
}

impl<'a> Comparison<'a> {
    pub fn new(old: &'a Archive, new: &'a Archive, control: &'a Control) -> Self {
        Self {
            old,
            new,
            control,
            meter: Meter::new(control, None, None),
            size: 0,
        }
    }

    /// Returns the size of the compared data without its compression, in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Returns readers for the files of both archives.
    pub fn readers(&self) -> (VolumeReader, VolumeReader) {
        (
            self.old.volumes().reader(self.control),
            self.new.volumes().reader(self.control),
        )
    }

    /// Returns whether both readers continue with the same `length` bytes. `size` is the size
    /// of the data without its compression.
    pub fn is_same(
        &mut self,
        old: &mut impl Read,
        new: &mut impl Read,
        length: u64,
        size: u64,
    ) -> Result<bool, Error> {
        let (mut left, mut right) = (vec![0; BUFFER_SIZE], vec![0; BUFFER_SIZE]);
        let mut position = 0;
        while position < length {
            let limit = usize::try_from(length - position)
                .unwrap_or(usize::MAX)
                .min(BUFFER_SIZE);
            let count = read_fully(old, &mut left[..limit])
                .map_err(|error| self.old.volumes().read_error(self.control, error))?;
            read_fully(new, &mut right[..limit])
                .and_then(|other| match other == count && count == limit {
                    true => Ok(()),
                    false => Err(io::ErrorKind::UnexpectedEof.into()),
                })
                .map_err(|error| self.new.volumes().read_error(self.control, error))?;
            if left[..limit] != right[..limit] {
                return Ok(false);
            }
            let before = share(position, length, size);
            position += limit as u64;
            self.count(share(position, length, size) - before)?;
        }
        if length == 0 {
            self.count(size)?;
        }
        Ok(true)
    }

    fn count(&mut self, size: u64) -> Result<(), Error> {
        self.size += size;
        self.meter
            .advance(usize::try_from(size).unwrap_or(usize::MAX))
    }
}

/// Returns the part of `size` that belongs to the first `position` bytes of `length`.
fn share(position: u64, length: u64, size: u64) -> u64 {
    let share = u128::from(size) * u128::from(position) / u128::from(length);
    u64::try_from(share).expect("the share is not larger than the size")
}

/// Returns the error about a copy with other data.
pub fn different(item: String) -> Error {
    Error::NotSaved {
        item: Some(item),
        reason: "The copied data is different.".to_owned(),
    }
}

/// The length and the checksum of some data.
#[derive(Default)]
pub struct Digest {
    length: u64,
    checksum: Crc,
}

impl Digest {
    pub fn update(&mut self, data: &[u8]) {
        self.length += data.len() as u64;
        self.checksum.update(data);
    }
}

impl PartialEq for Digest {
    fn eq(&self, other: &Self) -> bool {
        (self.length, self.checksum.sum()) == (other.length, other.checksum.sum())
    }
}

/// Writes data to another output, and calculates its [`Digest`].
pub struct DigestWriter<W> {
    pub output: W,
    pub digest: Digest,
}

impl<W: Write> DigestWriter<W> {
    pub fn new(output: W) -> Self {
        Self {
            output,
            digest: Digest::default(),
        }
    }
}

impl<W: Write> Write for DigestWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = self.output.write(data)?;
        self.digest.update(&data[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
