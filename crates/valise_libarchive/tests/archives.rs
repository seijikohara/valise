//! Reads and writes archives together with the tools of macOS.

use std::{
    fs,
    io::{self, Cursor, Read},
    path::Path,
    process::Command,
};

use tempfile::TempDir;
use valise_libarchive::{Decompressor, Error, Header, Kind, NewEntry, NewKind, Reader, Writer};

const MODIFIED: (i64, u32) = (1_700_000_000, 0);

fn run(folder: &Path, program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        // Without this variable, bsdtar adds files with the extended attributes.
        .env("COPYFILE_DISABLE", "1")
        .env("LC_ALL", "en_US.UTF-8")
        .output()
        .expect("the program exists");
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Creates a folder with a file, a folder, and a link.
fn sample() -> TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    fs::create_dir(folder.path().join("旅行")).expect("a new folder");
    fs::write(folder.path().join("旅行/が.txt"), "content").expect("a new file");
    std::os::unix::fs::symlink("が.txt", folder.path().join("旅行/link")).expect("a new link");
    folder
}

fn entries(mut reader: Reader<'_>) -> Vec<(Header, Vec<u8>)> {
    let mut entries = Vec::new();
    while let Some(header) = reader.next_header().expect("a valid header") {
        entries.push((header, data(&mut reader).expect("valid data")));
    }
    entries
}

fn data(reader: &mut Reader<'_>) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    let mut buffer = [0; 1000];
    loop {
        match reader.read_data(&mut buffer)? {
            0 => return Ok(data),
            count => data.extend_from_slice(&buffer[..count]),
        }
    }
}

/// Creates a tar archive with one empty file. The name can have any encoding.
fn tar_with_name(name: &[u8]) -> Vec<u8> {
    let mut block = vec![0_u8; 512];
    block[..name.len()].copy_from_slice(name);
    block[100..108].copy_from_slice(b"0000644\0");
    block[124..136].copy_from_slice(b"00000000000\0");
    block[136..148].copy_from_slice(b"14524770400\0");
    block[148..156].fill(b' ');
    block[156] = b'0';
    block[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block.resize(512 * 3, 0);
    block
}

#[test]
fn reads_formats_of_bsdtar() {
    let folder = sample();
    // The formats with Unicode names need the locale of this crate.
    for (format, expected) in [("pax", "pax"), ("7zip", "7-Zip"), ("newc", "cpio")] {
        run(
            folder.path(),
            "bsdtar",
            &["--format", format, "-cf", "archive", "旅行"],
        );
        let file = fs::File::open(folder.path().join("archive")).expect("an archive");
        let mut reader = Reader::from_file(file, None).expect("a known format");
        let mut names = Vec::new();
        while let Some(header) = reader.next_header().expect("a valid header") {
            let name = String::from_utf8(header.name).expect("a name with UTF-8");
            let text = data(&mut reader).expect("valid data");
            if name.ends_with(".txt") {
                assert_eq!(header.kind, Kind::File);
                assert_eq!(text, b"content");
            } else if name.ends_with("link") {
                assert!(matches!(header.kind, Kind::Symlink(_)), "{format}");
            } else {
                assert_eq!(header.kind, Kind::Directory);
            }
            names.push(name);
        }
        assert_eq!(names.len(), 3, "{format}: {names:?}");
        assert!(reader.format_name().contains(expected), "{format}");
        assert!(!reader.is_raw());
    }
}

#[test]
fn keeps_the_bytes_of_a_name_without_unicode() {
    let name = b"\x8e\x91\x97\xbf.txt";
    let archive = tar_with_name(name);
    let reader = Reader::from_stream(archive.as_slice(), None).expect("a tar archive");
    let entries = entries(reader);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0.name, name);
    assert_eq!(entries[0].0.mode, 0o644);
}

#[test]
fn the_metadata_of_the_mac_is_an_entry() {
    let mut archive = tar_with_name(b"d/._a");
    archive.truncate(512);
    archive.extend(tar_with_name(b"d/a"));
    let reader = Reader::from_stream(archive.as_slice(), None).expect("a tar archive");
    let names: Vec<Vec<u8>> = entries(reader)
        .into_iter()
        .map(|(header, _)| header.name)
        .collect();
    assert_eq!(names, [&b"d/._a"[..], b"d/a"]);
}

#[test]
fn reads_an_encrypted_archive_with_the_password() {
    let folder = sample();
    run(
        folder.path(),
        "zip",
        &["-q", "-r", "-P", "secret", "archive.zip", "旅行"],
    );
    let archive = fs::read(folder.path().join("archive.zip")).expect("an archive");
    let first_file = |password| {
        let mut reader = Reader::from_file(Cursor::new(&archive), password).expect("a zip archive");
        loop {
            let header = reader.next_header()?.expect("a file");
            if header.kind == Kind::File {
                assert!(header.is_encrypted);
                return data(&mut reader);
            }
        }
    };
    assert_eq!(first_file(Some("secret")).expect("valid data"), b"content");
    assert!(first_file(Some("wrong")).is_err());
    assert!(first_file(None).is_err());
}

#[test]
fn reports_a_single_compressed_file_as_raw() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    fs::write(folder.path().join("text"), "content").expect("a new file");
    run(folder.path(), "gzip", &["text"]);
    let archive = fs::read(folder.path().join("text.gz")).expect("an archive");
    let mut reader = Reader::from_stream(archive.as_slice(), None).expect("compressed data");
    let header = reader.next_header().expect("a valid header");
    assert_eq!(header.expect("an entry").size, None);
    assert!(reader.is_raw() && reader.is_compressed());
    assert_eq!(data(&mut reader).expect("valid data"), b"content");

    let mut reader = Reader::from_stream(&b"plain text"[..], None).expect("raw data");
    reader.next_header().expect("a valid header");
    assert!(reader.is_raw() && !reader.is_compressed());
}

#[test]
fn returns_the_error_of_the_stream() {
    struct Failing(usize);

    impl Read for Failing {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("the disk is gone"));
            }
            let count = self.0.min(buffer.len());
            buffer[..count].fill(0);
            buffer[..count.min(512)].copy_from_slice(&tar_with_name(b"a")[..count.min(512)]);
            // The entry of the first block promises more data than exists.
            self.0 -= count;
            Ok(count)
        }
    }

    let error = Reader::from_stream(Failing(512), None)
        .and_then(|mut reader| {
            while reader.next_header()?.is_some() {}
            Ok(())
        })
        .expect_err("the stream fails");
    assert_eq!(error.to_string(), "the disk is gone");
    assert!(matches!(error, Error::Io(_)));
}

#[test]
fn a_damaged_archive_is_an_error() {
    let mut archive = tar_with_name(b"name");
    archive[0] = b'x';
    let mut reader = Reader::from_stream(archive.as_slice(), None).expect("raw data");
    // The checksum is wrong, so the tar format does not match.
    reader.next_header().expect("a raw entry");
    assert!(reader.is_raw());
}

#[test]
fn writes_an_archive_for_bsdtar() {
    let entries = [
        NewEntry {
            name: "が",
            kind: NewKind::Directory,
            modified: MODIFIED,
            mode: 0o755,
        },
        NewEntry {
            name: "が/tool",
            kind: NewKind::File(5),
            modified: MODIFIED,
            mode: 0o755,
        },
        NewEntry {
            name: "が/link",
            kind: NewKind::Symlink("tool"),
            modified: MODIFIED,
            mode: 0o755,
        },
    ];
    let archive = || {
        let mut output = Vec::new();
        let mut writer = Writer::new(&mut output).expect("a new archive");
        for entry in &entries {
            writer.start(entry).expect("a new entry");
            if matches!(entry.kind, NewKind::File(_)) {
                writer.write_data(b"tools").expect("new data");
            }
        }
        writer.finish().expect("a complete archive");
        output
    };
    let output = archive();
    assert_eq!(output, archive(), "the output has no random part");
    let name = "が/tool".as_bytes();
    let has_name = output.windows(name.len()).any(|window| window == name);
    assert!(has_name, "the writer does not change the form of a name");
    let folder = tempfile::tempdir().expect("a temporary folder");
    fs::write(folder.path().join("archive"), &output).expect("a new file");
    run(folder.path(), "bsdtar", &["-xpf", "archive"]);
    let tool = folder.path().join("が/tool");
    assert_eq!(fs::read(&tool).expect("a file"), b"tools");
    assert_eq!(
        fs::read_link(folder.path().join("が/link")).expect("a link"),
        Path::new("tool")
    );
    let list = run(folder.path(), "bsdtar", &["-tvf", "archive"]);
    assert!(
        list.lines().all(|line| line.contains(" 0 0 ")),
        "no user: {list}"
    );

    let entries = self::entries(Reader::from_stream(output.as_slice(), None).expect("a tar"));
    // libarchive reads the Unicode names of this format as NFD.
    assert_eq!(entries[1].0.name, "か\u{3099}/tool".as_bytes());
    assert_eq!(entries[1].0.modified, Some(MODIFIED));
    assert_eq!(entries[1].0.mode, 0o755);
}

#[test]
fn rejects_more_data_than_announced() {
    let mut output = Vec::new();
    let mut writer = Writer::new(&mut output).expect("a new archive");
    let entry = NewEntry {
        name: "a",
        kind: NewKind::File(1),
        modified: MODIFIED,
        mode: 0o644,
    };
    writer.start(&entry).expect("a new entry");
    assert!(writer.write_data(b"ab").is_err());
}

#[test]
fn decompresses_and_checks_the_end() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    for data in [&b""[..], b"some text"] {
        fs::write(folder.path().join("a"), data).expect("a new file");
        run(folder.path(), "bzip2", &["-kf", "a"]);
        let mut compressed = fs::read(folder.path().join("a.bz2")).expect("a file");
        let decompress = |compressed: &[u8]| {
            let mut output = Vec::new();
            Decompressor::new(compressed)
                .map_err(io::Error::other)?
                .read_to_end(&mut output)?;
            io::Result::Ok(output)
        };
        assert_eq!(decompress(&compressed).expect("valid data"), data);
        // The last bytes contain the checksum of the whole file.
        let checksum = compressed.len() - 3;
        compressed[checksum] ^= 0xff;
        assert!(decompress(&compressed).is_err());
    }
}

#[test]
fn copies_an_entry_under_another_name() {
    let folder = sample();
    let owner = ["--uid", "765", "--uname", "ann"];
    let mut arguments = vec!["--format", "pax"];
    arguments.extend(owner);
    arguments.extend(["-cf", "archive", "旅行"]);
    run(folder.path(), "bsdtar", &arguments);
    let file = fs::File::open(folder.path().join("archive")).expect("an archive");
    let mut reader = Reader::from_file(file, None).expect("a known format");
    let mut output = Vec::new();
    let mut writer = Writer::new(&mut output).expect("a new archive");
    while let Some(header) = reader.next_header().expect("a valid header") {
        let kind = header.kind;
        let name = match kind {
            Kind::File => b"\xff.txt".to_vec(),
            Kind::Symlink(_) => b"link".to_vec(),
            _ => continue,
        };
        writer.copy(&mut reader, &name, &kind).expect("a new entry");
        if kind == Kind::File {
            let content = data(&mut reader).expect("valid data");
            writer.write_data(&content).expect("new data");
            let kind = Kind::HardLink(name);
            writer.copy(&mut reader, b"other", &kind).expect("a link");
        }
    }
    writer.finish().expect("a complete archive");
    fs::write(folder.path().join("copy"), &output).expect("a new file");
    let list = run(folder.path(), "bsdtar", &["-tvf", "copy"]);
    assert_eq!(list.lines().filter(|line| line.contains("ann")).count(), 3);
    let reader = Reader::from_stream(output.as_slice(), None).expect("a tar archive");
    let entries = entries(reader);
    let find = |name: &[u8]| {
        let entry = entries.iter().find(|(header, _)| header.name == name);
        entry.expect("the name is in the archive")
    };
    // The bytes of a name can have any encoding.
    assert_eq!(find(b"\xff.txt").1, b"content");
    assert_eq!(find(b"other").0.kind, Kind::HardLink(b"\xff.txt".to_vec()));
    assert!(matches!(find(b"link").0.kind, Kind::Symlink(_)));
}
