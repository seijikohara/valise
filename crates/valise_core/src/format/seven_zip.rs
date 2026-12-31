//! Reads 7z archives.

use std::{
    io::{BufReader, Seek as _},
    sync::Arc,
};

use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, Password};

use super::{
    Container, Data, Decoder, Flow, Listing, RecordList, Request, TYPE_FOLDER, TYPE_MASK,
    TYPE_SYMLINK, Wanted, permissions, windows_time,
};
use crate::{
    Control, Error,
    tree::{RawName, Record, RecordKind},
    volumes::{VolumeReader, Volumes},
};

/// The size of the buffer between the file and the decoder.
const BUFFER_SIZE: usize = 256 * 1024;
/// The memory limit for the list of the content in KiB. A malicious archive could
/// announce a huge list.
const LIST_MEMORY: usize = 2 << 20;
/// No limit for the decoders. With a limit, the crate decodes with one thread. The
/// decoder touches only the memory that the content needs.
const DECODER_MEMORY: usize = usize::MAX / 1024;
/// The attribute that tells that the upper half is a Unix mode.
pub(crate) const ATTRIBUTE_UNIX: u32 = 0x8000;

#[derive(Debug)]
struct SevenZipDecoder {
    archive: Arc<Archive>,
}

pub(super) fn list(
    volumes: &Volumes,
    mut reader: VolumeReader,
    password: Option<&str>,
    control: &Control,
) -> Result<Listing, Error> {
    let to_error = |error| to_error(volumes, control, password.is_some(), error);
    let read = |reader: &mut VolumeReader, password: &Password| {
        Archive::read_with_memory_limit(reader, password, LIST_MEMORY)
    };
    let mut hides_names = false;
    let archive = match read(&mut reader, &Password::empty()) {
        // Only an encrypted list needs the password now.
        Err(sevenz_rust2::Error::PasswordRequired) if password.is_some() => {
            hides_names = true;
            reader
                .rewind()
                .map_err(|error| volumes.read_error(control, error))?;
            // A wrong password results in an invalid list.
            read(&mut reader, &Password::from(password.unwrap_or_default())).map_err(|error| {
                match to_error(error) {
                    Error::Damaged { .. } => Error::WrongPassword,
                    error => error,
                }
            })
        }
        result => result.map_err(to_error),
    }?;
    let mut list = RecordList::new();
    for (index, entry) in archive.files.iter().enumerate() {
        control.check()?;
        list.push(to_record(entry, archive.is_file_encrypted(index)))?;
    }
    let archive = Arc::new(archive);
    Ok(Listing {
        records: list.records,
        format: "7z".to_owned(),
        damage: None,
        container: Container::SevenZip {
            archive: Arc::clone(&archive),
            hides_names,
        },
        decoder: Box::new(SevenZipDecoder { archive }),
    })
}

fn to_record(entry: &ArchiveEntry, is_encrypted: bool) -> Record {
    let mode = (entry.has_windows_attributes && entry.windows_attributes & ATTRIBUTE_UNIX != 0)
        .then_some(entry.windows_attributes >> 16);
    let kind = match mode.map(|mode| mode & TYPE_MASK) {
        _ if entry.is_directory => RecordKind::Folder,
        Some(TYPE_FOLDER) => RecordKind::Folder,
        Some(TYPE_SYMLINK) => RecordKind::Symlink(None),
        _ => RecordKind::File,
    };
    Record {
        name: RawName::Unicode(entry.name.clone()),
        kind,
        size: Some(entry.size),
        compressed_size: None,
        modified: entry
            .has_last_modified_date
            .then(|| windows_time(entry.last_modified_date.into()))
            .flatten(),
        mode: mode.map(permissions),
        is_encrypted: is_encrypted && entry.has_stream,
        is_from_windows: false,
        // The test of one file would decompress the whole block.
        is_apple_double: None,
    }
}

impl Decoder for SevenZipDecoder {
    fn supports_encryption(&self) -> bool {
        true
    }

    fn visit(
        &self,
        request: Request<'_>,
        wanted: &mut Wanted,
        each: &mut dyn FnMut(usize, &mut Data<'_>) -> Result<Flow, Error>,
    ) -> Result<(), Error> {
        let Request {
            volumes,
            reader,
            password,
            control,
            ..
        } = request;
        let archive = &self.archive;
        let has_password = password.is_some();
        let password = Password::from(password.unwrap_or_default());
        let threads = std::thread::available_parallelism()
            .map_or(1, |count| u32::try_from(count.get()).unwrap_or(1));
        let mut reader = BufReader::with_capacity(BUFFER_SIZE, reader);
        // A wrong password results in invalid data. Only a file with the right checksum
        // proves the password, so all errors before that concern the password.
        let mut is_proven = false;

        for (block, &first) in archive.stream_map.block_first_file_index.iter().enumerate() {
            let decoder = BlockDecoder::new_with_memory_limit(
                threads,
                DECODER_MEMORY,
                block,
                archive,
                &password,
                &mut reader,
            );
            let end = first + decoder.entry_count();
            let Some(last) = (first..end).rev().find(|&index| wanted.contains(index)) else {
                continue;
            };
            let is_encrypted = has_password && archive.is_file_encrypted(first);
            let to_error =
                |is_proven: bool, error| match to_error(volumes, control, has_password, error) {
                    Error::Damaged { .. } if is_encrypted && !is_proven => Error::WrongPassword,
                    error => error,
                };
            let mut index = first;
            let mut result = Ok(Flow::Next);
            let decoded = decoder.for_each_entries(&mut |_, data| {
                if wanted.take(index) {
                    result = each(index, &mut |buffer| {
                        let count = data
                            .read(buffer)
                            .map_err(|error| to_error(is_proven, error.into()))?;
                        is_proven |= is_encrypted && count == 0 && !buffer.is_empty();
                        Ok(count)
                    });
                }
                index += 1;
                Ok(matches!(result, Ok(Flow::Next)) && index <= last)
            });
            match result? {
                Flow::Stop => return Ok(()),
                // The rest of the block depends on the damaged data.
                Flow::Broken => {}
                Flow::Next => match decoded.map_err(|error| to_error(is_proven, error)) {
                    Ok(_) => {}
                    // The other blocks can have another method.
                    Err(Error::Unsupported(reason)) => {
                        for index in first..=last {
                            let mut fail = |_: &mut [u8]| Err(Error::Unsupported(reason.clone()));
                            if wanted.take(index) && each(index, &mut fail)? == Flow::Stop {
                                return Ok(());
                            }
                        }
                    }
                    Err(error) => return Err(error),
                },
            }
        }

        // The remaining records are empty and belong to no block.
        for (index, block) in archive.stream_map.file_block_index.iter().enumerate() {
            if block.is_none() && wanted.take(index) && each(index, &mut |_| Ok(0))? == Flow::Stop {
                break;
            }
        }
        Ok(())
    }
}

pub(crate) fn to_error(
    volumes: &Volumes,
    control: &Control,
    has_password: bool,
    error: sevenz_rust2::Error,
) -> Error {
    use sevenz_rust2::Error as E;
    let password_error = if has_password {
        Error::WrongPassword
    } else {
        Error::PasswordRequired
    };
    match error {
        _ if control.is_canceled() => Error::Canceled,
        E::PasswordRequired | E::MaybeBadPassword(_) => password_error,
        E::Io(error, _) | E::FileOpen(error, _) => volumes.read_error(control, error),
        E::Unsupported(reason) | E::Other(reason) => Error::damaged(reason),
        E::UnsupportedCompressionMethod(method) => Error::Unsupported(format!(
            "Valise does not support the compression method {method} of this 7z archive"
        )),
        E::MaxMemLimited { .. } => Error::TooManyItems,
        E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch => {
            Error::damaged("the checksum is wrong")
        }
        _ => Error::damaged("the list of the content is invalid"),
    }
}
