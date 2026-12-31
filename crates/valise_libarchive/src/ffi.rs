//! The functions of libarchive 3.7 that this crate uses.
//!
//! The declarations follow `archive.h` and `archive_entry.h` of libarchive 3.7.4.

use std::{
    ffi::{c_char, c_int, c_long, c_uint, c_void},
    marker::{PhantomData, PhantomPinned},
};

use libc::{mode_t, off_t, ssize_t, time_t};

/// An archive that libarchive reads or writes.
#[repr(C)]
pub struct Archive {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// The header of one item.
#[repr(C)]
pub struct Entry {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

pub const ARCHIVE_EOF: c_int = 1;
pub const ARCHIVE_OK: c_int = 0;
pub const ARCHIVE_WARN: c_int = -20;
pub const ARCHIVE_FAILED: c_int = -25;
pub const ARCHIVE_FATAL: c_int = -30;

/// The filter code for data without compression.
pub const ARCHIVE_FILTER_NONE: c_int = 0;
/// The mask that removes the variant from a format code.
pub const ARCHIVE_FORMAT_BASE_MASK: c_int = 0xff0000;
pub const ARCHIVE_FORMAT_EMPTY: c_int = 0x60000;
pub const ARCHIVE_FORMAT_RAW: c_int = 0x90000;

pub const AE_IFREG: mode_t = 0o100_000;
pub const AE_IFLNK: mode_t = 0o120_000;
pub const AE_IFDIR: mode_t = 0o040_000;

pub type ReadCallback =
    unsafe extern "C" fn(*mut Archive, *mut c_void, *mut *const c_void) -> ssize_t;
pub type SeekCallback = unsafe extern "C" fn(*mut Archive, *mut c_void, i64, c_int) -> i64;
pub type WriteCallback =
    unsafe extern "C" fn(*mut Archive, *mut c_void, *const c_void, usize) -> ssize_t;
/// The type of the callbacks that open and close a stream.
pub type StreamCallback = unsafe extern "C" fn(*mut Archive, *mut c_void) -> c_int;

#[link(name = "archive")]
unsafe extern "C" {
    pub fn archive_error_string(archive: *mut Archive) -> *const c_char;
    pub fn archive_set_error(archive: *mut Archive, code: c_int, format: *const c_char, ...);
    pub fn archive_format(archive: *mut Archive) -> c_int;
    pub fn archive_format_name(archive: *mut Archive) -> *const c_char;
    pub fn archive_filter_code(archive: *mut Archive, index: c_int) -> c_int;

    pub fn archive_read_new() -> *mut Archive;
    pub fn archive_read_free(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_bzip2(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_compress(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_gzip(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_lzip(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_lzma(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_filter_xz(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_7zip(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_ar(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_cab(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_cpio(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_empty(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_iso9660(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_lha(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_rar(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_rar5(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_raw(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_tar(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_xar(archive: *mut Archive) -> c_int;
    pub fn archive_read_support_format_zip(archive: *mut Archive) -> c_int;
    pub fn archive_read_set_format_option(
        archive: *mut Archive,
        module: *const c_char,
        option: *const c_char,
        value: *const c_char,
    ) -> c_int;
    pub fn archive_read_add_passphrase(archive: *mut Archive, passphrase: *const c_char) -> c_int;
    pub fn archive_read_set_callback_data(archive: *mut Archive, data: *mut c_void) -> c_int;
    pub fn archive_read_set_read_callback(archive: *mut Archive, callback: ReadCallback) -> c_int;
    pub fn archive_read_set_seek_callback(archive: *mut Archive, callback: SeekCallback) -> c_int;
    pub fn archive_read_open1(archive: *mut Archive) -> c_int;
    pub fn archive_read_next_header2(archive: *mut Archive, entry: *mut Entry) -> c_int;
    pub fn archive_read_data(archive: *mut Archive, buffer: *mut c_void, size: usize) -> ssize_t;

    pub fn archive_write_new() -> *mut Archive;
    pub fn archive_write_free(archive: *mut Archive) -> c_int;
    pub fn archive_write_close(archive: *mut Archive) -> c_int;
    pub fn archive_write_set_format_pax_restricted(archive: *mut Archive) -> c_int;
    pub fn archive_write_set_format_option(
        archive: *mut Archive,
        module: *const c_char,
        option: *const c_char,
        value: *const c_char,
    ) -> c_int;
    pub fn archive_write_set_bytes_in_last_block(archive: *mut Archive, bytes: c_int) -> c_int;
    pub fn archive_write_open(
        archive: *mut Archive,
        data: *mut c_void,
        open: Option<StreamCallback>,
        write: WriteCallback,
        close: Option<StreamCallback>,
    ) -> c_int;
    pub fn archive_write_header(archive: *mut Archive, entry: *mut Entry) -> c_int;
    pub fn archive_write_data(archive: *mut Archive, buffer: *const c_void, size: usize)
    -> ssize_t;
    pub fn archive_write_finish_entry(archive: *mut Archive) -> c_int;

    pub fn archive_entry_new() -> *mut Entry;
    pub fn archive_entry_free(entry: *mut Entry);
    pub fn archive_entry_pathname(entry: *mut Entry) -> *const c_char;
    pub fn archive_entry_hardlink(entry: *mut Entry) -> *const c_char;
    pub fn archive_entry_symlink(entry: *mut Entry) -> *const c_char;
    pub fn archive_entry_filetype(entry: *mut Entry) -> mode_t;
    pub fn archive_entry_perm(entry: *mut Entry) -> mode_t;
    pub fn archive_entry_size(entry: *mut Entry) -> i64;
    pub fn archive_entry_size_is_set(entry: *mut Entry) -> c_int;
    pub fn archive_entry_mtime(entry: *mut Entry) -> time_t;
    pub fn archive_entry_mtime_nsec(entry: *mut Entry) -> c_long;
    pub fn archive_entry_mtime_is_set(entry: *mut Entry) -> c_int;
    pub fn archive_entry_is_encrypted(entry: *mut Entry) -> c_int;
    pub fn archive_entry_set_pathname(entry: *mut Entry, name: *const c_char);
    pub fn archive_entry_set_hardlink(entry: *mut Entry, target: *const c_char);
    pub fn archive_entry_set_symlink(entry: *mut Entry, target: *const c_char);
    pub fn archive_entry_set_filetype(entry: *mut Entry, kind: c_uint);
    pub fn archive_entry_set_perm(entry: *mut Entry, mode: mode_t);
    pub fn archive_entry_set_size(entry: *mut Entry, size: i64);
    pub fn archive_entry_sparse_clear(entry: *mut Entry);
    pub fn archive_entry_set_mtime(entry: *mut Entry, seconds: time_t, nanoseconds: c_long);
}

/// The type of an offset in libarchive is always 64 bits wide.
const _: () = assert!(size_of::<off_t>() == size_of::<i64>());
