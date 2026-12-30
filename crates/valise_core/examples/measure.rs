//! Measures the speed of the main functions.
//!
//! ```sh
//! cargo run --release -p valise_core --example measure -- <folder or archive>...
//! ```
//!
//! For a folder, the program creates one archive of each format in a temporary
//! folder, and extracts it again. For an archive, it lists, verifies, and extracts
//! the content.

use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Instant,
};

use valise_core::{
    Archive, Control, CreateFormat, CreateOptions, Error, ExtractOptions, OpenOptions, Selection,
    create,
};

fn main() -> Result<(), Error> {
    let control = Control::default();
    let temporary = tempfile::tempdir().expect("a temporary folder");
    for (index, path) in env::args_os().skip(1).map(PathBuf::from).enumerate() {
        println!("{}", path.display());
        if !path.is_dir() {
            read(&path, temporary.path(), &control)?;
            continue;
        }
        for format in CreateFormat::ALL {
            let name = format!("{index}.{}", format.extension());
            let archive = temporary.path().join(name);
            let options = CreateOptions {
                format,
                exclusions: Vec::new(),
                ..CreateOptions::default()
            };
            let sources = std::slice::from_ref(&path);
            let result = measure(&format!("create {}", format.extension()), || {
                create(sources, &archive, &options, &control)
            })?;
            println!(
                "    {} files, {} MB to {} MB",
                result.files,
                result.bytes / 1_000_000,
                result.archive_size / 1_000_000
            );
            read(&archive, temporary.path(), &control)?;
        }
    }
    Ok(())
}

fn read(path: &Path, temporary: &Path, control: &Control) -> Result<(), Error> {
    let options = OpenOptions::default();
    let archive = measure("  list", || Archive::open(path, &options, control))?;
    println!("    {} items", archive.entries().len());
    measure("  verify", || archive.verify(None, control))?;
    let out = temporary.join("out");
    let options = ExtractOptions {
        allows_suspicious_size: true,
        ..ExtractOptions::default()
    };
    measure("  extract", || {
        archive.extract(&Selection::All, &out, &options, control)
    })?;
    fs::remove_dir_all(&out).map_err(|source| Error::File { path: out, source })
}

fn measure<T>(name: &str, call: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let start = Instant::now();
    let result = call()?;
    println!("  {name}: {:.2} s", start.elapsed().as_secs_f64());
    Ok(result)
}
