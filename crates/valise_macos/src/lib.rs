//! The macOS functions that Valise needs.
//!
//! This crate contains all calls to the frameworks of macOS, and the `unsafe` code for
//! them. Only `valise_libarchive` contains other `unsafe` code. This crate does not depend
//! on a user interface framework.

mod defaults;
mod drag;
mod file_types;
mod files;
mod instance;
mod metadata;
mod services;
mod termination;

pub use defaults::{read_text, write_text};
pub use drag::{PromisedFile, Reply, drag_files};
pub use file_types::{app_name, apps_for, own_app, set_default_app};
pub use files::{TrashFailure, file_from_url, move_to_trash, preferred_language, reveal_in_finder};
pub use instance::show_earlier_instance;
pub use metadata::{copy_access_list, pack_metadata, unpack_access_list, unpack_attributes};
pub use services::{Service, provide_services};
pub use termination::ask_before_quit;
