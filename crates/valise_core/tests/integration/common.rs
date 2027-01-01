//! Functions for all tests.

use std::{
    fs,
    io::{Cursor, Write as _},
    path::{Path, PathBuf},
    process::Command,
};

use tempfile::TempDir;
use valise_core::{
    Archive, Control, EntryId, Error, ExistingItem, ExtractOptions, Extraction, OpenOptions,
    Selection, Trash, TrashError,
};
use zip::{ZipWriter, write::SimpleFileOptions};

/// 2023-11-14 22:13:20 UTC.
pub const MODIFIED: u32 = 1_700_000_000;

pub fn folder() -> TempDir {
    tempfile::tempdir().expect("a temporary folder")
}

/// Runs a program in a folder.
pub fn run(folder: &Path, program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .env("LC_ALL", "en_US.UTF-8")
        // Without this variable, bsdtar adds files with the extended attributes.
        .env("COPYFILE_DISABLE", "1")
        .output()
        .expect("the program exists");
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn write(path: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("a new folder");
    fs::write(path, data).expect("a new file");
}

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

pub fn try_open(path: &Path) -> Result<Archive, Error> {
    Archive::open(path, &OpenOptions::default(), &Control::default())
}

pub fn open(path: &Path) -> Archive {
    try_open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub fn find(archive: &Archive, path: &str) -> EntryId {
    all(archive)
        .find(|id| archive.entry_path(*id) == path)
        .unwrap_or_else(|| panic!("{path} is not in {:?}", paths(archive)))
}

/// Returns the identifiers of all items.
pub fn all(archive: &Archive) -> impl Iterator<Item = EntryId> {
    let mut rest: Vec<EntryId> = archive.roots().iter().rev().copied().collect();
    std::iter::from_fn(move || {
        let id = rest.pop()?;
        rest.extend(archive.entry(id).children.iter().rev());
        Some(id)
    })
}

/// Returns the sorted paths of all items.
pub fn paths(archive: &Archive) -> Vec<String> {
    let mut paths: Vec<String> = all(archive).map(|id| archive.entry_path(id)).collect();
    paths.sort_unstable();
    paths
}

pub fn read_with(archive: &Archive, path: &str, password: Option<&str>) -> Result<Vec<u8>, Error> {
    let id = find(archive, path);
    let preview = archive.read(id, 10 << 20, password, &Control::default())?;
    assert!(preview.is_complete);
    Ok(preview.data)
}

pub fn read(archive: &Archive, path: &str) -> Vec<u8> {
    read_with(archive, path, None).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Extracts the whole archive with the default options.
pub fn extract(archive: &Archive, destination: &Path) -> Result<Extraction, Error> {
    let options = ExtractOptions::default();
    archive.extract(&Selection::All, destination, &options, &Control::default())
}

/// Extracts the whole archive, and returns the content of the folder as in [`tree`].
pub fn extract_with_password(
    archive: &Archive,
    destination: &Path,
    password: Option<&str>,
) -> Result<Vec<String>, Error> {
    let options = ExtractOptions {
        password: password.map(str::to_owned),
        ..ExtractOptions::default()
    };
    archive.extract(&Selection::All, destination, &options, &Control::default())?;
    Ok(tree(destination))
}

/// A trash in a folder. The second value lists its content as in [`tree`].
pub fn trash(folder: &Path) -> (Trash, impl Fn() -> Vec<String> + use<>) {
    let place = folder.join("trash");
    fs::create_dir_all(&place).expect("a new folder");
    let content = place.clone();
    let trash = Trash::new(move |item| {
        let name = item.file_name().expect("a name");
        fs::rename(item, place.join(name)).map_err(|error| TrashError::Failed(error.to_string()))
    });
    (trash, move || tree(&content))
}

/// The trash of a volume that has none.
pub fn no_trash() -> Trash {
    Trash::new(|_| Err(TrashError::Missing("The volume has no trash.".to_owned())))
}

/// Returns the existing items that an operation did not replace.
pub fn not_replaced(error: Error) -> Vec<ExistingItem> {
    match error {
        Error::NotReplaced { items, .. } => items,
        error => panic!("{error}"),
    }
}

/// Describes all items of a folder, for example "a/b.txt=content", "a/", and
/// "link->target".
pub fn tree(folder: &Path) -> Vec<String> {
    fn add(folder: &Path, prefix: &str, items: &mut Vec<String>) {
        for item in fs::read_dir(folder).expect("a folder") {
            let item = item.expect("an item");
            let path = format!("{prefix}{}", item.file_name().to_string_lossy());
            let kind = item.file_type().expect("a type");
            if kind.is_symlink() {
                let target = fs::read_link(item.path()).expect("a link");
                items.push(format!("{path}->{}", target.display()));
            } else if kind.is_dir() {
                items.push(format!("{path}/"));
                add(&item.path(), &format!("{path}/"), items);
            } else {
                let content = fs::read(item.path()).expect("a file");
                items.push(format!("{path}={}", String::from_utf8_lossy(&content)));
            }
        }
    }
    let mut items = Vec::new();
    add(folder, "", &mut items);
    items.sort_unstable();
    items
}

/// Returns bytes that no program can compress.
pub fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    })
    .flatten()
    .take(length)
    .collect()
}

/// A record of a tar archive for [`tar`].
#[derive(Clone, Copy)]
pub struct TarRecord<'a> {
    pub name: &'a [u8],
    /// The type: `0` for a file, `1` for a hard link, `2` for a symbolic link, `5`
    /// for a folder.
    pub kind: u8,
    pub target: &'a [u8],
    pub mode: u32,
    pub data: &'a [u8],
}

pub fn file<'a>(name: &'a str, data: &'a [u8]) -> TarRecord<'a> {
    TarRecord {
        name: name.as_bytes(),
        kind: b'0',
        target: b"",
        mode: 0o644,
        data,
    }
}

pub fn link<'a>(name: &'a str, target: &'a str) -> TarRecord<'a> {
    TarRecord {
        kind: b'2',
        target: target.as_bytes(),
        ..file(name, b"")
    }
}

pub fn hard_link<'a>(name: &'a str, target: &'a str) -> TarRecord<'a> {
    TarRecord {
        kind: b'1',
        target: target.as_bytes(),
        ..file(name, b"")
    }
}

pub fn directory(name: &str) -> TarRecord<'_> {
    TarRecord {
        kind: b'5',
        mode: 0o755,
        ..file(name, b"")
    }
}

/// Creates a tar archive. The tools of macOS refuse or change dangerous names.
pub fn tar(records: &[TarRecord<'_>]) -> Vec<u8> {
    let mut archive = Vec::new();
    for record in records {
        let mut header = [0_u8; 512];
        let mut put = |offset: usize, data: &[u8]| {
            header[offset..offset + data.len()].copy_from_slice(data);
        };
        put(0, record.name);
        put(100, format!("{:07o}", record.mode).as_bytes());
        put(108, b"0000000\x000000000\0");
        put(124, format!("{:011o}", record.data.len()).as_bytes());
        put(136, format!("{MODIFIED:011o}").as_bytes());
        put(148, b"        ");
        put(156, &[record.kind]);
        put(157, record.target);
        put(257, b"ustar\x0000");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(record.data);
        archive.resize(archive.len().next_multiple_of(512), 0);
    }
    archive.resize(archive.len() + 1024, 0);
    archive
}

/// Creates a ZIP archive without compression.
pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        writer.start_file(*name, options).expect("a new entry");
        writer.write_all(data).expect("new data");
    }
    writer.finish().expect("a complete archive").into_inner()
}

/// Replaces a part of a file with another one of the same length.
pub fn replace(data: &mut [u8], old: &[u8], new: &[u8]) {
    assert_eq!(old.len(), new.len());
    let mut count = 0;
    for start in 0..=data.len() - old.len() {
        if data[start..].starts_with(old) {
            data[start..start + new.len()].copy_from_slice(new);
            count += 1;
        }
    }
    assert!(count > 0, "the data contains the old part");
}

/// A record of a cpio archive for [`newc`].
#[derive(Clone, Copy)]
pub struct CpioRecord<'a> {
    pub name: &'a str,
    /// The records with the same number are hard links to one file.
    pub inode: u32,
    /// The number of hard links.
    pub links: u32,
    pub data: &'a [u8],
}

/// Creates a cpio archive in the format newc. An RPM package contains this format.
pub fn newc(records: &[CpioRecord<'_>]) -> Vec<u8> {
    let end = CpioRecord {
        name: "TRAILER!!!",
        inode: 0,
        links: 1,
        data: b"",
    };
    let mut archive = Vec::new();
    for record in records.iter().chain([&end]) {
        let (name, data) = (record.name.as_bytes(), record.data);
        let mode = 0o100_640;
        let fields = [
            record.inode,
            mode,
            0,
            0,
            record.links,
            MODIFIED,
            u32::try_from(data.len()).expect("a small file"),
            0,
            0,
            0,
            0,
            u32::try_from(name.len() + 1).expect("a short name"),
            0,
        ];
        archive.extend_from_slice(b"070701");
        for field in fields {
            archive.extend_from_slice(format!("{field:08x}").as_bytes());
        }
        archive.extend_from_slice(name);
        archive.push(0);
        archive.resize(archive.len().next_multiple_of(4), 0);
        archive.extend_from_slice(data);
        archive.resize(archive.len().next_multiple_of(4), 0);
    }
    archive
}

/// Creates an RPM package with empty headers around a payload.
pub fn rpm(payload: &[u8]) -> Vec<u8> {
    let mut package = vec![0; 96];
    package[..4].copy_from_slice(&[0xed, 0xab, 0xee, 0xdb]);
    // The signature and the description have no entry and no data.
    for _ in 0..2 {
        package.extend_from_slice(&[0x8e, 0xad, 0xe8, 1]);
        package.resize(package.len() + 12, 0);
    }
    package.extend_from_slice(payload);
    package
}
