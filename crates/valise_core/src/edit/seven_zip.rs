//! Writes a changed copy of a 7z archive.

use std::{
    cell::RefCell,
    collections::HashSet,
    io::{self, Read, Seek, SeekFrom, Write},
    panic::resume_unwind,
    thread,
};

use sevenz_rust2::{
    Archive as Source, ArchiveEntry, ArchiveWriter, SIGNATURE_HEADER_SIZE,
    SourceReader as EntryReader,
};

use super::{
    compare::{Comparison, different},
    plan::{Outcome, Plan},
};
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
    let mut blocks = blocks(source);
    let block_of = |index: usize| {
        let block = source.stream_map.file_block_index.get(index).copied();
        block.flatten().filter(|_| source.files[index].has_stream)
    };
    let name = |index: usize| match plan.outcome(index) {
        Outcome::Keep => Some(source.files[index].name.clone()),
        _ => Some(plan.name(index)?.decode(archive.current_encoding())),
    };
    for (index, entry) in source.files.iter().enumerate() {
        if let Some(block) = block_of(index) {
            // The first file of a block stands for all of them.
            let files = std::mem::take(&mut blocks[block]);
            if files.is_empty() {
                continue;
            }
            let is_copied = is_copied(source, plan, &files);
            let block = Block {
                index: block,
                entries: files
                    .iter()
                    .map(|index| (*index, name(*index), &source.files[*index]))
                    .collect(),
            };
            block.write(is_copied, job, archive, source, &mut writer)?;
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

/// Returns the files with data in each block. An empty file can stand between the files of a
/// block, but has no data there.
fn blocks(source: &Source) -> Vec<Vec<usize>> {
    let mut blocks = vec![Vec::new(); source.blocks.len()];
    let files = source.files.iter().zip(&source.stream_map.file_block_index);
    for (index, (entry, block)) in files.enumerate() {
        if let Some(block) = block.filter(|_| entry.has_stream) {
            blocks[block].push(index);
        }
    }
    blocks
}

/// Returns whether the new archive gets a copy of a block. A copy needs the checksums of all
/// files.
fn is_copied(source: &Source, plan: &Plan<'_>, files: &[usize]) -> bool {
    let mut files = files.iter();
    files.all(|index| *plan.outcome(*index) != Outcome::Remove && source.files[*index].has_crc)
}

/// Compares the compressed data of the copied blocks. Returns the positions of their files in
/// the new archive.
pub fn compare(
    comparison: &mut Comparison<'_>,
    old: &Source,
    new: &Source,
    plan: &Plan<'_>,
) -> Result<HashSet<usize>, Error> {
    let archive = comparison.old;
    let (mut old_reader, mut new_reader) = comparison.readers();
    let mut found = HashSet::new();
    let mut old_blocks: Vec<_> = blocks(old).into_iter().enumerate().collect();
    // The writer goes through the files, and not through the blocks.
    old_blocks.sort_by_key(|(_, files)| files.first().copied());
    let stays = |index: &usize| *plan.outcome(*index) != Outcome::Remove;
    old_blocks.retain(|(_, files)| files.iter().any(stays));
    // The blocks with new files follow at the end.
    for ((old_index, files), (new_index, new_files)) in old_blocks
        .into_iter()
        .zip(blocks(new).into_iter().enumerate())
    {
        if !is_copied(old, plan, &files) {
            continue;
        }
        let name = plan.name(files[0]).expect("the file stays");
        let different = || different(name.decode(archive.current_encoding()));
        let entries = |source: &Source, files: &[usize]| -> Vec<(u64, u64)> {
            let files = files.iter().map(|index| &source.files[*index]);
            files.map(|entry| (entry.size, entry.crc)).collect()
        };
        let (Some(old_streams), Some(new_streams)) =
            (streams(old, old_index), streams(new, new_index))
        else {
            return Err(different());
        };
        let is_same = is_same_method(&old.blocks[old_index], &new.blocks[new_index])
            && entries(old, &files) == entries(new, &new_files)
            && old_streams.len() == new_streams.len();
        if !is_same {
            return Err(different());
        }
        let mut size: u64 = files.iter().map(|index| old.files[*index].size).sum();
        for ((old_start, old_length), (new_start, new_length)) in
            old_streams.into_iter().zip(new_streams)
        {
            for (reader, start, volumes) in [
                (&mut old_reader, old_start, archive.volumes()),
                (&mut new_reader, new_start, comparison.new.volumes()),
            ] {
                reader
                    .seek(SeekFrom::Start(start))
                    .map_err(|error| volumes.read_error(comparison.control, error))?;
            }
            // The first stream contains most of the data.
            let size = std::mem::take(&mut size);
            if old_length != new_length
                || !comparison.is_same(&mut old_reader, &mut new_reader, old_length, size)?
            {
                return Err(different());
            }
        }
        found.extend(new_files);
    }
    Ok(found)
}

/// Returns whether two blocks have the same methods with the same parameters.
fn is_same_method(old: &sevenz_rust2::Block, new: &sevenz_rust2::Block) -> bool {
    let sizes = |block: &sevenz_rust2::Block| -> Vec<u64> {
        let indices = 0..block.coders.len();
        indices
            .map(|index| block.get_unpack_size_at_index(index))
            .collect()
    };
    old.coders == new.coders
        && old.bind_pairs().eq(new.bind_pairs())
        && old.packed_streams() == new.packed_streams()
        && sizes(old) == sizes(new)
}

/// Returns the position in the file and the length of each compressed stream of a block.
fn streams(source: &Source, block: usize) -> Option<Vec<(u64, u64)>> {
    let map = &source.stream_map;
    let first = *map.block_first_pack_stream_index().get(block)?;
    let indices = first..first + source.blocks[block].packed_streams().len();
    indices
        .map(|index| {
            let start = SIGNATURE_HEADER_SIZE
                .checked_add(source.pack_pos())?
                .checked_add(*map.pack_stream_offsets().get(index)?)?;
            Some((start, *source.pack_sizes().get(index)?))
        })
        .collect()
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
        is_copied: bool,
        job: &Job<'_>,
        archive: &Archive,
        source: &Source,
        writer: &mut ArchiveWriter<W>,
    ) -> Result<(), Error> {
        let Some(first) = self.entries.iter().find_map(|(_, name, _)| name.clone()) else {
            return Ok(());
        };
        job.meter.borrow_mut().start_item(|| first)?;
        if !is_copied {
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
