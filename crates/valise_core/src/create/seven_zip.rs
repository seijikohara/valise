//! Writes 7z archives.

use std::{
    io::{self, Seek, Write},
    thread::available_parallelism,
};

use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, NtTime, Password, SourceReader as EntryReader,
    encoder_options::{AesEncoderOptions, Lzma2Options},
};

use super::{Job, Level, Source, SourceKind};
use crate::{
    Error,
    format::{TYPE_FILE, TYPE_FOLDER, TYPE_SYMLINK, seven_zip::ATTRIBUTE_UNIX, to_windows_time},
};

/// The largest size of a block with more than one file, in bytes. A larger block is
/// smaller in the archive, but a preview must decompress all files before it.
const BLOCK_SIZE: u64 = 256 << 20;
/// The size of the data for one thread. The encoder increases it to the size of the
/// dictionary.
const CHUNK_SIZE: u64 = 16 << 20;
/// The largest number of threads for the level "Best". Each one needs about 370 MB.
const MAXIMUM_BEST_THREADS: u32 = 4;
/// The attributes of MS-DOS for a folder and for a file.
const ATTRIBUTE_FOLDER: u32 = 0x10;
const ATTRIBUTE_ARCHIVE: u32 = 0x20;

/// Writes an archive, and returns the output.
pub fn write<W: Write + Seek>(job: &Job<'_>, output: W) -> Result<W, Error> {
    let mut writer = start(job, output)?;
    add(job, &mut writer)?;
    writer.finish().map_err(|error| job.fail(error))
}

/// Starts an archive with the encryption and the compression of the options.
pub fn start<W: Write + Seek>(job: &Job<'_>, output: W) -> Result<ArchiveWriter<W>, Error> {
    let mut writer = ArchiveWriter::new(output).map_err(|error| to_error(job, error))?;
    let password = job.options.password();
    let mut methods = Vec::new();
    if let Some(password) = password {
        methods.push(AesEncoderOptions::new(Password::from(password)).into());
    }
    methods.push(compression(job).into());
    writer.set_content_methods(methods);
    writer.set_encrypt_header(password.is_some() && job.options.encrypts_names);
    Ok(writer)
}

/// Adds all items to an archive.
pub fn add<W: Write + Seek>(job: &Job<'_>, writer: &mut ArchiveWriter<W>) -> Result<(), Error> {
    let to_error = |error| to_error(job, error);
    let mut rest = job.sources;
    while !rest.is_empty() {
        let (block, others) = rest.split_at(block_length(rest));
        rest = others;
        let (with_data, empty): (Vec<&Source>, Vec<&Source>) =
            block.iter().partition(|source| source.size() > 0);
        for source in empty {
            if source.kind != SourceKind::Folder {
                io::copy(&mut job.reader(source), &mut io::sink())
                    .map_err(|error| job.fail(error))?;
            }
            writer
                .push_archive_entry(entry(source), None::<io::Empty>)
                .map_err(to_error)?;
        }
        if with_data.is_empty() {
            continue;
        }
        let entries = with_data.iter().map(|source| entry(source)).collect();
        let readers = with_data
            .iter()
            .map(|source| EntryReader::new(job.reader(source)))
            .collect();
        writer
            .push_archive_entries(entries, readers)
            .map_err(to_error)?;
    }
    Ok(())
}

fn compression(job: &Job<'_>) -> Lzma2Options {
    let threads =
        available_parallelism().map_or(1, |count| u32::try_from(count.get()).unwrap_or(u32::MAX));
    let (level, threads) = match job.options.level {
        Level::Fast => (1, threads),
        Level::Normal => (6, threads),
        Level::Best => (8, threads.min(MAXIMUM_BEST_THREADS)),
    };
    let mut options = Lzma2Options::from_level_mt(level, threads, CHUNK_SIZE);
    options.set_cancellation(job.control.flag());
    options
}

/// Returns the number of items for the next block.
fn block_length(sources: &[Source]) -> usize {
    let mut size = 0_u64;
    let length = sources
        .iter()
        .take_while(|source| {
            size = size.saturating_add(source.size());
            size <= BLOCK_SIZE
        })
        .count();
    length.max(1)
}

fn entry(source: &Source) -> ArchiveEntry {
    let (kind, attribute) = match source.kind {
        SourceKind::File { .. } => (TYPE_FILE, ATTRIBUTE_ARCHIVE),
        SourceKind::Folder => (TYPE_FOLDER, ATTRIBUTE_FOLDER),
        SourceKind::Symlink(_) => (TYPE_SYMLINK, ATTRIBUTE_ARCHIVE),
    };
    let mode = kind | u32::from(source.mode);
    ArchiveEntry {
        name: source.name.clone(),
        has_stream: source.size() > 0,
        is_directory: source.kind == SourceKind::Folder,
        has_last_modified_date: true,
        last_modified_date: NtTime::new(to_windows_time(source.modified)),
        has_windows_attributes: true,
        windows_attributes: mode << 16 | ATTRIBUTE_UNIX | attribute,
        ..ArchiveEntry::default()
    }
}

pub fn to_error(job: &Job<'_>, error: sevenz_rust2::Error) -> Error {
    job.fail(match error {
        sevenz_rust2::Error::Io(error, _) => error,
        error => io::Error::other(error.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_has_a_limit() {
        let source = |size| Source {
            path: "a".into(),
            name: "a".to_owned(),
            kind: SourceKind::File { size },
            modified: jiff::Timestamp::UNIX_EPOCH,
            mode: 0o644,
        };
        let length = |sizes: &[u64]| {
            let sources: Vec<Source> = sizes.iter().copied().map(source).collect();
            block_length(&sources)
        };
        assert_eq!(length(&[1, 2, 3]), 3);
        assert_eq!(length(&[BLOCK_SIZE - 1, 1, 1]), 2);
        // A large file has its own block.
        assert_eq!(length(&[BLOCK_SIZE + 1, 1]), 1);
        assert_eq!(length(&[1, BLOCK_SIZE]), 1);
    }
}
