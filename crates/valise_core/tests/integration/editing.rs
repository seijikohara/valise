//! Changes the content of archives, and reads the results.

use std::{
    fs::{self, FileTimes},
    io::{Cursor, Read as _, Write as _},
    os::{
        macos::fs::FileTimesExt as _,
        unix::fs::{PermissionsExt as _, symlink},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use encoding_rs::Encoding;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
use tempfile::TempDir;
use valise_core::{
    AccessLists, Archive, Changes, Control, CreateFormat, CreateOptions, EditOptions, EntryKind,
    Error, LeftOutItem, LeftOutReason, OpenOptions, Saved, Trash, TrashError, create,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::common::{
    MODIFIED, TarRecord, directory, extract, file, find, fixture, folder, hard_link, link,
    no_trash, noise, not_replaced, open, paths, read, read_with, replace, run, tar, trash, tree,
    write, zip,
};

const PASSWORD: &str = "パスワード";

/// The archives that Valise can change, with the program that creates them.
const NAMES: [&str; 6] = [
    "a.zip",
    "a.7z",
    "a.tar",
    "a.tar.gz",
    "a.tar.xz",
    "a.tar.zst",
];

/// Creates an archive with the folder "docs" and all types of items.
fn sample(name: &str) -> (TempDir, PathBuf) {
    let folder = folder();
    let docs = folder.path().join("docs");
    write(&docs.join("a.txt"), "first");
    write(&docs.join("b/large.bin"), noise(100_000));
    write(&docs.join("b/empty"), "");
    write(&docs.join("tool"), "#!/bin/sh");
    fs::set_permissions(docs.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("a.txt", docs.join("link")).unwrap();
    let path = folder.path().join(name);
    if name == "a.tar" {
        run(folder.path(), "bsdtar", &["-cf", name, "docs"]);
    } else {
        let formats = CreateFormat::ALL.into_iter();
        let format = formats
            .rev()
            .find(|format| name.ends_with(format.extension()));
        let options = CreateOptions {
            format: format.unwrap(),
            ..CreateOptions::default()
        };
        create(&[docs], &path, &options, &Control::default()).unwrap();
    }
    write(&folder.path().join("new/c.txt"), "third");
    (folder, path)
}

fn options(folder: &Path) -> EditOptions {
    EditOptions {
        trash: Some(trash(folder).0),
        ..EditOptions::default()
    }
}

fn changes(archive: &Archive) -> Changes {
    Changes::new(archive.clone()).unwrap()
}

fn save(changes: &Changes, options: &EditOptions) -> Result<Saved, Error> {
    changes.save(options, &Control::default())
}

/// Returns the names in a folder, without its folders.
fn files(folder: &Path) -> Vec<String> {
    let items = fs::read_dir(folder).unwrap().map(Result::unwrap);
    let files = items.filter(|item| item.path().is_file());
    let mut names: Vec<_> = files
        .map(|item| item.file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn all_formats_accept_all_changes() {
    for name in NAMES {
        let (folder, path) = sample(name);
        let before = fs::read(&path).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.remove(find(&archive, "docs/b/large.bin"));
        changes
            .rename(find(&archive, "docs/a.txt"), "一.txt")
            .unwrap();
        changes.rename(find(&archive, "docs/b"), "papers").unwrap();
        let docs = find(&archive, "docs");
        let new = folder.path().join("new");
        changes.add(&[new.join("c.txt")], Some(docs), false);
        changes.add(&[new], None, false);
        save(&changes, &options(folder.path())).unwrap_or_else(|error| panic!("{name}: {error}"));

        let archive = open(&path);
        let expected = [
            "docs",
            "docs/c.txt",
            "docs/link",
            "docs/papers",
            "docs/papers/empty",
            "docs/tool",
            "docs/一.txt",
            "new",
            "new/c.txt",
        ];
        assert_eq!(paths(&archive), expected, "{name}");
        assert_eq!(read(&archive, "docs/一.txt"), b"first");
        assert_eq!(read(&archive, "docs/c.txt"), b"third");
        let tool = archive.entry(find(&archive, "docs/tool"));
        assert_eq!(tool.mode, Some(0o755), "{name}");
        let link = archive.entry(find(&archive, "docs/link"));
        assert_eq!(link.kind, EntryKind::Symlink, "{name}");
        // The old archive is in the trash, and no hidden folder remains.
        assert_eq!(
            fs::read(folder.path().join("trash").join(name)).unwrap(),
            before
        );
        assert_eq!(files(folder.path()), [name]);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 4, "{name}");
        extract(&archive, &folder.path().join("out")).unwrap();
    }
}

#[test]
fn other_programs_read_the_changed_archives() {
    for name in ["a.zip", "a.7z", "a.tar", "a.tar.gz", "a.tar.xz"] {
        let (folder, path) = sample(name);
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes
            .rename(find(&archive, "docs/a.txt"), "z.txt")
            .unwrap();
        changes.remove(find(&archive, "docs/tool"));
        changes.add(&[folder.path().join("new/c.txt")], None, false);
        save(&changes, &options(folder.path())).unwrap();
        let list = run(folder.path(), "bsdtar", &["-tf", name]);
        let mut list: Vec<&str> = list
            .lines()
            .map(|line| line.trim_end_matches('/'))
            .collect();
        list.sort_unstable();
        let expected = [
            "c.txt",
            "docs",
            "docs/b",
            "docs/b/empty",
            "docs/b/large.bin",
            "docs/link",
            "docs/z.txt",
        ];
        assert_eq!(list, expected, "{name}");
    }
}

#[test]
fn unchanged_items_of_zip_and_7z_keep_their_compressed_data() {
    // The file does not fit into the block of the others, and noise is easy to find.
    let data = noise(4096);
    for name in ["a.zip", "a.7z"] {
        let (folder, path) = sample(name);
        let first = open(&path);
        let mut added = changes(&first);
        write(&folder.path().join("noise"), &data);
        added.add(&[folder.path().join("noise")], None, false);
        save(&added, &options(folder.path())).unwrap();

        let block = |path: &Path| {
            let content = fs::read(path).unwrap();
            let position = content.windows(64).position(|part| part == &data[..64]);
            content[position.unwrap()..][..data.len()].to_vec()
        };
        let before = block(&path);
        fs::remove_file(folder.path().join("trash").join(name)).unwrap();
        let second = open(&path);
        let mut renamed = changes(&second);
        renamed.rename(find(&second, "noise"), "sound").unwrap();
        renamed.rename(find(&second, "docs"), "papers").unwrap();
        save(&renamed, &options(folder.path())).unwrap();
        assert_eq!(block(&path), before, "{name}");
        assert_eq!(read(&open(&path), "sound"), data);
        assert_eq!(read(&open(&path), "papers/a.txt"), b"first");
    }
}

/// Creates an archive with a password.
fn encrypted(format: CreateFormat, encrypts_names: bool) -> (TempDir, PathBuf) {
    let folder = folder();
    write(&folder.path().join("docs/a.txt"), "first");
    write(&folder.path().join("docs/b.txt"), "second");
    write(&folder.path().join("c.txt"), "third");
    let path = folder.path().join(format!("a.{}", format.extension()));
    let options = CreateOptions {
        format,
        password: Some(PASSWORD.to_owned()),
        encrypts_names,
        ..CreateOptions::default()
    };
    let docs = [folder.path().join("docs")];
    create(&docs, &path, &options, &Control::default()).unwrap();
    (folder, path)
}

fn open_with(path: &Path, password: &str) -> Result<Archive, Error> {
    let options = OpenOptions {
        password: Some(password.to_owned()),
        ..OpenOptions::default()
    };
    Archive::open(path, &options, &Control::default())
}

#[test]
fn an_encrypted_archive_keeps_its_password() {
    let cases = [
        (CreateFormat::Zip, false),
        (CreateFormat::SevenZip, false),
        (CreateFormat::SevenZip, true),
    ];
    for (format, encrypts_names) in cases {
        let (folder, path) = encrypted(format, encrypts_names);
        let before = fs::read(&path).unwrap();
        let archive = open_with(&path, PASSWORD).unwrap();
        let mut changes = changes(&archive);
        changes.remove(find(&archive, "docs/b.txt"));
        changes.rename(find(&archive, "docs"), "papers").unwrap();
        changes.add(&[folder.path().join("c.txt")], None, false);

        let options = |password: Option<&str>| EditOptions {
            password: password.map(str::to_owned),
            ..options(folder.path())
        };
        let error = save(&changes, &options(None)).unwrap_err();
        assert!(matches!(error, Error::PasswordRequired), "{error}");
        let error = save(&changes, &options(Some("wrong"))).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{error}");
        assert_eq!(fs::read(&path).unwrap(), before);

        save(&changes, &options(Some(PASSWORD))).unwrap();
        if encrypts_names {
            let error = Archive::open(&path, &OpenOptions::default(), &Control::default());
            assert!(matches!(error.unwrap_err(), Error::PasswordRequired));
        }
        let archive = open_with(&path, PASSWORD).unwrap();
        assert_eq!(paths(&archive), ["c.txt", "papers", "papers/a.txt"]);
        for (path, data) in [("c.txt", "third"), ("papers/a.txt", "first")] {
            assert!(archive.entry(find(&archive, path)).is_encrypted, "{path}");
            let content = read_with(&archive, path, Some(PASSWORD)).unwrap();
            assert_eq!(content, data.as_bytes());
        }
        // The list of the ZIP archive is readable, but not its data.
        let content = fs::read(&path).unwrap();
        assert!(!content.windows(5).any(|part| part == b"third"));
    }
}

#[test]
fn a_large_file_proves_the_password_before_the_change() {
    // More than 1 MiB, which was once the limit of the test.
    let large = noise((1 << 20) + 1);
    for format in [CreateFormat::Zip, CreateFormat::SevenZip] {
        let folder = folder();
        let root = folder.path();
        write(&root.join("large.bin"), &large);
        write(&root.join("larger.bin"), [&large[..], b"x"].concat());
        write(&root.join("new.txt"), "new");
        let path = root.join(format!("a.{}", format.extension()));
        let create_options = CreateOptions {
            format,
            password: Some(PASSWORD.to_owned()),
            ..CreateOptions::default()
        };
        let items = ["large.bin", "larger.bin"].map(|name| root.join(name));
        create(&items, &path, &create_options, &Control::default()).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.remove(find(&archive, "large.bin"));
        changes.remove(find(&archive, "larger.bin"));
        changes.add(&[root.join("new.txt")], None, false);
        let options = |password: &str| EditOptions {
            password: Some(password.to_owned()),
            ..options(root)
        };
        let error = save(&changes, &options("wrong")).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{format:?}: {error}");
        save(&changes, &options(PASSWORD)).unwrap();
        let data = read_with(&open(&path), "new.txt", Some(PASSWORD)).unwrap();
        assert_eq!(data, b"new");
    }
}

#[test]
fn a_new_file_needs_a_proven_password() {
    let (folder, path) = encrypted(CreateFormat::Zip, false);
    let mut data = fs::read(&path).unwrap();
    let mut source = ZipArchive::new(Cursor::new(data.clone())).unwrap();
    for index in 0..source.len() {
        let file = source.by_index_raw(index).unwrap();
        if file.is_file() {
            // The data ends with the authentication code of WinZip AES.
            let end = file.data_start().unwrap() + file.compressed_size();
            data[usize::try_from(end).unwrap() - 1] ^= 1;
        }
    }
    write(&path, &data);
    let archive = open(&path);
    let options = EditOptions {
        password: Some(PASSWORD.to_owned()),
        ..options(folder.path())
    };
    let mut changes = changes(&archive);
    changes.add(&[folder.path().join("c.txt")], None, false);
    let error = save(&changes, &options).unwrap_err();
    assert!(
        error.to_string().contains("cannot check the password"),
        "{error}"
    );
    assert_eq!(fs::read(&path).unwrap(), data);
}

#[test]
fn the_old_encryption_of_zip_stays_readable() {
    let folder = folder();
    write(&folder.path().join("a.txt"), "first");
    write(&folder.path().join("b.txt"), "second");
    run(
        folder.path(),
        "zip",
        &["-qP", "secret", "a.zip", "a.txt", "b.txt"],
    );
    let path = folder.path().join("a.zip");
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "a.txt"), "c.txt").unwrap();
    changes.remove(find(&archive, "b.txt"));
    let options = EditOptions {
        password: Some("secret".to_owned()),
        ..options(folder.path())
    };
    save(&changes, &options).unwrap();
    let text = run(
        folder.path(),
        "unzip",
        &["-P", "secret", "-p", "a.zip", "c.txt"],
    );
    assert_eq!(text, "first");
}

#[test]
fn a_zip_archive_keeps_its_comment_and_the_encoding_of_other_names() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let mut data = zip(&[("aaaa", b"first"), ("b", b"second")]);
    // The program of the sender wrote "資料" in Shift JIS.
    replace(&mut data, b"aaaa", b"\x8e\x91\x97\xbf");
    let end = data.len() - 2;
    data[end] = 5;
    data.extend_from_slice(b"hello");
    write(&path, &data);
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "b"), "c").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    let data = fs::read(&path).unwrap();
    assert!(data.ends_with(b"hello"));
    let name = b"\x8e\x91\x97\xbf";
    assert_eq!(data.windows(4).filter(|part| part == name).count(), 2);
}

#[test]
fn a_renamed_item_of_zip_keeps_the_bytes_of_its_comment() {
    // The program of the sender wrote the comment "資料" in Shift JIS.
    const COMMENT: &[u8] = b"\x8e\x91\x97\xbf";
    let folder = folder();
    let path = folder.path().join("a.zip");
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["a", "b", "c"] {
        let options = SimpleFileOptions::default().into_full_options();
        let options = options.with_file_comment("####");
        writer.start_file(name, options).unwrap();
        writer.write_all(name.as_bytes()).unwrap();
    }
    let mut data = writer.finish().unwrap().into_inner();
    replace(&mut data, b"####", COMMENT);
    write(&path, &data);
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "a"), "一").unwrap();
    changes.remove(find(&archive, "c"));
    changes.rename(find(&archive, "b"), "c").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(paths(&archive), ["c", "一"]);
    assert_eq!(read(&archive, "一"), b"a");
    assert_eq!(read(&archive, "c"), b"b");
    let mut source = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    for index in 0..2 {
        assert_eq!(source.by_index_raw(index).unwrap().comment_raw(), COMMENT);
    }
}

/// Writes a tar archive, and returns its path.
fn write_tar(folder: &Path, records: &[TarRecord<'_>]) -> PathBuf {
    let path = folder.join("a.tar");
    write(&path, tar(records));
    path
}

#[test]
fn a_hard_link_keeps_the_data_of_a_removed_file() {
    let folder = folder();
    let records = [
        file("a", b"data"),
        hard_link("b", "a"),
        hard_link("d/c", "a"),
        file("z", b"last"),
    ];
    let path = write_tar(folder.path(), &records);
    let archive = open(&path);
    let mut removed = changes(&archive);
    removed.remove(find(&archive, "a"));
    save(&removed, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(paths(&archive), ["b", "d", "d/c", "z"]);
    assert_eq!(read(&archive, "b"), b"data");
    assert_eq!(read(&archive, "d/c"), b"data");
    let link = archive.entry(find(&archive, "d/c"));
    assert_eq!(link.link_target.as_deref(), Some("b"));

    fs::remove_file(folder.path().join("trash/a.tar")).unwrap();
    let mut renamed = changes(&archive);
    renamed.rename(find(&archive, "b"), "e").unwrap();
    save(&renamed, &options(folder.path())).unwrap();
    let archive = open(&path);
    let link = archive.entry(find(&archive, "d/c"));
    assert_eq!(link.link_target.as_deref(), Some("e"));
    assert_eq!(read(&archive, "d/c"), b"data");
}

/// Creates the data of an additional header of a tar archive.
fn attributes(records: &[(&str, &[u8])]) -> Vec<u8> {
    let mut data = Vec::new();
    for (key, value) in records {
        let length = key.len() + value.len() + 3;
        // The number at the start also counts its own digits.
        let digits = (1..).find(|digits| (length + digits).to_string().len() == *digits);
        let length = length + digits.unwrap();
        data.extend_from_slice(format!("{length} {key}=").as_bytes());
        data.extend_from_slice(value);
        data.push(b'\n');
    }
    data
}

fn additional(kind: u8, data: &[u8]) -> TarRecord<'_> {
    TarRecord {
        kind,
        ..file("additional", data)
    }
}

fn contains(data: &[u8], part: &[u8]) -> bool {
    data.windows(part.len()).any(|window| window == part)
}

#[test]
fn a_tar_archive_keeps_the_blocks_of_the_other_items() {
    let folder = folder();
    let long = format!("{}/long.txt", "d".repeat(120));
    let long_name = format!("{long}\0").into_bytes();
    let global = attributes(&[("comment", b"about the archive")]);
    let first = attributes(&[
        ("path", "が.txt".as_bytes()),
        ("mtime", b"1700000000.123456789"),
        ("SCHILY.acl.access", b"user::rw-,group::r--,other::r--"),
        ("SCHILY.xattr.user.note", b"\0\xff"),
    ]);
    let second = attributes(&[("path", "旧.txt".as_bytes()), ("VENDOR.x", b"kept")]);
    let third = attributes(&[("VENDOR.y", b"also kept")]);
    let owner = TarRecord {
        mode: 0o4755,
        ..file("tool", b"program")
    };
    let kept = [
        additional(b'x', &first),
        file("short", b"first"),
        additional(b'L', &long_name),
        file("short", b"long"),
        owner,
    ];
    let mut records = vec![
        additional(b'g', &global),
        file("removed", b"removed content"),
    ];
    records.extend(kept);
    records.extend([
        additional(b'x', &second),
        file("short", b"second"),
        additional(b'x', &third),
        file("b.txt", b"third"),
    ]);
    let path = write_tar(folder.path(), &records);
    write(&folder.path().join("new.txt"), "new");
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.remove(find(&archive, "removed"));
    changes
        .rename(find(&archive, "旧.txt"), "new name")
        .unwrap();
    changes.rename(find(&archive, "b.txt"), "新.txt").unwrap();
    changes.add(&[folder.path().join("new.txt")], None, false);
    save(&changes, &options(folder.path())).unwrap();

    let data = fs::read(&path).unwrap();
    let without_end = |mut data: Vec<u8>| {
        data.truncate(data.len() - 1024);
        data
    };
    assert!(contains(&data, &without_end(tar(&kept))));
    assert!(contains(&data, &without_end(tar(&records[..1]))));
    assert!(!contains(&data, b"removed"));
    for part in ["VENDOR.x=kept", "VENDOR.y=also kept"] {
        assert!(contains(&data, part.as_bytes()), "{part}");
    }
    assert!(!contains(&data, "旧".as_bytes()));
    let archive = open(&path);
    let long = long.as_str();
    let content = [
        (long, "long"),
        ("new name", "second"),
        ("new.txt", "new"),
        ("tool", "program"),
        ("が.txt", "first"),
        ("新.txt", "third"),
    ];
    for (name, content) in content {
        assert_eq!(read(&archive, name), content.as_bytes(), "{name}");
    }
    // Another program reads the same names.
    let list = run(folder.path(), "bsdtar", &["-tf", "a.tar"]);
    assert_eq!(list.lines().count(), content.len());
}

#[test]
fn a_long_name_and_a_sparse_file_get_a_new_name() {
    let folder = folder();
    let long_name = "l".repeat(150);
    let data = format!("{long_name}\0").into_bytes();
    let sparse = attributes(&[
        ("GNU.sparse.major", b"1"),
        ("GNU.sparse.minor", b"0"),
        ("GNU.sparse.name", b"sparse"),
        ("GNU.sparse.realsize", b"1024"),
    ]);
    // The file starts with 512 empty bytes that the archive does not contain.
    let mut content = b"1\n512\n512\n".to_vec();
    content.resize(512, 0);
    content.extend([b'x'; 512]);
    let records = [
        additional(b'L', &data),
        file("short", b"long"),
        additional(b'x', &sparse),
        file("GNUSparseFile.0/sparse", &content),
        additional(b'K', &data),
        hard_link("link", "short"),
    ];
    let path = write_tar(folder.path(), &records);
    let archive = open(&path);
    let mut changes = changes(&archive);
    let new_name = "n".repeat(200);
    changes
        .rename(find(&archive, &long_name), &new_name)
        .unwrap();
    changes.rename(find(&archive, "sparse"), "other").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(paths(&archive), ["link", &new_name, "other"]);
    assert_eq!(read(&archive, &new_name), b"long");
    assert_eq!(read(&archive, "link"), b"long");
    let expected = [[0; 512], [b'x'; 512]].concat();
    assert_eq!(read(&archive, "other"), expected);
}

#[test]
fn a_hard_link_with_its_own_data_follows_its_file() {
    let folder = folder();
    let link = |name, target| TarRecord {
        data: b"data",
        ..hard_link(name, target)
    };
    let target = attributes(&[("linkpath", "か\u{3099}".as_bytes())]);
    let name = attributes(&[("path", "が".as_bytes())]);
    let records = [
        // libarchive reads the data of a link only after an additional header.
        additional(b'x', &name),
        file("short", b"form"),
        file("a", b"data"),
        link("b", "a"),
        // GNU tar writes the second record if the user names a file twice.
        file("c", b"other"),
        hard_link("c", "c"),
        additional(b'x', &target),
        hard_link("d", "short"),
    ];
    let path = write_tar(folder.path(), &records);
    let archive = open(&path);
    let mut renamed = changes(&archive);
    for (name, new_name) in [("a", "new"), ("c", "new c"), ("が", "e")] {
        renamed.rename(find(&archive, name), new_name).unwrap();
    }
    save(&renamed, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(paths(&archive), ["b", "d", "e", "new", "new c"]);
    let content = [("b", "data"), ("d", "form"), ("new c", "other")];
    for (name, content) in content {
        assert_eq!(read(&archive, name), content.as_bytes(), "{name}");
    }
    fs::remove_file(folder.path().join("trash/a.tar")).unwrap();
    let mut removed = changes(&archive);
    removed.remove(find(&archive, "new"));
    save(&removed, &options(folder.path())).unwrap();
    run(folder.path(), "bsdtar", &["-xf", "a.tar", "b"]);
    assert_eq!(fs::read(folder.path().join("b")).unwrap(), b"data");
}

#[test]
fn two_forms_of_a_name_stay_two_items_of_a_tar_archive() {
    let folder = folder();
    let names = ["が", "か\u{3099}"].map(|name| attributes(&[("path", name.as_bytes())]));
    let records = [
        additional(b'x', &names[0]),
        file("short", b"NFC"),
        additional(b'x', &names[1]),
        file("short", b"NFD"),
        file("z", b"last"),
    ];
    for name in ["a.tar", "a.tar.gz"] {
        let path = folder.path().join(name);
        write(&path, tar(&records));
        if name == "a.tar.gz" {
            fs::rename(&path, folder.path().join("a.tar")).unwrap();
            run(folder.path(), "gzip", &["-f", "a.tar"]);
        }
        let archive = open(&path);
        assert_eq!(paths(&archive), ["z", "が", "が 2"], "{name}");
        assert_eq!(read(&archive, "が"), b"NFC");
        assert_eq!(read(&archive, "が 2"), b"NFD");
        let mut renamed = changes(&archive);
        renamed.rename(find(&archive, "z"), "y").unwrap();
        save(&renamed, &options(folder.path())).unwrap();
        let archive = open(&path);
        assert_eq!(read(&archive, "が"), b"NFC", "{name}");
        assert_eq!(read(&archive, "が 2"), b"NFD", "{name}");
        fs::remove_file(folder.path().join("trash").join(name)).unwrap();
        let mut removed = changes(&archive);
        removed.remove(find(&archive, "が"));
        save(&removed, &options(folder.path())).unwrap();
        let archive = open(&path);
        assert_eq!(paths(&archive), ["y", "が"], "{name}");
        assert_eq!(read(&archive, "が"), b"NFD", "{name}");
    }
}

#[test]
fn an_earlier_version_of_a_removed_file_does_not_come_back() {
    let folder = folder();
    let records = [
        directory("d"),
        file("d/a", b"old"),
        file("b", b"other"),
        file("d/a", b"new"),
    ];
    let path = write_tar(folder.path(), &records);
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.remove(find(&archive, "d/a"));
    save(&changes, &options(folder.path())).unwrap();
    assert_eq!(paths(&open(&path)), ["b", "d"]);
}

#[test]
fn a_tar_archive_keeps_the_owner_the_times_and_the_encoding() {
    let folder = folder();
    let shift_jis = b"\x8e\x91\x97\xbf";
    let records = [
        TarRecord {
            name: shift_jis,
            ..file("", b"data")
        },
        file("b", b"other"),
    ];
    let path = write_tar(folder.path(), &records);
    let archive = open(&path);
    let mut renamed = changes(&archive);
    renamed.rename(find(&archive, "b"), "が").unwrap();
    save(&renamed, &options(folder.path())).unwrap();
    let data = fs::read(&path).unwrap();
    // The form of the names stays, also in the list of the pax format.
    for name in [&shift_jis[..], "が".as_bytes()] {
        assert!(data.windows(name.len()).any(|part| part == name));
    }
    let archive = open(&path);
    assert!(archive.encoding().is_some());
    let entry = archive.entry(find(&archive, "が"));
    assert_eq!(entry.modified.unwrap().as_second(), i64::from(MODIFIED));
    assert_eq!(entry.mode, Some(0o644));

    write(&folder.path().join("c"), "data");
    let owner = [
        "--uid", "765", "--gid", "43", "--uname", "ann", "--gname", "team",
    ];
    let arguments = [&["-cf", "b.tar"][..], &owner, &["b", "c"]].concat();
    write(&folder.path().join("b"), "data");
    run(folder.path(), "bsdtar", &arguments);
    let path = folder.path().join("b.tar");
    let archive = open(&path);
    let mut removed = changes(&archive);
    removed.remove(find(&archive, "b"));
    save(&removed, &options(folder.path())).unwrap();
    let names = run(folder.path(), "bsdtar", &["-tvf", "b.tar"]);
    assert!(names.contains("ann") && names.contains("team"), "{names}");
    let numbers = run(
        folder.path(),
        "bsdtar",
        &["--numeric-owner", "-tvf", "b.tar"],
    );
    assert!(
        numbers.contains("765") && numbers.contains("43"),
        "{numbers}"
    );
}

/// The magic of the header of a tar archive with its version: GNU tar, and a program from
/// before the format ustar.
const OTHER_MAGICS: [&[u8; 8]; 2] = [b"ustar  \0", &[0; 8]];

/// Creates a tar archive with another magic. The names in `records` get another encoding.
fn encoded_tar(records: &[TarRecord<'_>], encoding: &'static Encoding, magic: &[u8; 8]) -> Vec<u8> {
    let encode = |text: &[u8]| {
        let text = std::str::from_utf8(text).unwrap();
        encoding.encode(text).0.into_owned()
    };
    let names: Vec<_> = records
        .iter()
        .map(|record| (encode(record.name), encode(record.target)))
        .collect();
    let mut data = Vec::new();
    for (record, (name, target)) in records.iter().zip(&names) {
        let mut item = tar(&[TarRecord {
            name,
            target,
            ..*record
        }]);
        item.truncate(item.len() - 1024);
        item[257..265].copy_from_slice(magic);
        item[148..156].fill(b' ');
        let sum: u32 = item[..512].iter().map(|byte| u32::from(*byte)).sum();
        item[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        data.extend(item);
    }
    data.resize(data.len() + 1024, 0);
    data
}

#[test]
fn an_old_tar_archive_with_another_encoding_accepts_unicode_names() {
    let kept = [file("予定表.txt", b"plan"), link("近道", "資料/報告書.txt")];
    let records = [
        directory("資料/"),
        file("資料/報告書.txt", b"report"),
        file("abc.txt", b"letters"),
        file("メモ.txt", b"memo"),
        hard_link("別名.txt", "メモ.txt"),
        kept[0],
        kept[1],
    ];
    let long = format!("{}.txt", "長い名前".repeat(12));
    let changed_names = [
        ("abc.txt", "議事録.txt", "議事録.txt"),
        ("abc.txt", long.as_str(), long.as_str()),
        ("メモ.txt", "めも.txt", "めも.txt"),
        ("メモ.txt", "memo.txt", "memo.txt"),
        ("別名.txt", "ほかの名前.txt", "ほかの名前.txt"),
        ("資料", "docs", "docs/報告書.txt"),
        ("資料", "書類", "書類/報告書.txt"),
    ];
    for encoding in [encoding_rs::SHIFT_JIS, encoding_rs::EUC_JP] {
        for (number, magic) in OTHER_MAGICS.into_iter().enumerate() {
            for (index, (name, new_name, listed)) in changed_names.into_iter().enumerate() {
                // Valise reads the names of a compressed archive from the memory.
                let is_compressed = (index + number) % 2 == 0;
                let case = format!("{} {magic:?} {name} {new_name}", encoding.name());
                let folder = folder();
                let root = folder.path();
                let mut path = root.join("a.tar");
                write(&path, encoded_tar(&records, encoding, magic));
                if is_compressed {
                    run(root, "gzip", &["a.tar"]);
                    path = root.join("a.tar.gz");
                }
                let archive = open(&path);
                let mut expected: Vec<_> = paths(&archive)
                    .into_iter()
                    .map(|path| match path.strip_prefix(name) {
                        Some(rest) => format!("{new_name}{rest}"),
                        None => path,
                    })
                    .collect();
                expected.sort_unstable();
                let mut changes = changes(&archive);
                changes.rename(find(&archive, name), new_name).unwrap();
                save(&changes, &options(root)).unwrap_or_else(|error| panic!("{case}: {error}"));

                let archive = open(&path);
                assert_eq!(paths(&archive), expected, "{case}");
                assert_eq!(read(&archive, "予定表.txt"), b"plan", "{case}");
                let memo = if name == "メモ.txt" {
                    new_name
                } else {
                    "メモ.txt"
                };
                assert_eq!(read(&archive, memo), b"memo", "{case}");
                let linked = if name == "別名.txt" {
                    new_name
                } else {
                    "別名.txt"
                };
                let linked = archive.entry(find(&archive, linked));
                assert_eq!(linked.link_target.as_deref(), Some(memo), "{case}");
                let shortcut = archive.entry(find(&archive, "近道"));
                assert_eq!(shortcut.link_target.as_deref(), Some("資料/報告書.txt"));

                let list = run(root, "/usr/bin/tar", &["-tf", path.to_str().unwrap()]);
                assert!(list.lines().any(|line| line == listed), "{case}: {list}");
                if is_compressed {
                    run(root, "gzip", &["-d", "a.tar.gz"]);
                }
                let data = fs::read(root.join("a.tar")).unwrap();
                let mut blocks = encoded_tar(&kept, encoding, magic);
                blocks.truncate(blocks.len() - 1024);
                assert!(contains(&data, &blocks), "{case}");
            }
        }
    }
}

#[test]
fn a_7z_archive_loses_one_file_of_a_block() {
    let folder = folder();
    let data = noise(300_000);
    write(&folder.path().join("d/a"), "first");
    write(&folder.path().join("d/b"), &data);
    write(&folder.path().join("d/c"), "third");
    write(&folder.path().join("new"), noise(200_000));
    for password in [None, Some(PASSWORD)] {
        let path = folder.path().join("a.7z");
        let create_options = CreateOptions {
            format: CreateFormat::SevenZip,
            password: password.map(str::to_owned),
            replaces: true,
            trash: Some(Trash::new(|item| {
                fs::remove_file(item).map_err(|error| TrashError::Failed(error.to_string()))
            })),
            ..CreateOptions::default()
        };
        let docs = [folder.path().join("d")];
        create(&docs, &path, &create_options, &Control::default()).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.remove(find(&archive, "d/a"));
        changes.add(&[folder.path().join("new")], None, false);
        let options = EditOptions {
            password: password.map(str::to_owned),
            ..options(folder.path())
        };
        let reports = Arc::new(Mutex::new(Vec::new()));
        let control = Control::new({
            let reports = reports.clone();
            move |progress| reports.lock().unwrap().push(progress)
        });
        changes.save(&options, &control).unwrap();
        fs::remove_file(folder.path().join("trash/a.7z")).unwrap();
        let archive = open(&path);
        assert_eq!(paths(&archive), ["d", "d/b", "d/c", "new"]);
        assert_eq!(read_with(&archive, "d/b", password).unwrap(), data);
        assert_eq!(read_with(&archive, "d/c", password).unwrap(), b"third");

        let reports = reports.lock().unwrap();
        // The program reads all data twice.
        let total = 2 * (300_000 + 200_000 + 5);
        assert!(
            reports
                .iter()
                .all(|report| report.total_bytes == Some(total))
        );
        assert!(reports.is_sorted_by_key(|report| report.bytes));
        assert_eq!(reports.last().unwrap().bytes, total);
    }
}

#[test]
fn a_zip_archive_from_windows_keeps_its_folders() {
    let folder = folder();
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in ["d\\a", "b"] {
        let options = SimpleFileOptions::default().system(zip::System::Dos);
        writer.start_file(name, options).unwrap();
        writer.write_all(b"data").unwrap();
    }
    let path = folder.path().join("a.zip");
    write(&path, writer.finish().unwrap().into_inner());
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "b"), "c").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    assert_eq!(paths(&open(&path)), ["c", "d", "d/a"]);
}

#[test]
fn the_metadata_of_the_mac_follows_its_item() {
    let cases: [(&str, &[&str], &[&str]); 2] = [
        (
            "a.zip",
            &["__MACOSX/d/._a", "__MACOSX/d/._b", "d/a", "d/b"],
            &["__MACOSX", "__MACOSX/e", "__MACOSX/e/._c", "e", "e/c"],
        ),
        (
            "a.tar",
            &["d/._a", "d/a", "d/._b", "d/b"],
            &["e", "e/._c", "e/c"],
        ),
    ];
    for (name, before, after) in cases {
        let folder = folder();
        let path = folder.path().join(name);
        let content = |name: &str| match name.contains("/._") {
            true => &APPLE_DOUBLE[..],
            false => &b"x"[..],
        };
        let files: Vec<_> = before.iter().map(|name| (*name, content(name))).collect();
        let records: Vec<_> = before
            .iter()
            .map(|name| file(name, content(name)))
            .collect();
        write(
            &path,
            if name == "a.zip" {
                zip(&files)
            } else {
                tar(&records)
            },
        );
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.rename(find(&archive, "d"), "e").unwrap();
        changes.rename(find(&archive, "d/a"), "c").unwrap();
        changes.remove(find(&archive, "d/b"));
        save(&changes, &options(folder.path())).unwrap();
        assert_eq!(paths(&open(&path)), after, "{name}");
    }
}

/// The start of a file with the metadata of another file.
const APPLE_DOUBLE: [u8; 8] = [0, 5, 0x16, 7, 0, 2, 0, 0];

#[test]
fn an_ordinary_file_with_the_name_of_metadata_stays() {
    let folder = folder();
    let files: [(&str, &[u8]); 9] = [
        ("__MACOSX/._d.txt", b"note 4"),
        ("d.txt", b"d"),
        ("._a.txt", b"note 1"),
        ("a.txt", b"a"),
        ("._b.txt", b"note 2"),
        ("b.txt", b"b"),
        ("._c.txt", b"\0\x05\x16"),
        ("c.txt", b"c"),
        ("e.txt", b"e"),
    ];
    for (name, data) in files {
        write(&folder.path().join("in").join(name), data);
    }
    let items = fs::read_dir(folder.path().join("in")).unwrap();
    let items: Vec<_> = items.map(|item| item.unwrap().path()).collect();
    for format in [
        CreateFormat::Zip,
        CreateFormat::SevenZip,
        CreateFormat::TarGz,
    ] {
        let name = format!("a.{}", format.extension());
        let path = folder.path().join(&name);
        let create_options = CreateOptions {
            format,
            exclusions: Vec::new(),
            ..CreateOptions::default()
        };
        create(&items, &path, &create_options, &Control::default()).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.rename(find(&archive, "a.txt"), "x.txt").unwrap();
        for removed in ["b.txt", "c.txt", "d.txt"] {
            changes.remove(find(&archive, removed));
        }
        save(&changes, &options(folder.path())).unwrap();
        let archive = open(&path);
        for (path, data) in [
            ("__MACOSX/._d.txt", &b"note 4"[..]),
            ("._a.txt", b"note 1"),
            ("._b.txt", b"note 2"),
            ("._c.txt", b"\0\x05\x16"),
            ("x.txt", b"a"),
        ] {
            assert_eq!(read(&archive, path), data, "{name}: {path}");
        }
    }
}

#[test]
fn a_new_item_replaces_another_one_or_gets_a_number() {
    let (folder, path) = sample("a.zip");
    write(&folder.path().join("new/A.txt"), "new");
    let new = [folder.path().join("new/A.txt")];
    let archive = open(&path);
    let docs = Some(find(&archive, "docs"));
    let mut changes = changes(&archive);
    // Two names that differ only in the case are the same file on most Macs.
    assert_eq!(changes.conflicts(&new, docs), ["A.txt"]);
    changes.add(&new, docs, false);
    assert_eq!(changes.additions()[0].name, "A 2.txt");
    assert!(changes.conflicts(&new, None).is_empty());

    changes.discard_addition(0);
    assert!(changes.is_empty());
    changes.add(&new, docs, true);
    changes.add(&new, docs, true);
    assert_eq!(changes.additions().len(), 1);
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(read(&archive, "docs/A.txt"), b"new");
    assert!(!paths(&archive).contains(&"docs/a.txt".to_owned()));
}

#[test]
fn a_replaced_folder_loses_its_content() {
    let (folder, path) = sample("a.zip");
    let archive = open(&path);
    let mut changes = changes(&archive);
    let docs = [folder.path().join("docs")];
    // The folder contains a.txt, tool, link, and b with two files.
    assert_eq!(changes.replaced_content(&docs, None), 6);
    changes.remove(find(&archive, "docs/tool"));
    let new = [folder.path().join("new/c.txt"), folder.path().join("new")];
    changes.add(&new, Some(find(&archive, "docs/b")), false);
    assert_eq!(changes.replaced_content(&docs, None), 7);
    // A file has no content, and an added folder is not in the archive.
    let docs = Some(find(&archive, "docs"));
    assert_eq!(changes.replaced_content(&["/a.txt".into()], docs), 0);
    let inner = Some(find(&archive, "docs/b"));
    assert_eq!(changes.replaced_content(&["/new".into()], inner), 0);
}

#[test]
fn an_archive_tells_how_many_hidden_items_a_change_drops() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let files: [(&str, &[u8]); 4] = [
        ("a.txt", b"first"),
        ("b.txt", b"second"),
        ("c.txt", b"third"),
        ("d.txt", b"other"),
    ];
    let mut data = zip(&files);
    write(&path, &data);
    assert_eq!(changes(&open(&path)).dropped_items(), 0);
    for name in [b"b.txt", b"c.txt"] {
        replace(&mut data, name, b"a.txt");
    }
    write(&path, data);
    let archive = open(&path);
    assert_eq!(paths(&archive), ["a.txt", "d.txt"]);
    let mut changes = changes(&archive);
    assert_eq!(changes.dropped_items(), 2);
    changes.rename(find(&archive, "d.txt"), "e.txt").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(read(&archive, "a.txt"), b"third");
    assert_eq!(Changes::new(archive).unwrap().dropped_items(), 0);
}

#[test]
fn the_exclusions_concern_only_the_content_of_an_added_folder() {
    let folder = folder();
    let root = folder.path();
    write(&root.join("old/target/old.txt"), "old");
    write(&root.join("old/a.txt"), "first");
    write(&root.join("target/new.txt"), "new");
    write(&root.join("target/target/x"), "x");
    write(&root.join("target/.DS_Store"), "x");
    write(&root.join("._notes"), "notes");
    run(root, "mkfifo", &["target/pipe"]);
    write(&root.join("target/secret"), "x");
    write(&root.join("target/closed/x"), "x");
    let close = |mode: u32| {
        for name in ["target/secret", "target/closed"] {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    for format in [
        CreateFormat::Zip,
        CreateFormat::SevenZip,
        CreateFormat::TarGz,
    ] {
        let path = root.join(format!("a.{}", format.extension()));
        let create_options = CreateOptions {
            format,
            exclusions: Vec::new(),
            ..CreateOptions::default()
        };
        let items = [root.join("old/target"), root.join("old/a.txt")];
        create(&items, &path, &create_options, &Control::default()).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.add(&[root.join("target"), root.join("._notes")], None, true);
        let options = EditOptions {
            exclusions: ["target", ".DS_Store", "._*"].map(str::to_owned).to_vec(),
            ..options(root)
        };
        close(0);
        let left_out = changes.left_out(&options, &Control::default()).unwrap();
        let saved = save(&changes, &options);
        close(0o700);
        let saved = saved.unwrap_or_else(|error| panic!("{format:?}: {error}"));
        assert_eq!(saved.left_out, left_out);
        let expected = [
            ("target/.DS_Store", LeftOutReason::Excluded),
            ("target/closed", LeftOutReason::NoPermission),
            ("target/pipe", LeftOutReason::Special),
            ("target/secret", LeftOutReason::NoPermission),
            ("target/target", LeftOutReason::Excluded),
        ];
        let expected = expected.map(|(name, reason)| LeftOutItem {
            path: root.join(name),
            name: name.to_owned(),
            reason,
        });
        assert_eq!(left_out, expected, "{format:?}");
        let expected = ["._notes", "a.txt", "target", "target/new.txt"];
        assert_eq!(paths(&open(&path)), expected, "{format:?}");
    }
}

#[test]
fn a_selected_item_that_does_not_fit_prevents_the_change() {
    let (folder, path) = sample("a.zip");
    let root = folder.path();
    let before = fs::read(&path).unwrap();
    run(root, "mkfifo", &["tool"]);
    write(&root.join("new/tool"), "x");
    write(&root.join("other/tool/x"), "x");
    let archive = open(&path);
    for (item, mode, reason) in [
        ("tool", 0o600, LeftOutReason::Special),
        ("new/tool", 0, LeftOutReason::NoPermission),
        ("other/tool", 0, LeftOutReason::NoPermission),
    ] {
        let item = root.join(item);
        fs::set_permissions(&item, fs::Permissions::from_mode(mode)).unwrap();
        let mut changes = changes(&archive);
        changes.add(
            std::slice::from_ref(&item),
            Some(find(&archive, "docs")),
            true,
        );
        // The error comes before the first progress.
        let control = Control::new(|_| panic!("the work starts"));
        let error = changes.save(&options(root), &control).unwrap_err();
        fs::set_permissions(&item, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(&error, Error::NotAdded { path, reason: found }
                if *path == item && *found == reason),
            "{error}"
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn an_addition_disappears_together_with_its_folder() {
    let (folder, path) = sample("a.zip");
    let archive = open(&path);
    let mut changes = changes(&archive);
    let new = [folder.path().join("new/c.txt")];
    let subfolder = find(&archive, "docs/b");
    changes.add(&new, Some(subfolder), false);
    write(&folder.path().join("new/b"), "file");
    changes.add(
        &[folder.path().join("new/b")],
        Some(find(&archive, "docs")),
        true,
    );
    assert!(changes.is_removed(find(&archive, "docs/b/empty")));
    assert_eq!(changes.additions().len(), 1);
    // The new item goes into the first folder that stays.
    changes.add(&new, Some(subfolder), false);
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(read(&archive, "docs/b"), b"file");
    assert_eq!(read(&archive, "docs/c.txt"), b"third");
}

#[test]
fn changes_reject_invalid_names() {
    let (_folder, path) = sample("a.zip");
    let archive = open(&path);
    let mut changes = changes(&archive);
    let id = find(&archive, "docs/a.txt");
    for name in ["", ".", "..", "a/b", "a\\b", "a\0", &"x".repeat(256)] {
        let error = changes.rename(id, name).unwrap_err();
        assert!(matches!(error, Error::InvalidName(_)), "{name}");
    }
    for name in ["tool", "TOOL"] {
        let error = changes.rename(id, name).unwrap_err();
        assert!(matches!(error, Error::AlreadyExists(_)), "{name}");
    }
    assert!(changes.is_empty());
    // The name of a removed item is free, and so is another case of the own name.
    changes.remove(find(&archive, "docs/tool"));
    changes.rename(id, "tool").unwrap();
    changes.rename(id, "A.txt").unwrap();
    assert_eq!(changes.new_name(id), Some("A.txt"));
    changes.rename(id, "a.txt").unwrap();
    assert_eq!(changes.new_name(id), None);
    // The return of the removed item needs its name.
    changes.rename(id, "tool").unwrap();
    let error = changes.restore(find(&archive, "docs/tool")).unwrap_err();
    assert!(matches!(error, Error::AlreadyExists(_)));
}

#[test]
fn an_archive_cannot_become_empty() {
    let (folder, path) = sample("a.zip");
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.remove(find(&archive, "docs"));
    let error = save(&changes, &options(folder.path())).unwrap_err();
    assert!(matches!(error, Error::NothingRemains), "{error}");
}

#[test]
fn a_failure_keeps_the_old_archive() {
    let (folder, path) = sample("a.zip");
    let before = fs::read(&path).unwrap();
    let archive = open(&path);
    let mut renamed = changes(&archive);
    renamed.rename(find(&archive, "docs"), "papers").unwrap();

    let failing = EditOptions {
        trash: Some(no_trash()),
        ..EditOptions::default()
    };
    let kept = not_replaced(save(&renamed, &failing).unwrap_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    let control = Control::default();
    control.cancel();
    let error = renamed.save(&options(folder.path()), &control).unwrap_err();
    assert!(matches!(error, Error::Canceled), "{error}");

    let mut missing = changes(&archive);
    missing.add(&[folder.path().join("missing")], None, false);
    assert!(save(&missing, &options(folder.path())).is_err());
    let mut itself = changes(&archive);
    itself.add(&[folder.path().to_owned()], None, false);
    let error = save(&itself, &options(folder.path())).unwrap_err();
    assert!(matches!(error, Error::ReplacesSource(_)), "{error}");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(files(folder.path()), ["a.zip"]);
    assert!(
        !tree(folder.path())
            .iter()
            .any(|item| item.starts_with(".valise"))
    );

    // The user accepts the loss of the old archive.
    let accepting = EditOptions {
        may_delete: kept,
        ..failing
    };
    save(&renamed, &accepting).unwrap();
    assert!(paths(&open(&path)).contains(&"papers/a.txt".to_owned()));
    // The identifiers belong to the old archive.
    let error = save(&renamed, &options(folder.path())).unwrap_err();
    assert!(matches!(error, Error::Changed(_)), "{error}");
}

#[test]
fn a_damaged_item_stays_as_it_is() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let mut data = zip(&[("a", b"first"), ("b", b"second")]);
    replace(&mut data, b"first", b"fIrst");
    write(&path, &data);
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "b"), "c").unwrap();
    save(&changes, &options(folder.path())).unwrap();
    let archive = open(&path);
    assert_eq!(read(&archive, "c"), b"second");
    let error = read_with(&archive, "a", None).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error}");
    let result = archive.verify(None, &Control::default()).unwrap();
    assert_eq!(result.damaged.len(), 1);
    assert!(result.unsupported.is_empty());
}

#[test]
fn an_unsupported_method_does_not_prevent_the_other_changes() {
    for format in [CreateFormat::Zip, CreateFormat::SevenZip] {
        let folder = folder();
        let root = folder.path();
        let path = root.join(format!("a.{}", format.extension()));
        write(&root.join("new"), "new");
        let data = match format {
            CreateFormat::Zip => unsupported_zip(),
            _ => unsupported_7z(),
        };
        write(&path, &data);
        let archive = open(&path);
        let result = archive.verify(None, &Control::default()).unwrap();
        assert!(!result.is_intact(), "{format:?}");
        assert_eq!((result.intact, result.damaged.len()), (1, 0), "{result:?}");
        let unsupported: Vec<_> = result.unsupported.iter().map(|item| &item.path).collect();
        assert_eq!(unsupported, ["a", "b"], "{format:?}");

        let mut changes = changes(&archive);
        changes.rename(find(&archive, "a"), "x").unwrap();
        changes.rename(find(&archive, "c"), "y").unwrap();
        changes.add(&[root.join("new")], None, false);
        save(&changes, &options(root)).unwrap_or_else(|error| panic!("{format:?}: {error}"));
        let archive = open(&path);
        assert_eq!(paths(&archive), ["b", "new", "x", "y"], "{format:?}");
        assert_eq!(read(&archive, "new"), b"new");
        assert_eq!(read(&archive, "y"), b"third");
        let error = read_with(&archive, "b", None).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{error}");
    }
}

/// The flags of a ZIP entry that describe the parameters of its method.
const METHOD_FLAGS: u8 = 0b110;

/// Creates a ZIP archive with two files whose method no program supports.
fn unsupported_zip() -> Vec<u8> {
    let mut data = zip(&[("a", b"first"), ("b", b"second"), ("c", b"third")]);
    for start in 0..data.len() - 60 {
        // The positions of the flags and the name in both headers.
        let (flags, name) = match &data[start..start + 4] {
            b"PK\x03\x04" => (6, 30),
            b"PK\x01\x02" => (8, 46),
            _ => continue,
        };
        if data[start + name] != b'c' {
            data[start + flags] |= METHOD_FLAGS;
            data[start + flags + 2] = 18;
        }
    }
    data
}

/// Creates a 7z archive with an unsupported method for the files "a" and "b".
fn unsupported_7z() -> Vec<u8> {
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    let entry = |name: &str| ArchiveEntry {
        name: name.to_owned(),
        has_stream: true,
        ..ArchiveEntry::default()
    };
    let readers = Vec::from([&b"first"[..], b"second"].map(SourceReader::new));
    writer
        .push_archive_entries(vec![entry("a"), entry("b")], readers)
        .unwrap();
    writer
        .push_archive_entry(entry("c"), Some(&b"third"[..]))
        .unwrap();
    let mut data = writer.finish().unwrap().into_inner();
    // The start of the file contains the checksums of both headers.
    let number = |data: &[u8], offset: usize| {
        usize::try_from(u64::from_le_bytes(*data[offset..].first_chunk().unwrap())).unwrap()
    };
    let start = 32 + number(&data, 12);
    // The first coder is LZMA2 with the identifier 0x21, and has one byte of parameters.
    let coder = data[start..]
        .windows(3)
        .position(|part| part == [0x21, 0x21, 1]);
    data[start + coder.unwrap() + 1] = 0x7f;
    let header = checksum(&data[start..start + number(&data, 20)]);
    data[28..32].copy_from_slice(&header.to_le_bytes());
    let first = checksum(&data[12..32]);
    data[8..12].copy_from_slice(&first.to_le_bytes());
    data
}

fn checksum(data: &[u8]) -> u32 {
    let mut checksum = flate2::Crc::new();
    checksum.update(data);
    checksum.sum()
}

#[test]
fn a_zip_archive_keeps_the_parameters_of_the_methods() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, unsupported_zip());
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.rename(find(&archive, "a"), "資料").unwrap();
    changes.remove(find(&archive, "c"));
    save(&changes, &options(folder.path())).unwrap();
    let data = fs::read(&path).unwrap();
    let mut source = ZipArchive::new(Cursor::new(&data)).unwrap();
    for (index, content) in [&b"first"[..], b"second"].into_iter().enumerate() {
        let mut file = source.by_index_raw(index).unwrap();
        let mut found = Vec::new();
        file.read_to_end(&mut found).unwrap();
        assert_eq!(found, content);
        let flags = u16::from(METHOD_FLAGS);
        assert_eq!(file.flags().as_u16() & flags, flags);
        let local = usize::try_from(file.header_start()).unwrap() + 6;
        assert_eq!(data[local] & METHOD_FLAGS, METHOD_FLAGS);
    }
}

#[test]
fn some_archives_do_not_accept_changes() {
    let (folder, _) = sample("a.zip");
    let path = |name: &str| folder.path().join(name);
    let options = CreateOptions {
        part_size: Some(64 << 10),
        ..CreateOptions::default()
    };
    create(
        &[path("docs")],
        &path("split.zip"),
        &options,
        &Control::default(),
    )
    .unwrap();
    run(folder.path(), "bsdtar", &["-cjf", "a.tar.bz2", "docs"]);
    run(
        folder.path(),
        "bsdtar",
        &["-cf", "a.cpio", "--format", "cpio", "docs"],
    );
    run(folder.path(), "gzip", &["-k", "docs/a.txt"]);
    let cases = [
        (path("split.zip.001"), "split"),
        (path("a.tar.bz2"), "compression"),
        (path("a.cpio"), "cpio"),
        (path("docs/a.txt.gz"), "Compressed file"),
        (fixture("rar5-solid.rar"), "RAR"),
    ];
    for (path, reason) in cases {
        let archive = open(&path);
        let error = archive.check_changeable().unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
        assert!(Changes::new(archive).is_err());
    }
    let archive = open(&path("a.zip"));
    archive.check_changeable().unwrap();
}

#[test]
fn a_changed_archive_keeps_its_attributes_and_the_link_to_it() {
    let (folder, path) = sample("a.zip");
    let attribute = "com.apple.quarantine";
    let value = "0081;00000000;Safari;";
    run(folder.path(), "xattr", &["-w", attribute, value, "a.zip"]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let alias = folder.path().join("alias.zip");
    symlink("a.zip", &alias).unwrap();
    let archive = open(&alias);
    let mut changes = changes(&archive);
    changes.remove(find(&archive, "docs/tool"));
    save(&changes, &options(folder.path())).unwrap();
    assert!(alias.is_symlink());
    assert_eq!(paths(&open(&path)).len(), 6);
    let mode = path.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = run(folder.path(), "xattr", &["-p", attribute, "a.zip"]);
    assert_eq!(text.trim(), value);
}

#[test]
fn a_read_only_archive_keeps_its_attributes() {
    for name in ["a.zip", "a.7z", "a.tar.gz"] {
        let (folder, path) = sample(name);
        let attributes = [
            ("com.apple.quarantine", "0081;00000000;Safari;"),
            ("com.example.tag", "red"),
        ];
        for (attribute, value) in attributes {
            run(folder.path(), "xattr", &["-w", attribute, value, name]);
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        let archive = open(&path);
        let mut changes = changes(&archive);
        changes.remove(find(&archive, "docs/tool"));
        save(&changes, &options(folder.path())).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o444, "{name}");
        for (attribute, value) in attributes {
            let text = run(folder.path(), "xattr", &["-p", attribute, name]);
            assert_eq!(text.trim(), value, "{name}");
        }
    }
}

#[test]
fn a_changed_archive_keeps_its_creation_date_and_its_access_list() {
    let (folder, path) = sample("a.zip");
    let created = SystemTime::UNIX_EPOCH + Duration::from_secs(MODIFIED.into());
    let times = FileTimes::new().set_created(created);
    fs::File::open(&path).unwrap().set_times(times).unwrap();
    let list = "everyone deny writeextattr";
    run(folder.path(), "chmod", &["+a", list, "a.zip"]);
    let archive = open(&path);
    let mut changes = changes(&archive);
    changes.remove(find(&archive, "docs/tool"));
    let options = EditOptions {
        access_lists: Some(AccessLists {
            copy: valise_macos::copy_access_list,
        }),
        ..options(folder.path())
    };
    save(&changes, &options).unwrap();
    let metadata = path.metadata().unwrap();
    assert_eq!(metadata.created().unwrap(), created);
    assert!(metadata.modified().unwrap() > created + Duration::from_secs(1));
    let text = run(folder.path(), "ls", &["-le", "a.zip"]);
    assert!(text.contains(list), "{text}");
}

#[test]
fn archives_of_other_programs_accept_changes() {
    let archives = [
        ("aes256.zip", Some("password")),
        ("bcj2.7z", None),
        ("encrypted-names.7z", Some("12345678")),
        ("unicode-path.zip", None),
    ];
    for (name, password) in archives {
        let folder = folder();
        let path = folder.path().join(name);
        fs::copy(fixture(name), &path).unwrap();
        let archive = match password {
            Some(password) => open_with(&path, password).unwrap(),
            None => open(&path),
        };
        let is_file = |id: &valise_core::EntryId| archive.entry(*id).kind == EntryKind::File;
        let file = archive.ids().find(is_file).unwrap();
        let old = archive.entry_path(file);
        let data = read_with(&archive, &old, password).unwrap();
        let mut changes = changes(&archive);
        changes.rename(file, "が").unwrap();
        let options = EditOptions {
            password: password.map(str::to_owned),
            ..options(folder.path())
        };
        save(&changes, &options).unwrap_or_else(|error| panic!("{name}: {error}"));

        let archive = match password {
            Some(password) => open_with(&path, password).unwrap(),
            None => open(&path),
        };
        let new = match old.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/が"),
            None => "が".to_owned(),
        };
        assert_eq!(read_with(&archive, &new, password).unwrap(), data, "{name}");
        assert_eq!(paths(&archive).len(), changes.archive().entries().len());
    }
}
