//! Writes a changed copy of a ZIP archive.

use std::io::{Seek, Write};

use zip::ZipWriter;

use super::plan::{Outcome, Plan};
use crate::{
    Archive, Error,
    create::{
        Job,
        zip::{add, to_error},
    },
    format::zip::open_raw,
    tree::RecordKind,
};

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
    for (index, record) in plan.records().iter().enumerate() {
        let Some(name) = plan.name(index) else {
            continue;
        };
        let path = || name.decode(archive.current_encoding());
        job.meter.borrow_mut().start_item(path)?;
        let file = source.by_index_raw(index).map_err(to_error)?;
        match plan.outcome(index) {
            Outcome::Rename(_) => {
                // The end of the name marks a folder.
                let end = match record.kind {
                    RecordKind::Folder => "/",
                    _ => "",
                };
                writer.raw_copy_file_rename(file, path() + end)
            }
            _ => writer.raw_copy_file(file),
        }
        .map_err(to_error)?;
        job.count(record.size.unwrap_or_default())?;
    }
    add(job, &mut writer)?;
    writer.finish().map_err(to_error)
}
