//! Lists and reads archives of all formats.

use std::{
    fs,
    io::Write as _,
    path::Path,
    sync::{Arc, Mutex},
};

use tempfile::TempDir;
use valise_core::{
    Archive, Control, EntryKind, Error, NameEncoding, OpenOptions, Progress, Refusal,
};

use crate::common::{
    MODIFIED, directory, file, find, fixture, folder, hard_link, link, noise, open, paths, read,
    read_with, replace, run, tar, try_open, write, zip,
};

/// Creates a folder with the item "旅行" for the tools of macOS.
fn sample() -> TempDir {
    let folder = folder();
    write(&folder.path().join("旅行/が.txt"), "hello");
    write(&folder.path().join("旅行/b/c.bin"), noise(100_000));
    std::os::unix::fs::symlink("が.txt", folder.path().join("旅行/link")).expect("a new link");
    folder
}

fn check_sample(path: &Path, format: &str) {
    let archive = open(path);
    assert_eq!(archive.format(), format, "{}", path.display());
    assert_eq!(archive.damage(), None);
    let expected = ["旅行", "旅行/b", "旅行/b/c.bin", "旅行/link", "旅行/が.txt"];
    assert_eq!(paths(&archive), expected, "{}", path.display());
    assert_eq!(read(&archive, "旅行/が.txt"), b"hello");
    assert_eq!(read(&archive, "旅行/b/c.bin"), noise(100_000));
    let link = archive.entry(find(&archive, "旅行/link"));
    assert_eq!(link.kind, EntryKind::Symlink);
    // 7z stores the target as compressed data.
    let target = (format != "7z").then_some("が.txt");
    assert_eq!(link.link_target.as_deref(), target);
    let folder = archive.entry(archive.roots()[0]);
    assert_eq!(folder.kind, EntryKind::Folder);
    assert_eq!(folder.size, Some(100_005 + link.size.unwrap_or(0)));
}

#[test]
fn reads_tar_with_all_compressions() {
    let sample = sample();
    let folder = sample.path();
    for (name, option) in [
        ("a.tar", "-c"),
        ("a.tar.gz", "-cz"),
        ("a.tar.bz2", "-cj"),
        ("a.tar.xz", "-cJ"),
        ("a.tar.Z", "-cZ"),
        ("a.tar.lzma", "-c --lzma"),
        ("a.tar.lz", "-c --lzip"),
    ] {
        let mut arguments: Vec<&str> = option.split(' ').collect();
        arguments.extend(["-f", name, "旅行"]);
        run(folder, "bsdtar", &arguments);
        check_sample(&folder.join(name), "tar");
    }

    let tar = fs::read(folder.join("a.tar")).unwrap();
    let path = folder.join("a.tar.zst");
    fs::write(&path, zstd::encode_all(&tar[..], 1).unwrap()).unwrap();
    check_sample(&path, "tar");
    let path = folder.join("a.tar.lz4");
    let mut encoder = lz4_flex::frame::FrameEncoder::new(fs::File::create(&path).unwrap());
    encoder.write_all(&tar).unwrap();
    encoder.finish().unwrap();
    check_sample(&path, "tar");
}

#[test]
fn reads_the_formats_of_macos() {
    let sample = sample();
    let folder = sample.path();
    run(
        folder,
        "ditto",
        &["-ck", "--norsrc", "--keepParent", "旅行", "a.zip"],
    );
    run(folder, "zip", &["-qry", "b.zip", "旅行"]);
    run(folder, "bsdtar", &["-caf", "a.7z", "旅行"]);
    run(
        folder,
        "bsdtar",
        &["-c", "--format=xar", "-f", "a.xar", "旅行"],
    );
    run(
        folder,
        "bsdtar",
        &["-c", "--format=cpio", "-f", "a.cpio", "旅行"],
    );
    run(
        folder,
        "bsdtar",
        &["-c", "--format=newc", "-f", "b.cpio", "旅行"],
    );
    run(
        folder,
        "bsdtar",
        &["-c", "--format=iso9660", "-f", "a.iso", "旅行"],
    );
    for (name, format) in [
        ("a.zip", "ZIP"),
        ("b.zip", "ZIP"),
        ("a.7z", "7z"),
        ("a.cpio", "cpio"),
        ("b.cpio", "cpio"),
        ("a.iso", "ISO 9660"),
        ("a.xar", "XAR"),
    ] {
        check_sample(&folder.join(name), format);
    }
}

#[test]
fn reads_disk_images_packages_and_libraries() {
    let sample = sample();
    let folder = sample.path();
    write(&folder.join("root/file.txt"), "hello");
    run(
        folder,
        "hdiutil",
        &[
            "makehybrid",
            "-quiet",
            "-iso",
            "-joliet",
            "-o",
            "a.iso",
            "root",
        ],
    );
    let archive = open(&folder.join("a.iso"));
    assert_eq!(archive.format(), "ISO 9660");
    assert_eq!(read(&archive, "file.txt"), b"hello");

    run(
        folder,
        "pkgbuild",
        &["--quiet", "--root", "root", "--identifier", "a.b", "a.pkg"],
    );
    let archive = open(&folder.join("a.pkg"));
    assert_eq!(archive.format(), "XAR");
    assert!(paths(&archive).contains(&"Payload".to_owned()));

    write(&folder.join("debian-binary"), "2.0\n");
    run(folder, "bsdtar", &["-czf", "data.tar.gz", "root"]);
    run(
        folder,
        "ar",
        &["-rcS", "a.deb", "debian-binary", "data.tar.gz"],
    );
    let archive = open(&folder.join("a.deb"));
    assert_eq!(archive.format(), "ar");
    assert_eq!(paths(&archive), ["data.tar.gz", "debian-binary"]);
    assert_eq!(read(&archive, "debian-binary"), b"2.0\n");
}

#[test]
fn reads_rar() {
    let archive = open(&fixture("rar4.rar"));
    assert_eq!(archive.format(), "RAR");
    assert_eq!(
        read(&archive, "testdir/test.txt"),
        b"test text document\r\n"
    );
    let link = archive.entry(find(&archive, "testlink"));
    assert_eq!(link.link_target.as_deref(), Some("test.txt"));
    let archive = open(&fixture("rar4-unicode.rar"));
    assert!(paths(&archive).contains(&"abcdefghijklmnopqrsテスト.txt".to_owned()));

    // The last file needs the data of all files before it.
    let archive = open(&fixture("rar5-solid.rar"));
    assert_eq!(read(&archive, "test4.bin").len(), 4096);
    let archive = open(&fixture("rar5-hard-link.rar"));
    let link = archive.entry(find(&archive, "hardlink.txt"));
    assert_eq!((link.kind, link.size), (EntryKind::HardLink, Some(5)));
    assert_eq!(read(&archive, "hardlink.txt"), read(&archive, "file.txt"));
}

#[test]
fn reads_rar_volumes_from_any_part() {
    for name in ["volumes.part1.rar", "volumes.part3.rar"] {
        let archive = open(&fixture(name));
        assert_eq!(archive.file_size(), 20_432);
        let data = read(&archive, "LibarchiveAddingTest.html");
        assert_eq!(data.len(), 20_111);
        let result = archive.verify(None, &Control::default()).unwrap();
        assert!(result.is_intact());
    }
    let folder = folder();
    for part in [1, 3] {
        let name = format!("volumes.part{part}.rar");
        fs::copy(fixture(&name), folder.path().join(&name)).unwrap();
    }
    let error = try_open(&folder.path().join("volumes.part3.rar")).unwrap_err();
    assert!(matches!(error, Error::MissingPart(path) if path.ends_with("volumes.part2.rar")));
}

/// Creates a block of a RAR 5 archive as in <https://www.rarlab.com/technote.htm>. All
/// numbers must be smaller than 128, so that each one needs one byte.
fn rar_block(kind: u8, fields: &[u8], records: &[u8], data: &[u8]) -> Vec<u8> {
    let small = |length: usize| u8::try_from(length).unwrap();
    let mut header = vec![kind, 0];
    // Each part has a flag and a size.
    for (flag, part) in [(1, records), (2, data)] {
        if !part.is_empty() {
            header[1] |= flag;
            header.push(small(part.len()));
        }
    }
    header.extend_from_slice(fields);
    header.extend_from_slice(records);
    header.insert(0, small(header.len()));
    let mut checksum = flate2::Crc::new();
    checksum.update(&header);
    [&checksum.sum().to_le_bytes(), header.as_slice(), data].concat()
}

/// Creates a file without a compression. `records` are the additional records.
fn rar_file(name: &str, records: &[u8], data: &[u8]) -> Vec<u8> {
    let size = u8::try_from(data.len()).unwrap();
    let mut fields = vec![0, size, 0, 0, 1, u8::try_from(name.len()).unwrap()];
    fields.extend_from_slice(name.as_bytes());
    rar_block(2, &fields, records, data)
}

fn rar(blocks: &[Vec<u8>]) -> Vec<u8> {
    let start = [
        b"Rar!\x1a\x07\x01\x00".to_vec(),
        rar_block(1, &[0], &[], b""),
    ];
    let end = rar_block(5, &[0], &[], b"");
    [&start, blocks, &[end]].concat().concat()
}

#[test]
fn explains_that_a_rar_archive_has_a_password() {
    let folder = folder();
    let assert_encrypted = |path: &Path| {
        let error = try_open(path).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{path:?}: {error}");
        let text = "Valise cannot open RAR archives with a password";
        assert!(error.to_string().starts_with(text), "{path:?}: {error}");
    };
    let write_rar = |name: &str, data: Vec<u8>| {
        let path = folder.path().join(name);
        fs::write(&path, data).unwrap();
        path
    };
    // The records describe the time, and the encryption with a salt and other parameters.
    let time = [6, 3, 3, 0, 0, 0, 0];
    let mut encryption = vec![36, 1, 0, 0, 15];
    encryption.extend([7; 32]);
    let plain = rar_file("plain", &time, b"content");
    let secret = rar_file("secret", &[&time, encryption.as_slice()].concat(), &[9; 16]);

    let path = write_rar("plain.rar", rar(std::slice::from_ref(&plain)));
    assert_eq!(read(&open(&path), "plain"), b"content");
    let data = rar(&[plain.clone(), secret.clone()]);
    assert_encrypted(&write_rar("file.rar", data.clone()));
    let program = [b"MZ".as_slice(), &[0; 3000], &data].concat();
    assert_encrypted(&write_rar("program.exe", program));
    let names = rar_block(4, &[&[0, 0, 15], [7; 16].as_slice()].concat(), &[], b"");
    assert_encrypted(&write_rar("names.rar", rar(&[names, vec![1; 64]])));
    let first = write_rar("split.part1.rar", rar(&[plain]));
    let second = write_rar("split.part2.rar", rar(&[secret]));
    for path in [first, second] {
        assert_encrypted(&path);
    }
    for name in ["rar4-encrypted.rar", "rar4-encrypted-names.rar"] {
        assert_encrypted(&fixture(name));
    }
}

#[test]
fn explains_an_unsupported_encryption() {
    let archive = open(&fixture("strong-encryption.zip"));
    assert!(archive.is_encrypted());
    for password in [None, Some("12345678")] {
        let error = read_with(&archive, "foo.txt", password).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{error}");
    }
}

#[test]
fn reads_the_old_formats_of_windows() {
    let archive = open(&fixture("lh7.lzh"));
    assert_eq!(archive.format(), "LHA");
    assert_eq!(read(&archive, "file2").len(), 78);
    let archive = open(&fixture("shift-jis.lzh"));
    assert_eq!(paths(&archive), ["漢字.txt", "表.txt"]);

    let archive = open(&fixture("lzx.cab"));
    assert_eq!(archive.format(), "CAB");
    assert_eq!(read(&archive, "zero"), vec![0; 33_000]);
    // The second byte of "表" is the separator "\" in ASCII.
    let archive = open(&fixture("shift-jis.cab"));
    assert_eq!(archive.encoding(), Some(NameEncoding::ShiftJis));
    assert_eq!(
        paths(&archive),
        ["表だよ", "表だよ/一覧表.txt", "表だよ/漢字.txt"]
    );
}

#[test]
fn reads_rpm_with_gzip_and_zstandard() {
    let gzip = fs::read(fixture("gzip.rpm")).unwrap();
    let start = gzip
        .windows(3)
        .rposition(|bytes| bytes == [0x1f, 0x8b, 8])
        .unwrap();
    let folder = folder();
    write(&folder.path().join("payload.gz"), &gzip[start..]);
    run(folder.path(), "gunzip", &["payload.gz"]);
    let payload = fs::read(folder.path().join("payload")).unwrap();
    let mut zstandard = gzip[..start].to_vec();
    zstandard.extend(zstd::encode_all(&payload[..], 1).unwrap());
    let path = folder.path().join("zstandard.rpm");
    write(&path, zstandard);
    for path in [fixture("gzip.rpm"), path] {
        let archive = open(&path);
        assert_eq!(
            paths(&archive),
            ["etc", "etc/file1", "etc/file2", "etc/file3"]
        );
        assert_eq!(read(&archive, "etc/file1").len(), 6);
    }
}

#[test]
fn reads_single_compressed_files() {
    let folder = folder();
    let folder = folder.path();
    for (program, extension) in [("gzip", "gz"), ("bzip2", "bz2"), ("compress", "Z")] {
        let data = "text ".repeat(1000);
        write(&folder.join("旅行.txt"), &data);
        run(folder, program, &["-f", "旅行.txt"]);
        let archive = open(&folder.join(format!("旅行.txt.{extension}")));
        assert_eq!(archive.format(), "Compressed file");
        assert_eq!(paths(&archive), ["旅行.txt"]);
        assert_eq!(archive.entry(archive.roots()[0]).size, None);
        assert_eq!(read(&archive, "旅行.txt"), data.as_bytes());
    }
    for data in [&b""[..], b"text", &[0; 10_000]] {
        let path = folder.join("a.zst");
        write(&path, zstd::encode_all(data, 1).unwrap());
        assert_eq!(read(&open(&path), "a"), data);
    }
}

#[test]
fn rejects_other_files() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    for data in [&b"This is a text."[..], &noise(10_000)] {
        write(&path, data);
        let error = try_open(&path).unwrap_err();
        assert!(matches!(error, Error::NotAnArchive(_)), "{error}");
        assert!(error.to_string().contains("a.zip"));
    }
    write(&path, "");
    assert!(matches!(try_open(&path), Err(Error::Damaged { .. })));
    // This format of BSD can name files outside the archive.
    write(&path, "#mtree\n./passwd type=file contents=/etc/passwd\n");
    assert!(matches!(try_open(&path), Err(Error::NotAnArchive(_))));
    fs::remove_file(&path).unwrap();
    assert!(matches!(try_open(&path), Err(Error::File { .. })));
    assert!(matches!(
        try_open(folder.path()),
        Err(Error::NotAnArchive(_))
    ));
}

#[test]
fn reads_zip_with_passwords() {
    let sample = sample();
    let folder = sample.path();
    run(folder, "zip", &["-qr", "-P", "secret", "a.zip", "旅行"]);
    let old = folder.join("a.zip");
    for (path, name, password) in [
        (old, "旅行/b/c.bin", "secret"),
        (fixture("aes256.zip"), "README", "password"),
    ] {
        let archive = open(&path);
        assert!(archive.is_encrypted());
        let read = |password| read_with(&archive, name, password);
        assert!(matches!(read(None), Err(Error::PasswordRequired)));
        assert!(matches!(read(Some("")), Err(Error::PasswordRequired)));
        assert!(matches!(read(Some("wrong")), Err(Error::WrongPassword)));
        let size = archive.entry(find(&archive, name)).size.unwrap();
        assert_eq!(read(Some(password)).unwrap().len() as u64, size);
    }
}

#[test]
fn reads_7z_with_encrypted_names() {
    let path = fixture("encrypted-names.7z");
    let open = |password: Option<&str>| {
        let options = OpenOptions {
            password: password.map(str::to_owned),
            ..OpenOptions::default()
        };
        Archive::open(&path, &options, &Control::default())
    };
    assert!(matches!(open(None), Err(Error::PasswordRequired)));
    assert!(matches!(open(Some("wrong")), Err(Error::WrongPassword)));
    let archive = open(Some("12345678")).unwrap();
    assert_eq!(paths(&archive), ["bar.txt"]);
    let read = |password| read_with(&archive, "bar.txt", password);
    assert!(matches!(read(None), Err(Error::PasswordRequired)));
    assert!(matches!(read(Some("wrong")), Err(Error::WrongPassword)));
    assert_eq!(read(Some("12345678")).unwrap().len(), 4);
}

#[test]
fn reads_7z_with_the_filter_for_programs() {
    let archive = open(&fixture("bcj2.7z"));
    assert!(read(&archive, "x86exe").starts_with(b"\x7fELF"));
}

#[test]
fn reads_split_zip() {
    let sample = sample();
    let folder = sample.path();
    write(&folder.join("旅行/large.bin"), noise(300_000));
    run(folder, "zip", &["-qry", "-s", "64k", "a.zip", "旅行"]);
    assert!(folder.join("a.z05").exists());
    for name in ["a.zip", "a.z01", "a.z03"] {
        let archive = open(&folder.join(name));
        assert_eq!(read(&archive, "旅行/large.bin"), noise(300_000));
        assert_eq!(read(&archive, "旅行/b/c.bin"), noise(100_000));
        assert_eq!(read(&archive, "旅行/が.txt"), b"hello");
        let link = archive.entry(find(&archive, "旅行/link"));
        assert_eq!(link.link_target.as_deref(), Some("が.txt"));
    }
    fs::remove_file(folder.join("a.z03")).unwrap();
    let error = try_open(&folder.join("a.zip")).unwrap_err();
    assert!(matches!(error, Error::MissingPart(path) if path.ends_with("a.z03")));
}

#[test]
fn reads_numbered_parts() {
    let sample = sample();
    let folder = sample.path();
    run(folder, "bsdtar", &["-caf", "a.7z", "旅行"]);
    run(folder, "zip", &["-qry", "a.zip", "旅行"]);
    run(folder, "bsdtar", &["-czf", "a.tar.gz", "旅行"]);
    for (name, format) in [("a.7z", "7z"), ("a.zip", "ZIP"), ("a.tar.gz", "tar")] {
        let data = fs::read(folder.join(name)).unwrap();
        for (index, part) in data.chunks(30_000).enumerate() {
            write(&folder.join(format!("{name}.{:03}", index + 1)), part);
        }
        check_sample(&folder.join(format!("{name}.001")), format);
        check_sample(&folder.join(format!("{name}.003")), format);
    }
}

#[test]
fn notices_a_changed_file() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("a", b"1")]));
    let archive = open(&path);
    write(&path, zip(&[("b", b"other")]));
    let error = read_with(&archive, "a", None).unwrap_err();
    assert!(matches!(error, Error::Changed(_)), "{error}");
}

#[test]
fn finds_the_encoding_of_names() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let original = "资料/报告.txt";
    // The crate `zip` cannot write other encodings. Both names have 13 bytes.
    let (japanese, _, _) = encoding_rs::SHIFT_JIS.encode("資料/報告.txt");
    let mut archive = zip(&[("1234/5678.txt", b"hello")]);
    replace(&mut archive, b"1234/5678.txt", &japanese);
    write(&path, &archive);
    let options = OpenOptions {
        language: Some("ja-JP".to_owned()),
        ..OpenOptions::default()
    };
    let archive = Archive::open(&path, &options, &Control::default()).unwrap();
    assert_eq!(archive.encoding(), Some(NameEncoding::ShiftJis));
    assert_eq!(paths(&archive), ["資料", "資料/報告.txt"]);
    assert_eq!(archive.files(), [path.as_path()]);
    let names = |count| archive.sample_names(NameEncoding::ShiftJis, count);
    assert_eq!(names(3), ["報告.txt"]);
    assert!(names(0).is_empty());
    assert_ne!(archive.sample_names(NameEncoding::Cp437, 3), ["報告.txt"]);

    let (chinese, _, _) = encoding_rs::GBK.encode(original);
    let mut data = zip(&[("1234/5678.txt", b"hello")]);
    replace(&mut data, b"1234/5678.txt", &chinese);
    write(&path, &data);
    let archive = Archive::open(&path, &options, &Control::default()).unwrap();
    let archive = archive.with_encoding(NameEncoding::Gb18030).unwrap();
    assert_eq!(archive.encoding(), Some(NameEncoding::Gb18030));
    assert_eq!(paths(&archive), ["资料", original]);
    assert_eq!(read(&archive, original), b"hello");
}

#[test]
fn prefers_declared_unicode_names() {
    let archive = open(&fixture("unicode-path.zip"));
    assert!(paths(&archive).contains(&"File 2 - ö.txt".to_owned()));
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("資料.txt", b"")]));
    let archive = open(&path);
    assert_eq!(paths(&archive), ["資料.txt"]);
    // A selection has no effect.
    assert!(archive.sample_names(NameEncoding::EucKr, 3).is_empty());
    assert_eq!(archive.encoding(), None);
    let other = archive.with_encoding(NameEncoding::EucKr).unwrap();
    assert_eq!(paths(&other), ["資料.txt"]);
}

#[test]
fn lists_the_attributes() {
    let folder = folder();
    let path = folder.path().join("a.tar");
    write(
        &path,
        tar(&[
            directory("d/"),
            file("d/a", b"12345"),
            link("d/link", "a"),
            hard_link("d/hard", "d/a"),
        ]),
    );
    let archive = open(&path);
    let entry = |path| archive.entry(find(&archive, path));
    let item = entry("d/a");
    assert_eq!((item.kind, item.size), (EntryKind::File, Some(5)));
    assert_eq!(item.mode, Some(0o644));
    assert_eq!(
        item.modified.map(jiff::Timestamp::as_second),
        Some(MODIFIED.into())
    );
    assert!(!item.is_encrypted);
    assert_eq!(entry("d/hard").kind, EntryKind::HardLink);
    assert_eq!(read(&archive, "d/hard"), b"12345");
    assert_eq!(entry("d").children.len(), 3);

    write(&path, tar(&[file("../a", b""), file("/b", b"")]));
    let archive = open(&path);
    let refusals: Vec<_> = archive
        .entries()
        .iter()
        .map(|entry| entry.refusal)
        .collect();
    assert_eq!(
        refusals,
        [Some(Refusal::ParentFolder), Some(Refusal::AbsolutePath)]
    );
}

#[test]
fn a_preview_has_a_limit() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("a", b"12345"), ("d/b", b"")]));
    let archive = open(&path);
    let id = find(&archive, "a");
    let read = |limit| {
        let preview = archive.read(id, limit, None, &Control::default()).unwrap();
        (preview.data, preview.is_complete)
    };
    assert_eq!(read(4), (b"1234".to_vec(), false));
    assert_eq!(read(5), (b"12345".to_vec(), true));
    assert_eq!(read(0), (Vec::new(), false));
    let error = archive.read(find(&archive, "d"), 1, None, &Control::default());
    assert!(matches!(error, Err(Error::NothingToExtract)));
}

#[test]
fn reads_the_start_of_an_incomplete_file() {
    let sample = sample();
    let folder = sample.path();
    run(folder, "zip", &["-qry", "a.zip", "旅行"]);
    run(folder, "bsdtar", &["-cf", "a.tar", "旅行"]);
    for name in ["a.zip", "a.tar"] {
        let path = folder.join(name);
        let data = fs::read(&path).unwrap();
        write(&path, &data[..data.len() - 60_000]);
        let archive = open(&path);
        assert!(archive.damage().is_some(), "{name}");
        assert!(paths(&archive).contains(&"旅行/b/c.bin".to_owned()));
        let error = read_with(&archive, "旅行/b/c.bin", None).unwrap_err();
        assert!(
            matches!(&error, Error::Damaged { item: Some(item), .. } if item == "旅行/b/c.bin"),
            "{error}"
        );
    }
    // The list of a 7z archive is at the end.
    run(folder, "bsdtar", &["-caf", "a.7z", "旅行"]);
    let data = fs::read(folder.join("a.7z")).unwrap();
    write(&folder.join("a.7z"), &data[..data.len() / 2]);
    let error = try_open(&folder.join("a.7z")).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error}");
}

#[test]
fn verifies_the_content() {
    let sample = sample();
    let folder = sample.path();
    write(&folder.join("旅行/z.bin"), noise(50_000));
    run(folder, "zip", &["-qry0", "a.zip", "旅行"]);
    run(folder, "bsdtar", &["-caf", "a.7z", "旅行"]);
    run(folder, "bsdtar", &["-czf", "a.tar.gz", "旅行"]);
    let verify = |name: &str| {
        let result = open(&folder.join(name)).verify(None, &Control::default());
        result.unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let names = ["a.zip", "a.7z", "a.tar.gz"];
    for name in names {
        let result = verify(name);
        assert!(result.is_intact(), "{name}: {result:?}");
        assert_eq!(result.intact, 4);
        // Change some bytes in the middle of the large file.
        let mut data = fs::read(folder.join(name)).unwrap();
        let part = &noise(100_000)[50_000..50_016];
        let start = data.windows(16).position(|bytes| bytes == part);
        let start = start.unwrap_or(60_000);
        data[start..start + 16].fill(0);
        write(&folder.join(name), data);
    }
    let damaged = |name: &str| {
        let items = verify(name).damaged.into_iter();
        items.map(|item| item.path).collect::<Vec<_>>()
    };
    // Each file is separate in a ZIP archive.
    assert_eq!(damaged("a.zip"), ["旅行/b/c.bin"]);
    assert_eq!(verify("a.zip").intact, 3);
    assert!(damaged("a.7z").contains(&"旅行/b/c.bin".to_owned()));
    for name in names {
        let result = verify(name);
        assert!(!result.is_intact(), "{name}");
        assert_eq!(result.intact + result.damaged.len(), 4);
    }
    // Only the checksum of the whole file shows this damage.
    let result = verify("a.tar.gz");
    assert!(result.archive_damage.is_some() || !result.damaged.is_empty());
}

#[test]
fn ignores_other_data_after_gzip() {
    let sample = sample();
    let folder = sample.path();
    run(folder, "bsdtar", &["-cf", "a.tar", "旅行"]);
    let tar = fs::read(folder.join("a.tar")).unwrap();
    let mut data = Vec::new();
    // Tools such as pigz and bgzip write more than one member.
    for part in tar.chunks(40_000) {
        write(&folder.join("part"), part);
        run(folder, "gzip", &["-f", "part"]);
        data.extend(fs::read(folder.join("part.gz")).unwrap());
    }
    data.extend_from_slice(&[0; 1000]);
    write(&folder.join("a.tar.gz"), data);
    check_sample(&folder.join("a.tar.gz"), "tar");
    let result = open(&folder.join("a.tar.gz")).verify(None, &Control::default());
    assert!(result.unwrap().is_intact());
}

#[test]
fn verify_needs_the_password() {
    let path = fixture("aes256.zip");
    let archive = open(&path);
    let verify = |password| archive.verify(password, &Control::default());
    assert!(matches!(verify(None), Err(Error::PasswordRequired)));
    assert!(matches!(verify(Some("wrong")), Err(Error::WrongPassword)));
    assert_eq!(verify(Some("password")).unwrap().intact, 1);
}

#[test]
fn reports_the_progress_and_stops() {
    let sample = sample();
    let folder = sample.path();
    run(folder, "bsdtar", &["-czf", "a.tar.gz", "旅行"]);
    let archive = open(&folder.join("a.tar.gz"));
    let reports = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let control = Control::new({
        let reports = Arc::clone(&reports);
        move |progress| reports.lock().unwrap().push(progress)
    });
    archive.verify(None, &control).unwrap();
    let last = reports.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.bytes, 100_005);
    assert_eq!(last.total_bytes, Some(100_005));
    assert_eq!((last.items, last.total_items), (3, Some(3)));
    assert_eq!(last.fraction(), Some(1.0));

    control.cancel();
    assert!(matches!(
        archive.verify(None, &control),
        Err(Error::Canceled)
    ));
    let result = Archive::open(archive.path(), &OpenOptions::default(), &control);
    assert!(matches!(result, Err(Error::Canceled)));
}
