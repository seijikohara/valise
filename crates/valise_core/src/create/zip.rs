//! Writes ZIP archives.

use std::{
    io::{self, Seek, Write},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread::{self, available_parallelism},
};

use jiff::{Timestamp, tz::TimeZone};
use zip::{
    AesMode, CompressionMethod, DateTime, ZipWriter,
    result::ZipError,
    write::{FullFileOptions, PreparedZipFile, ZipFileBuilder},
};

use super::{Job, Level, Source, SourceKind, open, read_some};
use crate::{Control, Error, archive::BUFFER_SIZE};

/// The largest file that a thread compresses in the memory, in bytes.
const SMALL_FILE: u64 = 16 << 20;
/// The largest size of the files that all threads compress before the next write,
/// in bytes.
const BATCH_SIZE: u64 = 128 << 20;
/// Files with this size need the ZIP64 format. The limit is 4 GiB, and compressed
/// data can be a little larger than the file.
const LARGE_FILE: u64 = 4_000_000_000;

/// Writes an archive, and returns the output.
pub fn write<W: Write + Seek>(job: &Job<'_>, output: W) -> Result<W, Error> {
    let mut writer = ZipWriter::new(output);
    add(job, &mut writer)?;
    writer.finish().map_err(|error| to_error(job, error))
}

/// Adds all items to an archive.
pub fn add<W: Write + Seek>(job: &Job<'_>, writer: &mut ZipWriter<W>) -> Result<(), Error> {
    let mut rest = job.sources;
    while !rest.is_empty() {
        // The crate can encrypt only in one thread.
        let length = match job.options.password() {
            Some(_) => 0,
            None => batch_length(rest),
        };
        if length > 0 {
            let (batch, others) = rest.split_at(length);
            rest = others;
            write_batch(job, writer, batch)?;
        } else {
            write_one(job, writer, &rest[0])?;
            rest = &rest[1..];
        }
    }
    Ok(())
}

/// Returns the number of small files at the start.
fn batch_length(sources: &[Source]) -> usize {
    let mut size = 0;
    let is_in_batch = |source: &&Source| {
        size += source.size();
        matches!(source.kind, SourceKind::File { size } if size <= SMALL_FILE) && size <= BATCH_SIZE
    };
    sources.iter().take_while(is_in_batch).count()
}

/// Compresses files with all threads, and writes them in their order.
fn write_batch<W: Write + Seek>(
    job: &Job<'_>,
    writer: &mut ZipWriter<W>,
    batch: &[Source],
) -> Result<(), Error> {
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Result<PreparedZipFile, Error>>>> =
        batch.iter().map(|_| Mutex::new(None)).collect();
    let (level, control) = (job.options.level, job.control);
    let work = || {
        let mut buffer = vec![0; BUFFER_SIZE];
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(source) = batch.get(index) else {
                break;
            };
            let result = compress(source, level, &mut buffer, control);
            if result.is_err() {
                next.store(batch.len(), Ordering::Relaxed);
            }
            *results[index]
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(result);
        }
    };
    let threads = available_parallelism()
        .map_or(1, usize::from)
        .min(batch.len());
    thread::scope(|scope| {
        for _ in 1..threads {
            scope.spawn(work);
        }
        work();
    });
    let mut results: Vec<_> = results
        .into_iter()
        .map(|result| result.into_inner().unwrap_or_else(PoisonError::into_inner))
        .collect();
    // An error leaves the later files without a result.
    if let Some(index) = results
        .iter()
        .position(|result| matches!(result, Some(Err(_))))
        && let Some(Err(error)) = results.swap_remove(index)
    {
        return Err(error);
    }
    let mut meter = job.meter.borrow_mut();
    for (source, file) in batch.iter().zip(results.into_iter().flatten().flatten()) {
        meter.start_item(|| source.name.clone())?;
        meter.advance(usize::try_from(file.uncompressed_size()).unwrap_or(usize::MAX))?;
        writer
            .add_prepared_file(file)
            .map_err(|error| to_error(job, error))?;
        meter.finish_item();
    }
    Ok(())
}

/// Compresses a file in the memory.
fn compress(
    source: &Source,
    level: Level,
    buffer: &mut [u8],
    control: &Control,
) -> Result<PreparedZipFile, Error> {
    let to_error = |error: ZipError| Error::file(&source.path)(error.into());
    let mut builder =
        ZipFileBuilder::new(&source.name, options(source, level)?).map_err(to_error)?;
    let mut data = open(source)?;
    let mut rest = usize::try_from(source.size()).unwrap_or(usize::MAX);
    while rest > 0 {
        control.check()?;
        let limit = rest.min(buffer.len());
        let count = read_some(source, &mut data, &mut buffer[..limit])?;
        builder
            .write_all(&buffer[..count])
            .map_err(Error::file(&source.path))?;
        rest -= count;
    }
    builder.finish().map_err(to_error)
}

/// Writes an item without other threads.
fn write_one<W: Write + Seek>(
    job: &Job<'_>,
    writer: &mut ZipWriter<W>,
    source: &Source,
) -> Result<(), Error> {
    let to_error = |error| to_error(job, error);
    let mut options = options(source, job.options.level)?;
    if source.kind == SourceKind::Folder {
        return writer
            .add_directory(source.name.as_str(), options)
            .map_err(to_error);
    }
    let mut reader = job.reader(source);
    // Many programs cannot read an encrypted link. ZIP shows all names without the
    // password, so the target of a link is not a secret.
    if let SourceKind::Symlink(target) = &source.kind {
        io::copy(&mut reader, &mut io::sink()).map_err(|error| job.fail(error))?;
        return writer
            .add_symlink(source.name.as_str(), target.as_str(), options)
            .map_err(to_error);
    }
    if let Some(password) = job.options.password() {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    writer
        .start_file(source.name.as_str(), options)
        .map_err(to_error)?;
    io::copy(&mut reader, writer)
        .map(|_| ())
        .map_err(|error| job.fail(error))
}

fn options(source: &Source, level: Level) -> Result<FullFileOptions<'static, 'static>, Error> {
    let level = match level {
        Level::Fast => 1,
        Level::Normal => 6,
        Level::Best => 9,
    };
    let options = FullFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(level))
        .unix_permissions(source.mode.into())
        .large_file(source.size() >= LARGE_FILE)
        .last_modified_time(dos_time(source.modified));
    // Without the exact time, the reader depends on the time zone.
    match u32::try_from(source.modified.as_second()) {
        Ok(seconds) => options
            .with_extended_timestamp(Some(seconds), None, None)
            .map_err(|error| Error::file(&source.path)(error.into())),
        Err(_) => Ok(options),
    }
}

/// Converts a time to the format of MS-DOS, which has no time zone. The range starts
/// in 1980.
fn dos_time(time: Timestamp) -> DateTime {
    let time = TimeZone::system().to_datetime(time);
    let part = |value: i8| u8::try_from(value).unwrap_or_default();
    u16::try_from(time.year())
        .ok()
        .and_then(|year| {
            DateTime::from_date_and_time(
                year,
                part(time.month()),
                part(time.day()),
                part(time.hour()),
                part(time.minute()),
                part(time.second()),
            )
            .ok()
        })
        .unwrap_or_default()
}

pub fn to_error(job: &Job<'_>, error: ZipError) -> Error {
    job.fail(error.into())
}
