//! A safe wrapper of the libarchive that macOS contains.
//!
//! The crate links `/usr/lib/libarchive.2.dylib`, so Apple delivers the security
//! fixes. The SDK contains no header, so the module `ffi` declares the functions.
//! This crate contains all `unsafe` code for the library.
//!
//! [`Reader`] reads the entries of an archive in their order. [`Writer`] writes a
//! tar archive, and can copy the entries of a reader. Both use streams of the caller. A stream that reports an error
//! ends the operation with [`Error::Io`]. [`Decompressor`] reads a compressed
//! stream without a look at its content.
//!
//! The library of macOS contains no Zstandard and no LZ4. The reader never starts
//! an external program for such a file. The caller must decompress it first.

mod error;
mod ffi;
mod locale;
mod reader;
mod writer;

pub use error::Error;
pub use reader::{Decompressor, Header, Kind, Reader, Seekable};
pub use writer::{NewEntry, NewKind, Writer};
