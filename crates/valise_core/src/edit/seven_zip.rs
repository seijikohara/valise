//! Writes a changed copy of a 7z archive.

use std::{
    cell::RefCell,
    io::{self, Read, Seek, Write},
    panic::resume_unwind,
    thread,
};

use sevenz_rust2::{Archive as Source, ArchiveEntry, ArchiveWriter, SourceReader as EntryReader};

use super::plan::{Outcome, Plan};
use crate::{
    Archive, Error,
    archive::{BUFFER_SIZE, check_found},
    create::{
        Job,
        seven_zip::{add, start, to_error},
    },
    format::{Flow, Wanted},
};

/// Copies the blocks whose files all stay, and adds the new items. A block compresses many
/// files at once, so the function compresses the rest of a block again after a removal.
pub fn write<W: Write + Seek>(
    job: &Job<'_>,
    archive: &Archive,
    source: &Source,
    plan: &Plan<'_>,
    output: W,
) -> Result<W, Error> {
    let mut writer = start(job, output)?;
    let blocks = &source.stream_map.file_block_index;
    let block_of = |index: usize| blocks.get(index).copied().flatten();
    // An empty file can stand between the files of a block, but has no data there.
    let mut files = vec![Vec::new(); source.blocks.len()];
    for (index, entry) in source.files.iter().enumerate() {
        if let Some(block) = block_of(index).filter(|_| entry.has_stream) {
            files[block].push(index);
        }
    }
    let name = |index: usize| {
        let name = plan.name(index)?;
        Some(name.decode(archive.current_encoding()))
    };
    for (index, entry) in source.files.iter().enumerate() {
        if let Some(block) = block_of(index).filter(|_| entry.has_stream) {
            // The first file of a block stands for all of them.
            let files = std::mem::take(&mut files[block]);
            if files.is_empty() {
                continue;
            }
            let block = Block {
                index: block,
                entries: files
                    .iter()
                    .map(|index| {
                        let entry = &source.files[*index];
                        let name = match plan.outcome(*index) {
                            Outcome::Keep => Some(entry.name.clone()),
                            _ => name(*index),
                        };
                        (*index, name, entry)
                    })
                    .collect(),
            };
            block.write(job, archive, source, &mut writer)?;
        } else if let Some(name) = name(index) {
            let entry = ArchiveEntry {
                name,
                ..entry.clone()
            };
            writer
                .push_archive_entry(entry, None::<io::Empty>)
                .map_err(|error| to_error(job, error))?;
        }
    }
    add(job, &mut writer)?;
    writer.finish().map_err(|error| job.fail(error))
}

/// Files that the archive compresses together.
struct Block<'a> {
    index: usize,
    /// The position of each file in the archive, and its new name. A file without a name
    /// does not stay.
    entries: Vec<(usize, Option<String>, &'a ArchiveEntry)>,
}

impl Block<'_> {
    fn write<W: Write + Seek>(
        self,
        job: &Job<'_>,
        archive: &Archive,
        source: &Source,
        writer: &mut ArchiveWriter<W>,
    ) -> Result<(), Error> {
        let Some(first) = self.entries.iter().find_map(|(_, name, _)| name.clone()) else {
            return Ok(());
        };
        job.meter.borrow_mut().start_item(|| first)?;
        // A copy needs the checksums of all files.
        let is_copy = |(_, name, entry): &(usize, Option<String>, &ArchiveEntry)| {
            name.is_some() && entry.has_crc
        };
        if !self.entries.iter().all(is_copy) {
            return self.compress(job, archive, writer);
        }
        let size = self.entries.iter().map(|(_, _, entry)| entry.size).sum();
        let mut names = self.entries.into_iter().filter_map(|(_, name, _)| name);
        let mut reader = archive.volumes().reader(job.control);
        writer
            .push_raw_block(source, self.index, &mut reader, |entry| {
                names.next().unwrap_or_else(|| entry.name.clone())
            })
            .map_err(|error| to_error(job, error))?;
        job.count(size)
    }

    /// Decompresses the files that stay, and compresses them again.
    fn compress<W: Write + Seek>(
        self,
        job: &Job<'_>,
        archive: &Archive,
        writer: &mut ArchiveWriter<W>,
    ) -> Result<(), Error> {
        let mut wanted = Wanted::new(
            self.entries
                .iter()
                .filter(|(_, name, _)| name.is_some())
                .map(|(index, _, _)| *index),
        );
        let entries: Vec<ArchiveEntry> = self
            .entries
            .into_iter()
            .filter_map(|(_, name, entry)| {
                let name = name?;
                Some(ArchiveEntry {
                    name,
                    ..entry.clone()
                })
            })
            .collect();
        // The decoder calls a function with the data, and the encoder calls a reader. A pipe
        // connects them, so the data of an encrypted archive never reaches the disk.
        let (data, mut input) = io::pipe().map_err(|error| job.fail(error))?;
        let data = RefCell::new(data);
        let (control, password) = (job.control, job.options.password.as_deref());
        thread::scope(|scope| {
            let decoder = scope.spawn(move || {
                let mut buffer = vec![0; BUFFER_SIZE];
                let mut is_open = true;
                let reader = archive.volumes().reader(control);
                let mut copy = |_, read: &mut crate::format::Data<'_>| loop {
                    match read(&mut buffer)? {
                        0 => return Ok(Flow::Next),
                        // The encoder ended after an error, and knows the reason.
                        count if input.write_all(&buffer[..count]).is_err() => {
                            is_open = false;
                            return Ok(Flow::Stop);
                        }
                        _ => {}
                    }
                };
                archive.visit(reader, &mut wanted, password, control, false, &mut copy)?;
                if is_open {
                    check_found(&wanted)
                } else {
                    Ok(())
                }
            });
            let readers = entries.iter().map(|entry| {
                EntryReader::new(EntryData {
                    job,
                    data: &data,
                    rest: entry.size,
                })
            });
            let readers = readers.collect();
            let encoded = writer
                .push_archive_entries(entries, readers)
                .map(|_| ())
                .map_err(|error| to_error(job, error));
            // The decoder waits until somebody reads its data.
            drop(data);
            // An error of the decoder is also the reason for an error of the encoder.
            decoder
                .join()
                .unwrap_or_else(|panic| resume_unwind(panic))?;
            encoded
        })
    }
}

/// Reads the data of one file from the pipe.
struct EntryData<'a> {
    job: &'a Job<'a>,
    data: &'a RefCell<io::PipeReader>,
    /// The number of missing bytes.
    rest: u64,
}

impl Read for EntryData<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let limit = usize::try_from(self.rest)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let count = self.data.borrow_mut().read(&mut buffer[..limit])?;
        if count == 0 && limit > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.rest -= count as u64;
        self.job.count(count as u64).map_err(io::Error::other)?;
        Ok(count)
    }
}
