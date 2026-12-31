//! Writes a changed copy of a ZIP archive.

use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

use zip::{ZipArchive, ZipWriter, read::ZipFile, result::ZipError};

use super::{
    compare::{Comparison, different},
    plan::{Outcome, Plan},
};
use crate::{
    Archive, Error,
    create::{
        Job,
        zip::{add, to_error},
    },
    format::zip::{extra_fields, open_raw, open_renamed, to_error as to_read_error},
    tree::RecordKind,
};

/// The flags of an entry that the crate `zip` sets itself: the numbers after the data, and
/// names in UTF-8.
const WRITER_FLAGS: u16 = 1 << 3 | 1 << 11;
/// The positions of the flags in the header before the data, and in the list of the content.
const LOCAL_FLAGS: u64 = 6;
const CENTRAL_FLAGS: u64 = 8;

/// The type of the extra field for the encryption with AES.
const FIELD_AES: u16 = 0x9901;

/// Copies the compressed data of all items that stay, and adds the new items. The copy also
/// contains the encryption, the times, and the comments.
pub fn write<W: Write + Seek>(
    job: &Job<'_>,
    archive: &Archive,
    plan: &Plan<'_>,
    output: W,
) -> Result<W, Error> {
    let to_error = |error| to_error(job, error);
    let mut source = open_raw(archive.volumes(), job.control)?;
    let mut writer = ZipWriter::new(output);
    writer
        .set_raw_comment(source.comment().into())
        .map_err(to_error)?;
    let encoding = archive.current_encoding();
    let mut renamed = Vec::new();
    for (index, record) in plan.records().iter().enumerate() {
        if let Outcome::Rename(name) = plan.outcome(index) {
            // The end of the name marks a folder.
            let end = match record.kind {
                RecordKind::Folder => "/",
                _ => "",
            };
            renamed.push((index, name.decode(encoding) + end));
        }
    }
    let mut renamed_source = open_renamed(archive.volumes(), &renamed, job.control)?;
    let mut position = 0;
    for (index, record) in plan.records().iter().enumerate() {
        let Some(name) = plan.name(index) else {
            continue;
        };
        job.meter
            .borrow_mut()
            .start_item(|| name.decode(encoding))?;
        let file = if let Outcome::Rename(_) = plan.outcome(index) {
            position += 1;
            renamed_source.by_index_raw(position - 1)
        } else {
            source.by_index_raw(index)
        }
        .map_err(to_error)?;
        writer.raw_copy_file(file).map_err(to_error)?;
        job.count(record.size.unwrap_or_default())?;
    }
    add(job, &mut writer)?;
    writer.finish().map_err(to_error)
}

/// Restores the flags of the copied entries. The crate `zip` drops them, but the decoders of
/// some methods need them, and one flag stands for the encryption with certificates.
pub fn restore_flags(
    job: &Job<'_>,
    archive: &Archive,
    plan: &Plan<'_>,
    output: &mut File,
) -> Result<(), Error> {
    let to_error = |error| to_error(job, error);
    let old = open_raw(archive.volumes(), job.control)?.metadata();
    let new = ZipArchive::new(io::BufReader::new(&*output))
        .map_err(to_error)?
        .metadata();
    let mut positions = Vec::new();
    for (index, old_index) in kept(plan).enumerate() {
        let old_flags = old.entry(old_index).map_err(to_error)?.flags().as_u16();
        let entry = new.entry(index).map_err(to_error)?;
        let flags = entry.flags().as_u16();
        let restored = old_flags & !WRITER_FLAGS | flags & WRITER_FLAGS;
        if flags != restored {
            positions.push((entry.header_start() + LOCAL_FLAGS, restored));
            positions.push((entry.central_header_start() + CENTRAL_FLAGS, restored));
        }
    }
    for (position, flags) in positions {
        output
            .seek(SeekFrom::Start(position))
            .and_then(|_| output.write_all(&flags.to_le_bytes()))
            .map_err(|error| job.fail(error))?;
    }
    Ok(())
}

/// Returns the entries that stay. The new archive starts with them in the same order.
fn kept(plan: &Plan<'_>) -> impl Iterator<Item = usize> {
    let records = 0..plan.records().len();
    records.filter(|index| *plan.outcome(*index) != Outcome::Remove)
}

/// Compares the compressed data of the entries that stay. Returns their positions in the new
/// archive.
pub fn compare(comparison: &mut Comparison<'_>, plan: &Plan<'_>) -> Result<HashSet<usize>, Error> {
    let control = comparison.control;
    let archive = comparison.old;
    let (old_volumes, new_volumes) = (archive.volumes(), comparison.new.volumes());
    let mut old = open_raw(old_volumes, control)?;
    let mut new = open_raw(new_volumes, control)?;
    let mut found = HashSet::new();
    for (new_index, old_index) in kept(plan).enumerate() {
        let old_error = |error: ZipError| to_read_error(old_volumes, control, error);
        let new_error = |error: ZipError| to_read_error(new_volumes, control, error);
        let mut old = old.by_index_raw(old_index).map_err(old_error)?;
        let mut new = new.by_index_raw(new_index).map_err(new_error)?;
        let is_same = old.compression() == new.compression()
            && old.crc32() == new.crc32()
            && old.size() == new.size()
            && old.compressed_size() == new.compressed_size()
            && (old.flags().as_u16() ^ new.flags().as_u16()) & !WRITER_FLAGS == 0
            && encryption(&old) == encryption(&new);
        let (length, size) = (old.compressed_size(), old.size());
        if !is_same || !comparison.is_same(&mut old, &mut new, length, size)? {
            let name = plan.name(old_index).expect("the entry stays");
            return Err(different(name.decode(archive.current_encoding())));
        }
        found.insert(new_index);
    }
    Ok(found)
}

/// Returns the parameters of the encryption with AES.
fn encryption<R: Read>(file: &ZipFile<'_, R>) -> Option<Vec<u8>> {
    let data = file.extra_data()?;
    let mut fields = extra_fields(&data);
    fields.find_map(|(kind, content)| (kind == FIELD_AES).then(|| content.to_vec()))
}
