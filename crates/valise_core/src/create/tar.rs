//! Writes compressed tar archives.

use std::{
    io::{self, Read as _, Write},
    num::NonZeroU64,
    thread::available_parallelism,
};

use flate2::{Compression, write::GzEncoder};
use lzma_rust2::{XzOptions, XzWriterMt};
use valise_libarchive::{NewEntry, NewKind, Writer};

use super::{CreateFormat, Job, Level, SourceKind};
use crate::{Error, archive::BUFFER_SIZE};

/// The largest number of threads for the level "Best" of xz. Each one needs about
/// 370 MB.
const MAXIMUM_BEST_THREADS: u32 = 4;
/// The size of a block of xz in relation to the dictionary. The program `xz` uses
/// the same number. One thread compresses each block.
const DICTIONARIES_PER_BLOCK: u64 = 3;
/// The smallest size of a block of xz in bytes. Each block starts without a
/// dictionary, so many small ones would make the archive larger.
const SMALLEST_BLOCK: u64 = 4 << 20;

/// Writes an archive in the format of the options, and returns the output.
pub fn write<W: Write>(job: &Job<'_>, output: W) -> Result<W, Error> {
    compress(job, Some(job.options.format), output, |output| {
        let mut writer = Writer::new(output).map_err(|error| to_error(job, error))?;
        add(job, &mut writer)?;
        writer.finish().map_err(|error| to_error(job, error))
    })
}

/// Compresses the data of `write_content` as in the given format, and returns the output.
/// `None` means no compression.
pub fn compress<W: Write>(
    job: &Job<'_>,
    format: Option<CreateFormat>,
    mut output: W,
    write_content: impl FnOnce(&mut dyn Write) -> Result<(), Error>,
) -> Result<W, Error> {
    let level = job.options.level;
    let threads =
        available_parallelism().map_or(1, |count| u32::try_from(count.get()).unwrap_or(u32::MAX));
    let to_error = |error| job.fail(error);
    match format {
        None => {
            write_content(&mut output)?;
            Ok(output)
        }
        Some(CreateFormat::TarZst) => {
            let level = match level {
                Level::Fast => 1,
                Level::Normal => 6,
                Level::Best => 19,
            };
            let mut encoder = zstd::Encoder::new(output, level).map_err(to_error)?;
            encoder
                .include_checksum(true)
                .and_then(|()| encoder.multithread(threads))
                .map_err(to_error)?;
            write_content(&mut encoder)?;
            encoder.finish()
        }
        Some(CreateFormat::TarXz) => {
            let (level, threads) = match level {
                Level::Fast => (1, threads),
                Level::Normal => (6, threads),
                Level::Best => (8, threads.min(MAXIMUM_BEST_THREADS)),
            };
            let mut options = XzOptions::with_preset(level);
            let dictionary = u64::from(options.lzma_options.dict_size);
            let block = (dictionary * DICTIONARIES_PER_BLOCK).max(SMALLEST_BLOCK);
            options.set_block_size(NonZeroU64::new(block));
            let mut encoder = XzWriterMt::new(output, options, threads).map_err(to_error)?;
            encoder
                .set_cancellation(job.control.flag())
                .map_err(to_error)?;
            write_content(&mut encoder)?;
            encoder.finish()
        }
        _ => {
            let level = match level {
                Level::Fast => 1,
                Level::Normal => 6,
                Level::Best => 9,
            };
            // The header contains no time, so the same files result in the same
            // archive.
            let mut encoder = GzEncoder::new(output, Compression::new(level));
            write_content(&mut encoder)?;
            encoder.finish()
        }
    }
    .map_err(to_error)
}

pub fn to_error(job: &Job<'_>, error: valise_libarchive::Error) -> Error {
    match error {
        valise_libarchive::Error::Io(error) => job.fail(error),
        error @ valise_libarchive::Error::Archive { .. } => job.fail(io::Error::other(error)),
    }
}

/// Adds all items to an archive.
pub fn add(job: &Job<'_>, writer: &mut Writer<'_>) -> Result<(), Error> {
    let to_error = |error| to_error(job, error);
    let mut buffer = vec![0; BUFFER_SIZE];
    for source in job.sources {
        let kind = match &source.kind {
            SourceKind::File { size } => NewKind::File(*size),
            SourceKind::Folder => NewKind::Directory,
            SourceKind::Symlink(target) => NewKind::Symlink(target),
        };
        let nanoseconds = source.modified.subsec_nanosecond();
        let entry = NewEntry {
            name: &source.name,
            kind,
            modified: (
                source.modified.as_second(),
                u32::try_from(nanoseconds).unwrap_or_default(),
            ),
            mode: source.mode,
        };
        writer.start(&entry).map_err(to_error)?;
        if source.kind == SourceKind::Folder {
            continue;
        }
        let mut reader = job.reader(source);
        loop {
            let count = reader.read(&mut buffer).map_err(|error| job.fail(error))?;
            if count == 0 {
                break;
            }
            // The header already contains the target of a link.
            if matches!(kind, NewKind::File(_)) {
                writer.write_data(&buffer[..count]).map_err(to_error)?;
            }
        }
    }
    Ok(())
}
