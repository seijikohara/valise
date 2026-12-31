//! Reads all formats of libarchive.

use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
    rc::Rc,
};

use flate2::bufread::GzDecoder;
use jiff::Timestamp;
use unicode_normalization::UnicodeNormalization as _;
use valise_libarchive::{Decompressor, Header, Kind, Reader};

use super::{
    Container, Data, Decoder, Flow, Listing, RecordList, Request, Wanted, error_reason,
    permissions, rar, read_fully, tar::Member,
};
use crate::{
    Control, CreateFormat, Error,
    mac_metadata::{Start, has_metadata_name},
    tree::{RawName, Record, RecordKind},
    volumes::{self, VolumeReader, Volumes},
};

/// The first bytes of a file with gzip, with xz, and with Zstandard.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
const XZ_MAGIC: [u8; 4] = [0xfd, b'7', b'z', b'X'];
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// The size of the buffer between the file and a decoder of this crate.
const BUFFER_SIZE: usize = 128 * 1024;
/// The size of the buffer for the headers of a tar archive.
const HEADER_BUFFER_SIZE: usize = 4096;
/// The amount of decompressed data that stays in the memory in bytes. libarchive accepts
/// 1 MB for an additional header, and reads 256 KB more than it needs.
const RECENT_SIZE: usize = 2 << 20;

/// The first bytes of an RPM package.
const RPM_MAGIC: [u8; 4] = [0xed, 0xab, 0xee, 0xdb];
/// The size of the first part of an RPM package. It has no useful content.
const RPM_LEAD_LENGTH: u64 = 96;
/// The first bytes of a header in an RPM package.
const RPM_HEADER_MAGIC: [u8; 3] = [0x8e, 0xad, 0xe8];
/// The size of the numbers at the start of an RPM header.
const RPM_HEADER_LENGTH: usize = 16;
/// The size of an index entry in an RPM header.
const RPM_INDEX_LENGTH: u64 = 16;
/// The signature of an RPM package ends at a multiple of this number.
const RPM_ALIGNMENT: u64 = 8;

/// The label of all RAR formats.
pub(super) const RAR: &str = "RAR";

/// The formats that store Unicode names, or that libarchive converts to Unicode.
const UNICODE_FORMATS: [&str; 6] = ["7-Zip", "xar", "RAR", "ISO9660", "ZIP", "pax"];

/// The formats with "\\" as the separator. libarchive converts it only if it knows
/// the encoding.
const WINDOWS_FORMATS: [&str; 2] = ["CAB", "lha"];

/// The formats in which a hard link can contain the data of the file. A size in the
/// other formats only repeats the size of the file.
const LINK_DATA_FORMATS: [&str; 3] = ["cpio", "tar", "pax"];

#[derive(Debug)]
struct LibraryDecoder {
    /// Whether the content is a single file without a name.
    is_single_file: bool,
}

/// An open archive.
struct Input {
    reader: Reader<'static>,
    /// Whether the whole archive is compressed.
    is_compressed: bool,
    /// The decompressed archive. The reader uses the same stream.
    stream: Option<Stream>,
}

/// The data of an archive.
enum Source {
    /// The data of the file itself.
    File {
        reader: VolumeReader,
        /// Whether libarchive can change the position.
        is_seekable: bool,
    },
    /// The data after the decompression.
    Decompressed(Box<dyn Read>),
}

/// A stream with two owners.
#[derive(Clone)]
struct Stream(Rc<RefCell<Box<dyn Read>>>);

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.borrow_mut().read(buffer)
    }
}

/// The last data of a stream.
#[derive(Default)]
struct Recent {
    data: VecDeque<u8>,
    /// The position after the data.
    end: u64,
}

impl Recent {
    fn push(&mut self, data: &[u8]) {
        self.end += data.len() as u64;
        self.data.extend(data);
        let excess = self.data.len().saturating_sub(RECENT_SIZE);
        self.data.drain(..excess);
    }

    /// Returns the data from a position, or `None` if the data is not available any more.
    fn from(&self, position: u64) -> Option<impl Read> {
        let length = usize::try_from(self.end.checked_sub(position)?).ok()?;
        let start = self.data.len().checked_sub(length)?;
        let (first, second) = self.data.as_slices();
        let middle = start.min(first.len());
        Some(first[middle..].chain(&second[start - middle..]))
    }
}

/// Keeps the last data of a stream for [`StoredNames`].
struct Recorder {
    stream: Box<dyn Read>,
    recent: Rc<RefCell<Recent>>,
}

impl Read for Recorder {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.stream.read(buffer)?;
        self.recent.borrow_mut().push(&buffer[..count]);
        Ok(count)
    }
}

/// Reads the names in a tar archive a second time. libarchive changes them to the form NFD,
/// so two different names would look equal. It also does not tell that an additional header
/// declares the encoding of a name before a header of GNU tar or of an older program.
enum StoredNames {
    File(BufReader<VolumeReader>),
    Stream(Rc<RefCell<Recent>>),
}

impl StoredNames {
    /// Replaces the names of a record with the stored form. A name stays if the header has
    /// another meaning for libarchive.
    fn restore(&mut self, record: &mut Record, position: u64) {
        let target = match &mut record.kind {
            RecordKind::Symlink(Some(target)) | RecordKind::HardLink(target) => Some(target),
            _ => None,
        };
        let needs_change = |name: &RawName| !name.bytes().is_ascii();
        if !needs_change(&record.name) && !target.as_deref().is_some_and(needs_change) {
            return;
        }
        let member = match self {
            Self::File(reader) => reader
                .seek(SeekFrom::Start(position))
                .and_then(|_| Member::read(reader))
                .ok(),
            Self::Stream(recent) => recent
                .borrow()
                .from(position)
                .and_then(|mut data| Member::read(&mut data).ok()),
        };
        // An error of the disk also occurs in the next read of libarchive.
        let Some(member) = member else {
            return;
        };
        let restore = |name: &mut RawName, stored: &[u8], is_unicode: bool| {
            if matches!(name, RawName::Bytes(_)) && !is_unicode {
                return;
            }
            let (Ok(found), Ok(stored)) = (
                std::str::from_utf8(name.bytes()),
                std::str::from_utf8(stored),
            ) else {
                return;
            };
            // libarchive adds "/" to the names of some folders.
            let nfd = |name: &str| name.trim_end_matches('/').nfd().collect::<String>();
            if nfd(found) == nfd(stored) {
                *name = RawName::Unicode(stored.to_owned());
            }
        };
        restore(&mut record.name, &member.name(), member.has_unicode_name());
        if let Some(target) = target {
            restore(target, member.target(), member.has_unicode_target());
        }
    }
}

/// Decompresses the file if it is compressed.
fn decompress(
    volumes: &Volumes,
    mut reader: VolumeReader,
    control: &Control,
) -> Result<Source, Error> {
    let read_error = |error| volumes.read_error(control, error);
    let start = payload_start(&mut reader).map_err(read_error)?;
    reader.seek(SeekFrom::Start(start)).map_err(read_error)?;
    let mut magic = [0; 4];
    let count = read_fully(&mut reader, &mut magic).map_err(read_error)?;
    if count == 0 {
        return Err(Error::damaged("the file is empty"));
    }
    reader.seek(SeekFrom::Start(start)).map_err(read_error)?;
    let buffered = |reader| BufReader::with_capacity(BUFFER_SIZE, reader);
    Ok(Source::Decompressed(match magic {
        // libarchive ignores the checksum of gzip.
        [0x1f, 0x8b, ..] => Box::new(GzipMembers(Some(GzDecoder::new(buffered(reader))))),
        // bzip2, compress, lzip, and xz.
        [b'B', b'Z', b'h', _]
        | [0x1f, 0x9d, ..]
        | [b'L', b'Z', b'I', b'P']
        | [0xfd, b'7', b'z', b'X'] => {
            Box::new(Decompressor::new(reader).map_err(|error| to_error(volumes, control, error))?)
        }
        // Zstandard. A frame for other data can stand before the first frame.
        [0x28, 0xb5, 0x2f, 0xfd] | [0x50..=0x5f, 0x2a, 0x4d, 0x18] => Box::new(
            zstd::stream::read::Decoder::with_buffer(buffered(reader)).map_err(read_error)?,
        ),
        // LZ4 with the current and with the old frame format.
        [0x04, 0x22, 0x4d, 0x18] | [0x02, 0x21, 0x4c, 0x18] => Box::new(Lz4Frames(
            lz4_flex::frame::FrameDecoder::new(buffered(reader)),
        )),
        _ => {
            return Ok(Source::File {
                reader,
                is_seekable: start == 0,
            });
        }
    }))
}

fn open(
    volumes: &Volumes,
    source: Source,
    password: Option<&str>,
    control: &Control,
) -> Result<Input, Error> {
    let to_error = |error| to_error(volumes, control, error);
    match source {
        Source::File {
            reader,
            is_seekable,
        } => {
            let reader = if is_seekable {
                Reader::from_file(reader, password)
            } else {
                Reader::from_stream(reader, password)
            }
            .map_err(to_error)?;
            Ok(Input {
                // LZMA without a container has no signature and no checksum.
                is_compressed: reader.is_compressed(),
                stream: None,
                reader,
            })
        }
        Source::Decompressed(stream) => {
            let stream = Stream(Rc::new(RefCell::new(stream)));
            Ok(Input {
                reader: Reader::from_stream(stream.clone(), password).map_err(to_error)?,
                is_compressed: true,
                stream: Some(stream),
            })
        }
    }
}

/// Reads all members of a gzip file. The value is `None` after the end.
struct GzipMembers<R: io::BufRead>(Option<GzDecoder<R>>);

impl<R: io::BufRead> Read for GzipMembers<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while let Some(decoder) = &mut self.0 {
            let count = decoder.read(buffer)?;
            if count > 0 || buffer.is_empty() {
                return Ok(count);
            }
            // Other data can follow the last member. gzip ignores it, too.
            self.0 = self
                .0
                .take()
                .map(|decoder| GzDecoder::new(decoder.into_inner()))
                .filter(|decoder| decoder.header().is_some());
        }
        Ok(0)
    }
}

/// Reads all frames of an LZ4 file. The decoder stops after each frame.
struct Lz4Frames<R: Read>(lz4_flex::frame::FrameDecoder<R>);

impl<R: Read> Read for Lz4Frames<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.0.read(buffer)? {
            0 => self.0.read(buffer),
            count => Ok(count),
        }
    }
}

/// Returns the position of the archive in an RPM package. Returns 0 for all other
/// files. libarchive does the same, but cannot continue with Zstandard.
fn payload_start(reader: &mut VolumeReader) -> io::Result<u64> {
    let mut magic = [0; 4];
    if read_fully(reader, &mut magic)? < magic.len() || magic != RPM_MAGIC {
        return Ok(0);
    }
    let mut position = RPM_LEAD_LENGTH;
    // The first header is the signature, and the second one describes the package.
    for alignment in [RPM_ALIGNMENT, 1] {
        reader.seek(SeekFrom::Start(position))?;
        let mut header = [0; RPM_HEADER_LENGTH];
        reader.read_exact(&mut header)?;
        if !header.starts_with(&RPM_HEADER_MAGIC) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the package has an invalid header",
            ));
        }
        let number = |offset: usize| {
            let bytes = header[offset..]
                .first_chunk()
                .expect("the header is long enough");
            u64::from(u32::from_be_bytes(*bytes))
        };
        let length = RPM_HEADER_LENGTH as u64 + number(8) * RPM_INDEX_LENGTH + number(12);
        position = (position + length).next_multiple_of(alignment);
    }
    Ok(position)
}

pub(super) fn list(
    volumes: &Volumes,
    reader: VolumeReader,
    password: Option<&str>,
    control: &Control,
) -> Result<Listing, Error> {
    let source = decompress(volumes, reader, control)?;
    let (source, mut stored_names) = match source {
        Source::File { .. } => {
            let reader = volumes.reader(control);
            let reader = BufReader::with_capacity(HEADER_BUFFER_SIZE, reader);
            (source, StoredNames::File(reader))
        }
        Source::Decompressed(stream) => {
            let recent = Rc::default();
            let stream = Recorder {
                stream,
                recent: Rc::clone(&recent),
            };
            let source = Source::Decompressed(Box::new(stream));
            (source, StoredNames::Stream(recent))
        }
    };
    let Input {
        mut reader,
        is_compressed,
        ..
    } = open(volumes, source, password, control)?;
    let mut list = RecordList::new();
    let mut positions = Vec::new();
    let mut damage = None;
    loop {
        control.check()?;
        match reader.next_header() {
            Ok(Some(header)) => {
                let format = reader.format_name();
                let mut record = to_record(header, &format);
                if format_label(&format) == "tar" {
                    let position = reader.header_position();
                    positions.push(position);
                    stored_names.restore(&mut record, position);
                    // The list reads all data of the archive in its order anyway.
                    if record.kind == RecordKind::File && has_metadata_name(&record.name) {
                        let mut data = |buffer: &mut [u8]| {
                            let count = reader.read_data(buffer);
                            count.map_err(|error| to_error(volumes, control, error))
                        };
                        match Start::read(&mut data) {
                            Ok(start) => record.is_apple_double = Some(start.is_apple_double()),
                            Err(error @ Error::Damaged { .. }) => {
                                list.push(record)?;
                                damage = Some(error_reason(&error));
                                break;
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }
                list.push(record)?;
            }
            Ok(None) => {
                positions.push(reader.header_position());
                break;
            }
            Err(error) => {
                let error = to_error(volumes, control, error);
                if list.records.is_empty() || !matches!(error, Error::Damaged { .. }) {
                    return Err(error);
                }
                damage = Some(error_reason(&error));
                break;
            }
        }
        if reader.is_raw() {
            break;
        }
    }
    let mut records = list.records;
    let format = format_label(&reader.format_name());
    // libarchive regards a file that starts with zeros as an empty tar archive.
    let is_zeros =
        is_compressed && records.is_empty() && format == "tar" && !has_tar_name(volumes.first());
    let is_single_file = reader.is_raw() || is_zeros;
    if is_single_file {
        if !is_compressed {
            return Err(Error::NotAnArchive(volumes.first().to_owned()));
        }
        records = vec![single_file(volumes)];
    }
    let container = match format.as_str() {
        "tar" if !is_single_file => tar_container(volumes, is_compressed, positions, control)?,
        _ => Container::ReadOnly,
    };
    Ok(Listing {
        records,
        damage,
        container,
        decoder: Box::new(LibraryDecoder { is_single_file }),
        format: if is_single_file {
            "Compressed file".to_owned()
        } else {
            format
        },
    })
}

/// Finds the compression of a tar archive.
fn tar_container(
    volumes: &Volumes,
    is_compressed: bool,
    positions: Vec<u64>,
    control: &Control,
) -> Result<Container, Error> {
    let container = |format| Container::Tar {
        format,
        positions: positions.into(),
    };
    if !is_compressed {
        return Ok(container(None));
    }
    let mut magic = [0; 4];
    read_fully(&mut volumes.reader(control), &mut magic)
        .map_err(|error| volumes.read_error(control, error))?;
    let format = match magic {
        magic if magic.starts_with(&GZIP_MAGIC) => CreateFormat::TarGz,
        XZ_MAGIC => CreateFormat::TarXz,
        ZSTD_MAGIC => CreateFormat::TarZst,
        _ => return Ok(Container::OtherTar),
    };
    Ok(container(Some(format)))
}

/// Returns the data of a tar archive without its compression.
pub(crate) fn open_tar(volumes: &Volumes, control: &Control) -> Result<Box<dyn Read>, Error> {
    let source = decompress(volumes, volumes.reader(control), control)?;
    Ok(match source {
        Source::File { reader, .. } => Box::new(reader),
        Source::Decompressed(stream) => stream,
    })
}

/// Calls `each` with the data of a tar archive without its compression.
pub(crate) fn read_tar(
    volumes: &Volumes,
    control: &Control,
    each: &mut dyn FnMut(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut source = open_tar(volumes, control)?;
    let mut buffer = vec![0; BUFFER_SIZE];
    loop {
        let count = read_fully(&mut source, &mut buffer)
            .map_err(|error| volumes.read_error(control, error))?;
        if count == 0 {
            return Ok(());
        }
        each(&buffer[..count])?;
    }
}

/// Shortens the name from libarchive, such as "ZIP 2.0 (deflation)".
fn format_label(name: &str) -> String {
    /// Parts of the names, and their labels. The first match counts.
    const LABELS: [(&str, &str); 10] = [
        ("ZIP", "ZIP"),
        ("RAR", RAR),
        ("CAB", "CAB"),
        ("lha", "LHA"),
        ("ISO9660", "ISO 9660"),
        ("xar", "XAR"),
        ("cpio", "cpio"),
        ("tar", "tar"),
        ("pax", "tar"),
        ("ar (", "ar"),
    ];
    LABELS
        .iter()
        .find_map(|(part, label)| name.contains(part).then_some(*label))
        .unwrap_or(name)
        .to_owned()
}

/// Returns whether the name of a compressed file announces a tar archive.
fn has_tar_name(path: &Path) -> bool {
    /// The short forms of extensions such as ".tar.gz".
    const SHORT: [&str; 7] = ["taz", "tbz", "tbz2", "tgz", "tlz", "txz", "tzst"];
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_ascii_lowercase();
    name.contains(".tar")
        || name
            .rsplit('.')
            .next()
            .is_some_and(|end| SHORT.contains(&end))
}

/// Describes the content of a compressed file such as "a.txt.gz".
fn single_file(volumes: &Volumes) -> Record {
    Record {
        name: RawName::Unicode(volumes::stem(volumes.first())),
        kind: RecordKind::File,
        size: None,
        compressed_size: Some(volumes.length()),
        modified: None,
        mode: None,
        is_encrypted: false,
        is_from_windows: false,
        is_apple_double: None,
    }
}

fn to_record(header: Header, format: &str) -> Record {
    let has_unicode = UNICODE_FORMATS.iter().any(|name| format.contains(name));
    let name = |name: Vec<u8>| {
        if !has_unicode {
            return RawName::Bytes(name);
        }
        String::from_utf8(name)
            .map_or_else(|error| RawName::Bytes(error.into_bytes()), RawName::Unicode)
    };
    let has_data = |size: &u64| match header.kind {
        Kind::File => true,
        Kind::HardLink(_) => {
            *size > 0 && LINK_DATA_FORMATS.iter().any(|name| format.contains(name))
        }
        _ => false,
    };
    let size = header.size.filter(has_data);
    Record {
        name: name(header.name),
        kind: match header.kind {
            Kind::File => RecordKind::File,
            Kind::Directory => RecordKind::Folder,
            Kind::Symlink(target) => RecordKind::Symlink(Some(name(target))),
            Kind::HardLink(target) => RecordKind::HardLink(name(target)),
            Kind::Special => RecordKind::Special,
        },
        size,
        compressed_size: None,
        modified: header.modified.and_then(|(seconds, nanoseconds)| {
            let nanoseconds = i32::try_from(nanoseconds).ok()?;
            Timestamp::new(seconds, nanoseconds).ok()
        }),
        mode: Some(permissions(header.mode.into())).filter(|mode| *mode != 0),
        is_encrypted: header.is_encrypted,
        is_from_windows: WINDOWS_FORMATS.iter().any(|name| format.starts_with(name)),
        is_apple_double: None,
    }
}

impl Decoder for LibraryDecoder {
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
            checks_end,
        } = request;
        let source = match decompress(volumes, reader, control)? {
            Source::Decompressed(mut stream) if self.is_single_file => {
                if wanted.take(0) {
                    each(0, &mut |buffer| {
                        stream
                            .read(buffer)
                            .map_err(|error| volumes.read_error(control, error))
                    })?;
                }
                return Ok(());
            }
            source => source,
        };
        let Input {
            mut reader, stream, ..
        } = open(volumes, source, password, control)?;
        let mut index = 0;
        while !wanted.is_empty() {
            control.check()?;
            let header = reader
                .next_header()
                .map_err(|error| to_error(volumes, control, error))?;
            if header.is_none() {
                // libarchive returns no entry for an empty compressed file.
                if self.is_single_file && wanted.take(index) {
                    each(index, &mut |_| Ok(0))?;
                }
                break;
            }
            if wanted.take(index) {
                let flow = each(index, &mut |buffer| {
                    reader
                        .read_data(buffer)
                        .map_err(|error| to_error(volumes, control, error))
                })?;
                if flow == Flow::Stop {
                    return Ok(());
                }
            }
            index += 1;
        }
        if let Some(mut stream) = stream.filter(|_| checks_end) {
            io::copy(&mut stream, &mut io::sink())
                .map_err(|error| volumes.read_error(control, error))?;
        }
        Ok(())
    }
}

/// Finds the meaning of an error. libarchive has no codes for these cases.
pub(crate) fn to_error(
    volumes: &Volumes,
    control: &Control,
    error: valise_libarchive::Error,
) -> Error {
    let message = match error {
        valise_libarchive::Error::Io(error) => return volumes.read_error(control, error),
        valise_libarchive::Error::Archive { message, .. } => message,
    };
    let lowercase = message.to_ascii_lowercase();
    let contains = |words: &[&str]| words.iter().any(|word| lowercase.contains(word));
    if lowercase.contains("unrecognized archive format") {
        Error::NotAnArchive(volumes.first().to_owned())
    } else if lowercase.contains("incorrect passphrase") {
        Error::WrongPassword
    } else if lowercase.contains("passphrase required") {
        Error::PasswordRequired
    } else if lowercase.contains("rar encryption") {
        rar::encryption_error()
    } else if lowercase.contains("encrypt") {
        Error::unsupported_encryption()
    } else if contains(&["unsupported", "not supported", "unavailable"]) {
        Error::Unsupported(format!("Valise cannot read this archive: {message}"))
    } else {
        Error::damaged(message)
    }
}
