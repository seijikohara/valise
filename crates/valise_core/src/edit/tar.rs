//! Writes a changed copy of a tar archive.

use std::io::Write;

use valise_libarchive::{Kind, Writer};

use super::{
    compare::{Digest, DigestWriter},
    plan::{Outcome, Plan, has_own_data, tar_name},
};
use crate::{
    Archive, Control, CreateFormat, Error,
    archive::BUFFER_SIZE,
    control::Meter,
    create::{
        Job,
        tar::{add, compress, to_error},
    },
    format::library::{copy_tar, read_tar, to_error as to_read_error},
    tree::{RawName, RecordKind},
};

/// Copies the descriptions and the data of all items that stay, and adds the new items. One
/// compression covers the whole archive, so the function compresses all data again. The
/// digest describes the data without its compression.
pub fn write<W: Write>(
    job: &Job<'_>,
    archive: &Archive,
    plan: &Plan<'_>,
    format: Option<CreateFormat>,
    output: W,
) -> Result<(W, Digest), Error> {
    let volumes = archive.volumes();
    let to_error = |error| to_error(job, error);
    let mut digest = Digest::default();
    let output = compress(job, format, output, |output| {
        let mut output = DigestWriter::new(output);
        let mut writer = Writer::new(&mut output).map_err(to_error)?;
        let mut buffer = vec![0; BUFFER_SIZE];
        copy_tar(volumes, job.control, &mut |index, header, reader| {
            let Some(record) = plan.records().get(index) else {
                return Err(Error::Changed(volumes.first().to_owned()));
            };
            // The header contains the whole name also if it is too long for the list.
            let whole = |stored: &RawName, bytes: &[u8]| match stored {
                RawName::Unicode(_) => tar_name(&RawName::Unicode(
                    String::from_utf8_lossy(bytes).into_owned(),
                )),
                RawName::Bytes(_) => bytes.to_vec(),
            };
            let name = match plan.outcome(index) {
                Outcome::Remove => return Ok(()),
                Outcome::Rename(name) => tar_name(name),
                Outcome::Keep => whole(&record.name, &header.name),
            };
            let kind = match (&header.kind, &record.kind) {
                (Kind::HardLink(_), _) if has_own_data(record) => Kind::File,
                (Kind::HardLink(target), RecordKind::HardLink(stored)) => {
                    let target = plan
                        .target(index)
                        .map_or_else(|| whole(stored, target), tar_name);
                    Kind::HardLink(target)
                }
                (Kind::Symlink(target), RecordKind::Symlink(Some(stored))) => {
                    Kind::Symlink(whole(stored, target))
                }
                (kind, _) => kind.clone(),
            };
            let path = || String::from_utf8_lossy(&name).into_owned();
            job.meter.borrow_mut().start_item(path)?;
            writer.copy(reader, &name, &kind).map_err(to_error)?;
            if kind != Kind::File {
                return Ok(());
            }
            loop {
                let count = reader
                    .read_data(&mut buffer)
                    .map_err(|error| to_read_error(volumes, job.control, error))?;
                if count == 0 {
                    return Ok(());
                }
                writer.write_data(&buffer[..count]).map_err(to_error)?;
                job.count(count as u64)?;
            }
        })?;
        add(job, &mut writer)?;
        writer.finish().map_err(to_error)?;
        digest = output.digest;
        Ok(())
    })?;
    Ok((output, digest))
}

/// Compares the data of the new archive without its compression with the written data. The
/// data contains the descriptions of the items, so its size is not exactly `size`.
pub fn compare(
    archive: &Archive,
    digest: &Digest,
    size: u64,
    control: &Control,
) -> Result<(), Error> {
    let mut found = Digest::default();
    let mut meter = Meter::new(control, None, None);
    let mut rest = usize::try_from(size).unwrap_or(usize::MAX);
    read_tar(archive.volumes(), control, &mut |data| {
        found.update(data);
        let count = data.len().min(rest);
        rest -= count;
        meter.advance(count)
    })?;
    meter.finish();
    if found == *digest {
        return Ok(());
    }
    Err(Error::NotSaved {
        item: None,
        reason: "The written data is different.".to_owned(),
    })
}
