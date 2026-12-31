//! Writes tar archives.

use std::{
    ffi::{CString, c_int, c_void},
    fmt,
    io::{self, Write},
    marker::PhantomData,
    ptr, slice,
};

use libc::ssize_t;

use crate::{
    Error, Kind, Reader,
    ffi::{
        self, AE_IFDIR, AE_IFLNK, AE_IFREG, ARCHIVE_FATAL, ARCHIVE_OK, ARCHIVE_WARN, Archive, Entry,
    },
    locale::with_utf8,
};

/// An entry for [`Writer::start`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEntry<'a> {
    /// The path with "/" between the parts.
    pub name: &'a str,
    /// The type of the entry.
    pub kind: NewKind<'a>,
    /// The time of the last change in seconds since 1970, and the nanoseconds.
    pub modified: (i64, u32),
    /// The permissions without the type.
    pub mode: u16,
}

/// The type of a new entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKind<'a> {
    /// A file with the given size. The caller must write as many bytes.
    File(u64),
    /// A folder.
    Directory,
    /// A symbolic link with its target.
    Symlink(&'a str),
}

struct Client<'a> {
    output: Box<dyn Write + 'a>,
    error: Option<io::Error>,
}

/// Writes a tar archive in the pax format without a compression. The archive contains no names and no
/// numbers of users.
pub struct Writer<'a> {
    archive: *mut Archive,
    entry: *mut Entry,
    /// The callback uses this value, so it stays in the same place.
    client: *mut Client<'a>,
    _client: PhantomData<Client<'a>>,
}

impl<'a> Writer<'a> {
    /// Starts an archive.
    ///
    /// # Errors
    ///
    /// Returns an error if `output` fails.
    pub fn new(output: impl Write + 'a) -> Result<Self, Error> {
        let client = Box::into_raw(Box::new(Client {
            output: Box::new(output),
            error: None,
        }));
        // SAFETY: The functions have no conditions.
        let (archive, entry) = unsafe { (ffi::archive_write_new(), ffi::archive_entry_new()) };
        let writer = Self {
            archive,
            entry,
            client,
            _client: PhantomData,
        };
        assert!(
            !archive.is_null() && !entry.is_null(),
            "libarchive has no memory"
        );
        // SAFETY: The archive is new. All texts end with a zero byte, and
        // libarchive copies them. `client` lives until the writer frees the
        // archive.
        unsafe {
            writer.check(ffi::archive_write_set_format_pax_restricted(archive))?;
            writer.check(ffi::archive_write_set_format_option(
                archive,
                c"pax".as_ptr(),
                c"hdrcharset".as_ptr(),
                c"UTF-8".as_ptr(),
            ))?;
            // The default fills the last block, which only tapes need.
            writer.check(ffi::archive_write_set_bytes_in_last_block(archive, 1))?;
            writer.check(ffi::archive_write_open(
                archive,
                client.cast(),
                None,
                write,
                None,
            ))?;
        }
        Ok(writer)
    }

    /// Starts the next entry.
    ///
    /// # Errors
    ///
    /// Returns an error if a name contains a zero byte or if the output fails.
    pub fn start(&mut self, entry: &NewEntry<'_>) -> Result<(), Error> {
        let text = |text: &str| CString::new(text).map_err(|error| Error::Io(error.into()));
        let name = text(entry.name)?;
        let (kind, size) = match entry.kind {
            NewKind::File(size) => (AE_IFREG, size),
            NewKind::Directory => (AE_IFDIR, 0),
            NewKind::Symlink(_) => (AE_IFLNK, 0),
        };
        let (seconds, nanoseconds) = entry.modified;
        // The functions with the suffix `_utf8` would change the names to NFD, which
        // Windows shows as separate characters. The others copy the bytes.
        // SAFETY: The entry is new and valid. libarchive copies the texts.
        let code = unsafe {
            ffi::archive_entry_free(self.entry);
            self.entry = ffi::archive_entry_new();
            assert!(!self.entry.is_null(), "libarchive has no memory");
            ffi::archive_entry_set_pathname(self.entry, name.as_ptr());
            ffi::archive_entry_set_filetype(self.entry, kind.into());
            ffi::archive_entry_set_perm(self.entry, entry.mode);
            ffi::archive_entry_set_size(self.entry, i64::try_from(size).unwrap_or(i64::MAX));
            ffi::archive_entry_set_mtime(self.entry, seconds, nanoseconds.into());
            if let NewKind::Symlink(target) = entry.kind {
                let target = text(target)?;
                ffi::archive_entry_set_symlink(self.entry, target.as_ptr());
            }
            with_utf8(|| ffi::archive_write_header(self.archive, self.entry))
        };
        self.check(code)
    }

    /// Starts an entry with the description of the current entry of a reader, for example
    /// with its owner and its extended attributes. The entry gets the given name and the
    /// given type with its target. The caller must write all data of a file.
    ///
    /// # Errors
    ///
    /// Returns an error if a name contains a zero byte or if the output fails.
    pub fn copy(&mut self, reader: &mut Reader<'_>, name: &[u8], kind: &Kind) -> Result<(), Error> {
        let text = |text: &[u8]| CString::new(text).map_err(|error| Error::Io(error.into()));
        let name = text(name)?;
        let entry = reader.entry();
        // SAFETY: The entry of the reader is valid. libarchive copies the texts. A null
        // target removes the link.
        let code = unsafe {
            ffi::archive_entry_set_pathname(entry, name.as_ptr());
            match kind {
                Kind::File => {
                    ffi::archive_entry_set_hardlink(entry, ptr::null());
                    ffi::archive_entry_set_filetype(entry, AE_IFREG.into());
                }
                Kind::Symlink(target) => {
                    ffi::archive_entry_set_symlink(entry, text(target)?.as_ptr());
                }
                Kind::HardLink(target) => {
                    ffi::archive_entry_set_hardlink(entry, text(target)?.as_ptr());
                    ffi::archive_entry_set_size(entry, 0);
                }
                Kind::Directory | Kind::Special => {}
            }
            // The caller also writes the empty parts of the file.
            ffi::archive_entry_sparse_clear(entry);
            with_utf8(|| ffi::archive_write_header(self.archive, entry))
        };
        self.check(code)
    }

    /// Writes data of the current entry.
    ///
    /// # Errors
    ///
    /// Returns an error if the output fails or if the entry is already complete.
    pub fn write_data(&mut self, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            // SAFETY: The archive is open. The data has the given size.
            let count =
                unsafe { ffi::archive_write_data(self.archive, data.as_ptr().cast(), data.len()) };
            match usize::try_from(count) {
                Ok(0) => {
                    return Err(Error::Archive {
                        message: "the file grew during the operation".to_owned(),
                        is_fatal: false,
                    });
                }
                Ok(count) => data = &data[count..],
                Err(_) => return Err(self.failure(c_int::try_from(count).unwrap_or(ARCHIVE_FATAL))),
            }
        }
        Ok(())
    }

    /// Ends the archive and writes all remaining data.
    ///
    /// # Errors
    ///
    /// Returns an error if the output fails.
    pub fn finish(self) -> Result<(), Error> {
        // SAFETY: The archive is open.
        unsafe {
            self.check(ffi::archive_write_finish_entry(self.archive))?;
            self.check(ffi::archive_write_close(self.archive))?;
            (*self.client).output.flush().map_err(Error::Io)
        }
    }

    fn check(&self, code: c_int) -> Result<(), Error> {
        match code {
            ARCHIVE_OK | ARCHIVE_WARN => Ok(()),
            code => Err(self.failure(code)),
        }
    }

    fn failure(&self, code: c_int) -> Error {
        // SAFETY: Only the callback uses the client, and no callback runs now.
        let error = unsafe { (*self.client).error.take() };
        error.map_or_else(|| Error::last(self.archive, code), Error::Io)
    }
}

impl Drop for Writer<'_> {
    fn drop(&mut self) {
        // SAFETY: The writer owns the three values, and frees them once. The
        // archive can still call the callback, so the client is the last one.
        unsafe {
            ffi::archive_entry_free(self.entry);
            ffi::archive_write_free(self.archive);
            drop(Box::from_raw(self.client));
        }
    }
}

impl fmt::Debug for Writer<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Writer").finish_non_exhaustive()
    }
}

/// Takes the next block from libarchive.
unsafe extern "C" fn write(
    archive: *mut Archive,
    client: *mut c_void,
    data: *const c_void,
    size: usize,
) -> ssize_t {
    // SAFETY: `new` registers this type. libarchive runs one callback at a time.
    let client = unsafe { &mut *client.cast::<Client<'_>>() };
    // SAFETY: libarchive passes a block with this size.
    let data = unsafe { slice::from_raw_parts(data.cast::<u8>(), size) };
    match client.output.write_all(data) {
        Ok(()) => ssize_t::try_from(size).expect("a block is small"),
        Err(error) => {
            let code = error.raw_os_error().unwrap_or(libc::EIO);
            client.error = Some(error);
            // SAFETY: The archive is valid during the callback. A null format sets
            // no text.
            unsafe { ffi::archive_set_error(archive, code, ptr::null()) };
            -1
        }
    }
}
