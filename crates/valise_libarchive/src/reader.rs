//! Reads archives.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    fmt,
    io::{self, Read, Seek, SeekFrom},
    marker::PhantomData,
    ptr,
};

use libc::ssize_t;

use crate::{
    Error,
    ffi::{
        self, AE_IFDIR, AE_IFLNK, AE_IFREG, ARCHIVE_EOF, ARCHIVE_FAILED, ARCHIVE_FATAL,
        ARCHIVE_FILTER_NONE, ARCHIVE_FORMAT_BASE_MASK, ARCHIVE_FORMAT_EMPTY, ARCHIVE_FORMAT_RAW,
        ARCHIVE_OK, ARCHIVE_WARN, Archive, Entry,
    },
    locale::with_utf8,
};

/// The number of bytes that libarchive gets at once.
const BLOCK_SIZE: usize = 256 * 1024;

/// A function that makes a format or a filter known to an archive.
type Support = unsafe extern "C" fn(*mut Archive) -> c_int;

/// The filters. No filter starts a program.
const FILTERS: [Support; 6] = [
    ffi::archive_read_support_filter_bzip2,
    ffi::archive_read_support_filter_compress,
    ffi::archive_read_support_filter_gzip,
    ffi::archive_read_support_filter_lzip,
    ffi::archive_read_support_filter_lzma,
    ffi::archive_read_support_filter_xz,
];

/// The formats. No format reads other files, as mtree does.
const FORMATS: [Support; 13] = [
    ffi::archive_read_support_format_7zip,
    ffi::archive_read_support_format_ar,
    ffi::archive_read_support_format_cab,
    ffi::archive_read_support_format_cpio,
    ffi::archive_read_support_format_empty,
    ffi::archive_read_support_format_iso9660,
    ffi::archive_read_support_format_lha,
    ffi::archive_read_support_format_rar,
    ffi::archive_read_support_format_rar5,
    ffi::archive_read_support_format_raw,
    ffi::archive_read_support_format_tar,
    ffi::archive_read_support_format_xar,
    ffi::archive_read_support_format_zip,
];

/// The formats that return the data without a change.
const RAW_FORMATS: [Support; 2] = [
    ffi::archive_read_support_format_empty,
    ffi::archive_read_support_format_raw,
];

/// The formats in which libarchive hides the items with the metadata of the Mac, such as
/// "._a".
const FORMATS_WITH_METADATA: [&CStr; 2] = [c"tar", c"zip"];

/// A stream that can change its position.
pub trait Seekable: Read + Seek {}

impl<T: Read + Seek> Seekable for T {}

enum Input<'a> {
    Stream(Box<dyn Read + 'a>),
    File(Box<dyn Seekable + 'a>),
}

/// The state that the callbacks of libarchive receive.
struct Client<'a> {
    input: Input<'a>,
    block: Box<[u8]>,
    /// The error that the input returned. libarchive knows only its code.
    error: Option<io::Error>,
}

/// Reads the entries of an archive in their order.
pub struct Reader<'a> {
    archive: *mut Archive,
    entry: *mut Entry,
    /// The callbacks use this value, so it stays in the same place.
    client: *mut Client<'a>,
    _client: PhantomData<Client<'a>>,
}

/// The type of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A file with data.
    File,
    /// A folder.
    Directory,
    /// A symbolic link with its target.
    Symlink(Vec<u8>),
    /// Another name of an earlier entry.
    HardLink(Vec<u8>),
    /// A device, a pipe, or a socket.
    Special,
}

/// The description of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// The path. A format with Unicode names returns UTF-8 in the form NFD. All
    /// other formats return the bytes of the archive without a change.
    pub name: Vec<u8>,
    /// The type of the entry.
    pub kind: Kind,
    /// The size of the data. Some archives do not contain it.
    pub size: Option<u64>,
    /// The time of the last change in seconds since 1970, and the nanoseconds.
    pub modified: Option<(i64, u32)>,
    /// The permissions without the type.
    pub mode: u16,
    /// Whether the entry needs a password.
    pub is_encrypted: bool,
}

impl<'a> Reader<'a> {
    /// Opens an archive that the caller can read only from the start to the end.
    ///
    /// # Errors
    ///
    /// Returns an error if the format is unknown or if `input` fails.
    pub fn from_stream(input: impl Read + 'a, password: Option<&str>) -> Result<Self, Error> {
        Self::open(Input::Stream(Box::new(input)), password, &FORMATS)
    }

    /// Opens an archive. Some formats, such as ISO 9660, need the ability to
    /// change the position.
    ///
    /// # Errors
    ///
    /// Returns an error if the format is unknown or if `input` fails.
    pub fn from_file(input: impl Seekable + 'a, password: Option<&str>) -> Result<Self, Error> {
        Self::open(Input::File(Box::new(input)), password, &FORMATS)
    }

    fn open(input: Input<'a>, password: Option<&str>, formats: &[Support]) -> Result<Self, Error> {
        let is_seekable = matches!(input, Input::File(_));
        let client = Box::into_raw(Box::new(Client {
            input,
            block: vec![0; BLOCK_SIZE].into_boxed_slice(),
            error: None,
        }));
        // SAFETY: The function has no conditions.
        let (archive, entry) = unsafe { (ffi::archive_read_new(), ffi::archive_entry_new()) };
        let reader = Self {
            archive,
            entry,
            client,
            _client: PhantomData,
        };
        assert!(
            !archive.is_null() && !entry.is_null(),
            "libarchive has no memory"
        );
        for support in FILTERS.iter().chain(formats) {
            // SAFETY: The archive is new, and the reader frees it later.
            reader.check(unsafe { support(archive) })?;
        }
        for format in FORMATS_WITH_METADATA {
            // The reader without other formats does not know them.
            if formats.len() < FORMATS.len() {
                break;
            }
            // SAFETY: The archive is new, and the texts end with a zero byte. The value null
            // turns the option off.
            reader.check(unsafe {
                ffi::archive_read_set_format_option(
                    archive,
                    format.as_ptr(),
                    c"mac-ext".as_ptr(),
                    ptr::null(),
                )
            })?;
        }
        if let Some(password) = password.and_then(|password| CString::new(password).ok())
            && !password.is_empty()
        {
            // SAFETY: The archive is new. libarchive copies the text.
            let code = unsafe { ffi::archive_read_add_passphrase(archive, password.as_ptr()) };
            reader.check(code)?;
        }
        // SAFETY: `client` lives until the reader frees the archive. The types of
        // the callbacks match the declarations.
        unsafe {
            reader.check(ffi::archive_read_set_callback_data(archive, client.cast()))?;
            reader.check(ffi::archive_read_set_read_callback(archive, read))?;
            if is_seekable {
                reader.check(ffi::archive_read_set_seek_callback(archive, seek))?;
            }
            reader.check(with_utf8(|| ffi::archive_read_open1(archive)))?;
        }
        Ok(reader)
    }

    /// Reads the description of the next entry. Skips the remaining data of the
    /// current entry. Returns `None` at the end of the archive.
    ///
    /// # Errors
    ///
    /// Returns an error if the description is damaged. The reader can continue
    /// unless the error is fatal.
    pub fn next_header(&mut self) -> Result<Option<Header>, Error> {
        with_utf8(|| {
            // SAFETY: The archive is open, and the entry is valid.
            let code = unsafe { ffi::archive_read_next_header2(self.archive, self.entry) };
            if code == ARCHIVE_EOF {
                return Ok(None);
            }
            self.check(code)?;
            Ok(Some(self.header()))
        })
    }

    /// Returns the position of the current header in the decompressed archive. The additional
    /// headers of a tar archive belong to the header after them. After the last entry, the
    /// function returns the position of the end marker.
    pub fn header_position(&self) -> u64 {
        // SAFETY: The archive is open.
        let position = unsafe { ffi::archive_read_header_position(self.archive) };
        u64::try_from(position).unwrap_or_default()
    }

    fn header(&self) -> Header {
        let entry = self.entry;
        // SAFETY: The entry is valid. The returned texts end with a zero byte, and
        // stay valid until the next change of the entry.
        unsafe {
            let bytes = |text: *const c_char| {
                (!text.is_null()).then(|| CStr::from_ptr(text).to_bytes().to_vec())
            };
            let kind = if let Some(target) = bytes(ffi::archive_entry_hardlink(entry)) {
                Kind::HardLink(target)
            } else {
                match ffi::archive_entry_filetype(entry) {
                    // Some formats, such as raw data, have no type.
                    AE_IFREG | 0 => Kind::File,
                    AE_IFDIR => Kind::Directory,
                    AE_IFLNK => {
                        Kind::Symlink(bytes(ffi::archive_entry_symlink(entry)).unwrap_or_default())
                    }
                    _ => Kind::Special,
                }
            };
            Header {
                name: bytes(ffi::archive_entry_pathname(entry)).unwrap_or_default(),
                kind,
                size: (ffi::archive_entry_size_is_set(entry) != 0)
                    .then(|| u64::try_from(ffi::archive_entry_size(entry)).unwrap_or_default()),
                modified: (ffi::archive_entry_mtime_is_set(entry) != 0).then(|| {
                    let nanoseconds = ffi::archive_entry_mtime_nsec(entry);
                    (
                        ffi::archive_entry_mtime(entry),
                        u32::try_from(nanoseconds).unwrap_or_default(),
                    )
                }),
                mode: ffi::archive_entry_perm(entry),
                is_encrypted: ffi::archive_entry_is_encrypted(entry) != 0,
            }
        }
    }

    /// Reads data of the current entry. Returns 0 at the end of the entry.
    ///
    /// # Errors
    ///
    /// Returns an error if the data is damaged or if it needs a password.
    pub fn read_data(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        // SAFETY: The archive is open. The buffer has the given size.
        let count = with_utf8(|| unsafe {
            ffi::archive_read_data(self.archive, buffer.as_mut_ptr().cast(), buffer.len())
        });
        usize::try_from(count).map_err(|_| {
            // The negative numbers are codes, which fit into the type.
            self.failure(c_int::try_from(count).unwrap_or(ARCHIVE_FATAL))
        })
    }

    /// Returns the name of the format after the first header, such as
    /// "RAR5".
    pub fn format_name(&self) -> String {
        // SAFETY: The archive is valid. The text is constant.
        unsafe {
            let name = ffi::archive_format_name(self.archive);
            if name.is_null() {
                return String::new();
            }
            CStr::from_ptr(name).to_string_lossy().into_owned()
        }
    }

    /// Returns whether no format matched, so the only entry is the data itself. A
    /// reader without data returns no entry.
    pub fn is_raw(&self) -> bool {
        // SAFETY: The archive is valid.
        let format = unsafe { ffi::archive_format(self.archive) };
        matches!(
            format & ARCHIVE_FORMAT_BASE_MASK,
            ARCHIVE_FORMAT_RAW | ARCHIVE_FORMAT_EMPTY
        )
    }

    /// Returns whether libarchive decompresses the whole archive.
    pub fn is_compressed(&self) -> bool {
        // SAFETY: The archive is valid. The index 0 is the outermost filter.
        unsafe { ffi::archive_filter_code(self.archive, 0) != ARCHIVE_FILTER_NONE }
    }

    /// Turns the code of a function into a result. A warning is not an error.
    fn check(&self, code: c_int) -> Result<(), Error> {
        match code {
            ARCHIVE_OK | ARCHIVE_WARN => Ok(()),
            code => Err(self.failure(code)),
        }
    }

    fn failure(&self, code: c_int) -> Error {
        // SAFETY: Only the callbacks use the client, and no callback runs now.
        let error = unsafe { (*self.client).error.take() };
        match error {
            Some(error) => Error::Io(error),
            None => Error::last(self.archive, code.min(ARCHIVE_FAILED)),
        }
    }
}

/// Decompresses a stream, and ignores the format of the content. The end of the
/// stream shows whether the checksums are right.
#[derive(Debug)]
pub struct Decompressor<'a> {
    /// `None` means that the content is empty.
    reader: Option<Reader<'a>>,
}

impl<'a> Decompressor<'a> {
    /// Finds the compression of a stream.
    ///
    /// # Errors
    ///
    /// Returns an error if `input` fails or if the first data is damaged.
    pub fn new(input: impl Read + 'a) -> Result<Self, Error> {
        let mut reader = Reader::open(Input::Stream(Box::new(input)), None, &RAW_FORMATS)?;
        let has_data = reader.next_header()?.is_some();
        Ok(Self {
            reader: has_data.then_some(reader),
        })
    }
}

impl Read for Decompressor<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match &mut self.reader {
            Some(reader) => reader.read_data(buffer).map_err(|error| match error {
                Error::Io(error) => error,
                error @ Error::Archive { .. } => io::Error::new(io::ErrorKind::InvalidData, error),
            }),
            None => Ok(0),
        }
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        // SAFETY: The reader owns the three values, and frees them once. The
        // archive can still call the callbacks, so the client is the last one.
        unsafe {
            ffi::archive_entry_free(self.entry);
            ffi::archive_read_free(self.archive);
            drop(Box::from_raw(self.client));
        }
    }
}

impl fmt::Debug for Reader<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Reader")
            .field("format", &self.format_name())
            .finish_non_exhaustive()
    }
}

/// Gives the next block of the input to libarchive.
unsafe extern "C" fn read(
    archive: *mut Archive,
    client: *mut c_void,
    block: *mut *const c_void,
) -> ssize_t {
    // SAFETY: `open` registers this type. libarchive runs one callback at a time.
    let client = unsafe { &mut *client.cast::<Client<'_>>() };
    let result = loop {
        let result = match &mut client.input {
            Input::Stream(input) => input.read(&mut client.block),
            Input::File(input) => input.read(&mut client.block),
        };
        match result {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => break result,
        }
    };
    match result {
        Ok(count) => {
            // SAFETY: libarchive passes a valid place for the pointer. It uses the
            // block only until the next call.
            unsafe { *block = client.block.as_ptr().cast() };
            ssize_t::try_from(count).expect("a block is small")
        }
        Err(error) => {
            // SAFETY: The archive is valid during the callback.
            unsafe { report(archive, client, error) };
            ARCHIVE_FATAL as ssize_t
        }
    }
}

/// Changes the position of the input for libarchive.
unsafe extern "C" fn seek(
    archive: *mut Archive,
    client: *mut c_void,
    offset: i64,
    origin: c_int,
) -> i64 {
    // SAFETY: `open` registers this type. libarchive runs one callback at a time.
    let client = unsafe { &mut *client.cast::<Client<'_>>() };
    let position = match origin {
        libc::SEEK_SET => SeekFrom::Start(u64::try_from(offset).unwrap_or_default()),
        libc::SEEK_CUR => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    };
    let result = match &mut client.input {
        Input::Stream(_) => Err(io::ErrorKind::Unsupported.into()),
        Input::File(input) => input.seek(position),
    };
    match result {
        Ok(position) => i64::try_from(position).unwrap_or(i64::from(ARCHIVE_FATAL)),
        Err(error) => {
            // SAFETY: The archive is valid during the callback.
            unsafe { report(archive, client, error) };
            i64::from(ARCHIVE_FATAL)
        }
    }
}

/// Keeps the error for the caller, and tells libarchive about it.
unsafe fn report(archive: *mut Archive, client: &mut Client<'_>, error: io::Error) {
    let code = error.raw_os_error().unwrap_or(libc::EIO);
    client.error = Some(error);
    // SAFETY: The caller passes a valid archive. A null format sets no text.
    unsafe { ffi::archive_set_error(archive, code, ptr::null()) };
}
