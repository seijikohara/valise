//! Writes a changed copy of a tar archive.

use std::io::{self, Read, Write};

use valise_libarchive::Writer;

use super::{
    compare::{Digest, DigestWriter},
    plan::{Outcome, Plan},
};
use crate::{
    Archive, Control, CreateFormat, Error,
    archive::BUFFER_SIZE,
    control::Meter,
    create::{
        Job,
        tar::{add, compress, to_error},
    },
    format::{
        library::{open_tar, read_tar},
        tar::Member,
    },
    tree::RawName,
};

/// The old archive.
pub struct Input<'a> {
    pub archive: &'a Archive,
    /// The position of each record in the data without its compression, and the position of
    /// the end marker.
    pub positions: &'a [u64],
}

/// Copies the bytes of all items that stay, and adds the new items. Only the headers of the
/// renamed items change. One compression covers the whole archive, so the function
/// compresses all data again. The digest describes the data without its compression.
pub fn write<W: Write>(
    job: &Job<'_>,
    input: &Input<'_>,
    plan: &Plan<'_>,
    format: Option<CreateFormat>,
    output: W,
) -> Result<(W, Digest), Error> {
    let mut digest = Digest::default();
    let output = compress(job, format, output, |output| {
        let mut output = DigestWriter::new(output);
        copy(job, input, plan, &mut output)?;
        let to_error = |error| to_error(job, error);
        let mut writer = Writer::new(&mut output).map_err(to_error)?;
        add(job, &mut writer)?;
        writer.finish().map_err(to_error)?;
        digest = output.digest;
        Ok(())
    })?;
    Ok((output, digest))
}

/// Copies the items that stay without the end marker.
fn copy(
    job: &Job<'_>,
    input: &Input<'_>,
    plan: &Plan<'_>,
    output: &mut impl Write,
) -> Result<(), Error> {
    let volumes = input.archive.volumes();
    let read_error = |error| volumes.read_error(job.control, error);
    let mut data = open_tar(volumes, job.control)?;
    let mut buffer = vec![0; BUFFER_SIZE];
    for (index, range) in input.positions.windows(2).enumerate() {
        let record = &plan.records()[index];
        let path = || String::from_utf8_lossy(record.name.bytes()).into_owned();
        job.meter.borrow_mut().start_item(path)?;
        let mut item = data.by_ref().take(range[1] - range[0]);
        let outcome = plan.outcome(index);
        let changes_header =
            *outcome != Outcome::Keep || plan.target(index).is_some() || plan.is_detached(index);
        if changes_header {
            let mut member = Member::read(&mut item).map_err(read_error)?;
            let mut headers = Vec::new();
            if *outcome == Outcome::Remove {
                for extension in &member.extensions {
                    if extension.is_for_archive() {
                        extension.write(&mut headers);
                    }
                }
            } else {
                change(&mut member, plan, index).map_err(read_error)?;
                member.write(&mut headers);
            }
            output
                .write_all(&headers)
                .map_err(|error| job.fail(error))?;
        }
        // The headers and the padding do not belong to the size of the item.
        let mut rest = record.size.unwrap_or(0);
        while item.limit() > 0 {
            let count = item.read(&mut buffer).map_err(read_error)?;
            if count == 0 {
                return Err(read_error(io::ErrorKind::UnexpectedEof.into()));
            }
            if *outcome == Outcome::Remove {
                job.control.check()?;
                continue;
            }
            output
                .write_all(&buffer[..count])
                .map_err(|error| job.fail(error))?;
            let counted = rest.min(count as u64);
            rest -= counted;
            job.count(counted)?;
        }
    }
    // Only the end contains the checksum of the compression.
    io::copy(&mut data, &mut io::sink()).map_err(read_error)?;
    Ok(())
}

/// Changes the name of an item and the target of a hard link.
fn change(member: &mut Member, plan: &Plan<'_>, index: usize) -> io::Result<()> {
    let is_unicode = |name: &RawName| matches!(name, RawName::Unicode(_));
    if let Outcome::Rename(name) = plan.outcome(index) {
        let mut bytes = name.bytes().to_vec();
        // Old archives mark a folder only with "/".
        if member.name().ends_with(b"/") && !bytes.ends_with(b"/") {
            bytes.push(b'/');
        }
        member.set_name(&bytes, is_unicode(name))?;
    }
    if plan.is_detached(index) {
        member.make_file()?;
    } else if let Some(target) = plan.target(index) {
        member.set_target(target.bytes(), is_unicode(target))?;
    }
    Ok(())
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
