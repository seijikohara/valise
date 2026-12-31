//! Keeps the metadata of the Mac in archives, and restores it.

use std::{
    fs,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use rustix::fs::{XattrFlags, getxattr, setxattr};
use tempfile::TempDir;
use valise_core::{
    Changes, ConflictPolicy, Control, CreateFormat, CreateOptions, EditOptions, Error,
    ExtractOptions, Extraction, MacMetadata, Refusal, RefusedItem, Selection, create,
};

use crate::common::{
    CpioRecord, MODIFIED, file, find, folder, newc, open, paths, replace, tar, tree, write, zip,
};

const TAG: &str = "com.apple.metadata:_kMDItemUserTags";
const RESOURCES: &str = "com.apple.ResourceFork";
const QUARANTINE: &str = "com.apple.quarantine";
/// A list that forbids a new name and a move.
const ACCESS_LIST: &str = "everyone deny delete";

fn functions() -> MacMetadata {
    MacMetadata {
        pack: valise_macos::pack_metadata,
        unpack_attributes: valise_macos::unpack_attributes,
        unpack_access_list: valise_macos::unpack_access_list,
    }
}

fn set(item: &Path, name: &str, value: &str) {
    setxattr(item, name, value.as_bytes(), XattrFlags::empty()).unwrap();
}

fn get(item: &Path, name: &str) -> Option<String> {
    let mut value = [0; 100];
    let length = getxattr(item, name, &mut value[..]).ok()?;
    Some(String::from_utf8_lossy(&value[..length]).into_owned())
}

/// Runs a program of macOS that also reads or writes the metadata.
fn run(program: &str, arguments: &[&str], folder: &Path) -> String {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(output.status.success(), "{program}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn access_list(item: &Path) -> String {
    run("ls", &["-lde", item.to_str().unwrap()], Path::new("/"))
}

/// A folder with "旅行/が.txt", "旅行/b/plain", and metadata. The end of the value removes
/// the access control lists, which would prevent the cleanup.
struct Sample(TempDir);

impl Sample {
    fn new() -> Self {
        let folder = folder();
        let root = folder.path().join("旅行");
        let file = root.join("が.txt");
        write(&file, "text");
        write(&root.join("b/plain"), "plain");
        set(&file, TAG, "Red");
        set(&file, RESOURCES, "icon");
        set(&root, TAG, "Blue");
        for item in [&file, &root] {
            run("chmod", &["+a", ACCESS_LIST, item.to_str().unwrap()], &root);
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(MODIFIED.into());
            fs::File::open(item).unwrap().set_modified(time).unwrap();
        }
        Self(folder)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn create(&self, name: &str, options: &CreateOptions) -> PathBuf {
        let path = self.path().join(name);
        create(
            &[self.path().join("旅行")],
            &path,
            options,
            &Control::default(),
        )
        .unwrap();
        path
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        run("chmod", &["-R", "-N", "."], self.path());
    }
}

/// Returns the options that keep the metadata.
fn options(format: CreateFormat) -> CreateOptions {
    CreateOptions {
        format,
        mac_metadata: Some(functions()),
        ..CreateOptions::default()
    }
}

fn extract_with(archive: &Path, out: &Path, options: &ExtractOptions) -> Result<Extraction, Error> {
    open(archive).extract(&Selection::All, out, options, &Control::default())
}

fn restore(archive: &Path, out: &Path) -> Extraction {
    let options = ExtractOptions {
        mac_metadata: Some(functions()),
        restores_access_lists: true,
        ..ExtractOptions::default()
    };
    extract_with(archive, out, &options).unwrap()
}

/// Compares an extracted folder with the sample.
fn check(out: &Path, has_access_lists: bool) {
    // Some programs change the form of the name.
    let items = tree(out).into_iter();
    let items: Vec<String> = items.map(|item| item.replace("か\u{3099}", "が")).collect();
    assert_eq!(
        items,
        ["旅行/", "旅行/b/", "旅行/b/plain=plain", "旅行/が.txt=text"]
    );
    let root = out.join("旅行");
    let file = root.join("が.txt");
    assert_eq!(get(&file, TAG).as_deref(), Some("Red"));
    assert_eq!(get(&file, RESOURCES).as_deref(), Some("icon"));
    assert_eq!(get(&root, TAG).as_deref(), Some("Blue"));
    for item in [&root, &file] {
        assert_eq!(access_list(item).contains(ACCESS_LIST), has_access_lists);
        assert_eq!(item.metadata().unwrap().mtime(), i64::from(MODIFIED));
    }
    assert!(!access_list(&root.join("b/plain")).contains(ACCESS_LIST));
}

#[test]
fn all_formats_keep_the_metadata() {
    let sample = Sample::new();
    for format in CreateFormat::ALL {
        let name = format!("a.{}", format.extension());
        let archive = sample.create(&name, &options(format));
        let metadata = match format {
            CreateFormat::Zip | CreateFormat::SevenZip => [
                "__MACOSX",
                "__MACOSX/._旅行",
                "__MACOSX/旅行",
                "__MACOSX/旅行/._が.txt",
            ]
            .as_slice(),
            _ => &["._旅行", "旅行/._が.txt"],
        };
        let items = paths(&open(&archive));
        let items: Vec<&str> = items
            .iter()
            .map(String::as_str)
            .filter(|path| path.contains("._") || path.starts_with("__MACOSX"))
            .collect();
        assert_eq!(items, metadata, "{name}");
        let out = sample.path().join(format!("out {name}"));
        let result = restore(&archive, &out);
        assert_eq!(result.files, 2);
        assert!(result.without_metadata.is_empty());
        check(&out, true);
    }
}

#[test]
fn a_new_archive_has_no_metadata_without_the_option() {
    let sample = Sample::new();
    let archive = sample.create("a.zip", &CreateOptions::default());
    let expected = ["旅行", "旅行/b", "旅行/b/plain", "旅行/が.txt"];
    assert_eq!(paths(&open(&archive)), expected);
}

#[test]
fn the_programs_of_macos_restore_the_metadata() {
    let sample = Sample::new();
    let folder = sample.path();
    sample.create("a.zip", &options(CreateFormat::Zip));
    run("ditto", &["-x", "-k", "a.zip", "ditto"], folder);
    check(&folder.join("ditto"), true);
    for format in [CreateFormat::TarGz, CreateFormat::TarXz] {
        let name = format!("a.{}", format.extension());
        sample.create(&name, &options(format));
        let out = format!("bsdtar {name}");
        fs::create_dir(folder.join(&out)).unwrap();
        run("bsdtar", &["-xpf", &name, "-C", &out], folder);
        check(&folder.join(&out), true);
    }
}

#[test]
fn restores_the_metadata_of_other_programs() {
    let sample = Sample::new();
    let folder = sample.path();
    run(
        "ditto",
        &[
            "-c",
            "-k",
            "--sequesterRsrc",
            "--keepParent",
            "旅行",
            "ditto.zip",
        ],
        folder,
    );
    run("bsdtar", &["-czf", "bsdtar.tar.gz", "旅行"], folder);
    for name in ["ditto.zip", "bsdtar.tar.gz"] {
        let out = folder.join(format!("out {name}"));
        assert!(
            restore(&folder.join(name), &out)
                .without_metadata
                .is_empty()
        );
        if name == "ditto.zip" {
            // The program leaves the metadata of the selected folder out.
            assert_eq!(get(&out.join("旅行"), TAG), None);
            set(&out.join("旅行"), TAG, "Blue");
            let list = out.join("旅行");
            run("chmod", &["+a", ACCESS_LIST, list.to_str().unwrap()], &out);
        }
        check(&out, true);
    }
}

#[test]
fn an_archive_changes_neither_the_quarantine_nor_the_access() {
    let sample = Sample::new();
    // An approval of the user, which an archive could forge.
    let file = sample.path().join("旅行/が.txt");
    set(&file, QUARANTINE, "00c1;1;Safari;");
    let archive = sample.create("a.zip", &options(CreateFormat::Zip));
    let out = sample.path().join("out");
    restore(&archive, &out);
    assert_eq!(get(&out.join("旅行/が.txt"), QUARANTINE), None);

    let origin = "0081;1;Safari;";
    set(&archive, QUARANTINE, origin);
    let out = sample.path().join("downloaded");
    restore(&archive, &out);
    check(&out, false);
    for item in ["旅行", "旅行/が.txt", "旅行/b/plain"] {
        assert_eq!(
            get(&out.join(item), QUARANTINE).as_deref(),
            Some(origin),
            "{item}"
        );
    }
}

#[test]
fn a_damage_of_the_metadata_loses_no_file() {
    let sample = Sample::new();
    let archive = sample.create("a.tar.gz", &options(CreateFormat::TarGz));
    let mut tar = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(fs::File::open(archive).unwrap()),
        &mut tar,
    )
    .unwrap();
    // The marker of the attributes.
    replace(&mut tar, b"ATTR", b"XXXX");
    // The attributes before the marker stay valid, so the size of the first part is wrong too.
    replace(
        &mut tar,
        b"\x00\x05\x16\x07\x00\x02\x00\x00",
        b"\x00\x05\x16\x07\xff\xff\xff\xff",
    );
    let path = sample.path().join("a.tar");
    write(&path, tar);
    let out = sample.path().join("out");
    let result = restore(&path, &out);
    let expected = [out.join("旅行"), out.join("旅行/が.txt")];
    assert_eq!(result.without_metadata, expected);
    assert_eq!(fs::read(&expected[1]).unwrap(), b"text");

    // The checksum of the data is wrong.
    let content: &[u8] = b"\x00\x05\x16\x07 metadata";
    let mut data = zip(&[("d/a", b"text"), ("__MACOSX/d/._a", content)]);
    replace(&mut data, b" metadata", b" Metadata");
    let path = sample.path().join("damaged.zip");
    write(&path, data);
    let out = sample.path().join("zip");
    let result = restore(&path, &out);
    assert_eq!(result.without_metadata, [out.join("d/a")]);
    assert_eq!(tree(&out), ["d/", "d/a=text"]);
}

#[test]
fn an_item_with_another_content_is_no_metadata() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("d/a", b"text"), ("d/._a", b"notes")]));
    let out = folder.path().join("out");
    assert!(restore(&path, &out).without_metadata.is_empty());
    assert_eq!(tree(&out), ["d/", "d/._a=notes", "d/a=text"]);
}

/// The start of a file with metadata. No function of macOS accepts the rest.
const APPLE_DOUBLE: &[u8] = b"\x00\x05\x16\x07 metadata";
/// The content of an ordinary file.
const NOTES: &[u8] = b"notes";

/// The archives for the tests with ordinary files. The list of the first three shows the
/// content of such a file, and the list of the other ones does not.
const ARCHIVES: [(&str, bool); 5] = [
    ("a.zip", true),
    ("a.tar", true),
    ("a.tar.gz", true),
    ("a.7z", false),
    ("a.cpio", false),
];

fn write_archive(folder: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = folder.join(name);
    let tar = || {
        let records: Vec<_> = files.iter().map(|(name, data)| file(name, data)).collect();
        tar(&records)
    };
    match name {
        "a.zip" => write(&path, zip(files)),
        "a.tar" => write(&path, tar()),
        "a.tar.gz" => {
            let output = fs::File::create(&path).unwrap();
            let mut encoder = flate2::write::GzEncoder::new(output, flate2::Compression::fast());
            std::io::Write::write_all(&mut encoder, &tar()).unwrap();
            encoder.finish().unwrap();
        }
        "a.7z" => {
            let mut writer = sevenz_rust2::ArchiveWriter::create(&path).unwrap();
            for (name, data) in files {
                let entry = sevenz_rust2::ArchiveEntry::new_file(name);
                writer.push_archive_entry(entry, Some(*data)).unwrap();
            }
            writer.finish().unwrap();
        }
        _ => {
            let records = (1..).zip(files).map(|(inode, (name, data))| CpioRecord {
                name,
                inode,
                links: 1,
                data,
            });
            write(&path, newc(&records.collect::<Vec<_>>()));
        }
    }
    path
}

#[test]
fn an_extraction_loses_no_ordinary_file_with_the_name_of_metadata() {
    // The files, the new items, and the ones that some lists hide.
    type Case<'a> = (&'a [(&'a str, &'a [u8])], &'a [&'a str], &'a [&'a str]);
    let cases: [Case<'_>; 7] = [
        (
            &[("x", b"text"), ("._x", NOTES)],
            &["._x=notes", "x=text"],
            &["._x"],
        ),
        (&[("._x", NOTES)], &["._x=notes"], &["._x"]),
        // A short file and an empty file have no complete marker.
        (
            &[("d/x", b"text"), ("d/._x", b"\0\x05"), ("d/._y", b"")],
            &["d/", "d/._x=\0\u{5}", "d/._y=", "d/x=text"],
            &["d/._x", "d/._y"],
        ),
        (&[("x", b"text"), ("._x", APPLE_DOUBLE)], &["x=text"], &[]),
        (
            &[("d/x", b"text"), ("__MACOSX/d/._x", NOTES)],
            &[
                "__MACOSX/",
                "__MACOSX/d/",
                "__MACOSX/d/._x=notes",
                "d/",
                "d/x=text",
            ],
            &["__MACOSX/d/._x"],
        ),
        // A folder with metadata appears only for the ordinary file.
        (
            &[
                ("d/x", b"text"),
                ("__MACOSX/d/._x", APPLE_DOUBLE),
                ("__MACOSX/e/._z", APPLE_DOUBLE),
                ("__MACOSX/f/._y", NOTES),
            ],
            &[
                "__MACOSX/",
                "__MACOSX/f/",
                "__MACOSX/f/._y=notes",
                "d/",
                "d/x=text",
            ],
            &["__MACOSX/f/._y"],
        ),
        (
            &[("__MACOSX/x", b"text"), ("__MACOSX/._x", APPLE_DOUBLE)],
            &["__MACOSX/", "__MACOSX/x=text"],
            &[],
        ),
    ];
    for (files, expected, hidden) in cases {
        for (name, shows_content) in ARCHIVES {
            for functions in [None, Some(functions())] {
                let folder = folder();
                let path = write_archive(folder.path(), name, files);
                let archive = open(&path);
                let listed: Vec<_> = hidden
                    .iter()
                    .map(|path| archive.entry(find(&archive, path)).is_mac_metadata())
                    .collect();
                assert_eq!(
                    listed,
                    vec![!shows_content; hidden.len()],
                    "{name} {files:?}"
                );
                let options = ExtractOptions {
                    mac_metadata: functions,
                    ..ExtractOptions::default()
                };
                let out = folder.path().join("out");
                let result = extract_with(&path, &out, &options).unwrap();
                let count = expected.iter().filter(|item| !item.ends_with('/')).count();
                assert_eq!(result.files, count, "{name} {files:?}");
                assert!(result.refused.is_empty());
                // The new items get a folder if the list shows more than one item.
                let root = if out.join("a").exists() {
                    out.join("a")
                } else {
                    out.clone()
                };
                assert_eq!(tree(&root), expected, "{name} {files:?}");
                assert_eq!(result.items.len(), items_at_top(&out), "{name} {files:?}");
                let mut found: Vec<_> = hidden.iter().map(|path| root.join(path)).collect();
                found.retain(|_| !shows_content);
                assert_eq!(result.hidden_files, found, "{name} {files:?}");
            }
        }
    }
}

#[test]
fn a_selection_names_the_ordinary_files_next_to_its_items() {
    let files: [(&str, &[u8]); 6] = [
        ("x", b"text"),
        ("._x", NOTES),
        ("d/y", b"text"),
        ("d/._y", NOTES),
        ("z", b"text"),
        ("._z", APPLE_DOUBLE),
    ];
    for name in ["a.7z", "a.cpio"] {
        let folder = folder();
        let archive = open(&write_archive(folder.path(), name, &files));
        let options = ExtractOptions {
            mac_metadata: Some(functions()),
            ..ExtractOptions::default()
        };
        let extract = |paths: &[&str]| {
            let ids = paths.iter().map(|path| find(&archive, path)).collect();
            let out = folder.path().join(paths.join(" ").replace('/', " "));
            let selection = Selection::Items(ids);
            let result = archive.extract(&selection, &out, &options, &Control::default());
            (result.unwrap().left_out_files, tree(&out))
        };
        let (left_out, items) = extract(&["x", "d", "z"]);
        assert_eq!(left_out, ["._x"], "{name}");
        // The folder is complete.
        assert_eq!(
            items,
            ["d/", "d/._y=notes", "d/y=text", "x=text", "z=text"],
            "{name}"
        );
        assert_eq!(extract(&["d/y"]).0, ["d/._y"], "{name}");
        // The user selected the file.
        let (left_out, items) = extract(&["x", "._x"]);
        assert!(left_out.is_empty(), "{name}: {left_out:?}");
        assert_eq!(items, ["._x=notes", "x=text"], "{name}");
        let out = folder.path().join("all");
        let result = archive.extract(&Selection::All, &out, &options, &Control::default());
        assert!(result.unwrap().left_out_files.is_empty(), "{name}");
    }
}

fn items_at_top(folder: &Path) -> usize {
    fs::read_dir(folder).unwrap().count()
}

#[test]
fn an_ordinary_file_that_the_list_hides_replaces_nothing() {
    let folder = folder();
    let files: [(&str, &[u8]); 2] = [("x", b"text"), ("._x", NOTES)];
    let path = write_archive(folder.path(), "a.7z", &files);
    let extract = |conflict| {
        let out = folder.path().join(format!("{conflict:?}"));
        write(&out.join("x"), "old");
        write(&out.join("._x"), "old notes");
        let options = ExtractOptions {
            conflict,
            trash: Some(crate::common::trash(folder.path()).0),
            ..ExtractOptions::default()
        };
        let result = extract_with(&path, &out, &options).unwrap();
        (tree(&out), result.skipped.len())
    };
    let old = ["._x=old notes", "x=old"].map(str::to_owned);
    assert_eq!(extract(ConflictPolicy::Skip), (old.to_vec(), 2));
    let (items, _) = extract(ConflictPolicy::Replace);
    assert_eq!(items, ["._x 2=notes", "._x=old notes", "x=text"]);
}

#[test]
fn an_encrypted_file_with_the_name_of_metadata_needs_the_password() {
    let folder = folder();
    write(&folder.path().join("d/x"), "text");
    write(&folder.path().join("d/._x"), NOTES);
    for format in [CreateFormat::Zip, CreateFormat::SevenZip] {
        let path = folder.path().join(format!("a.{}", format.extension()));
        let password = Some("password".to_owned());
        let options = CreateOptions {
            format,
            password: password.clone(),
            exclusions: Vec::new(),
            ..CreateOptions::default()
        };
        let root = folder.path().join("d");
        create(&[root], &path, &options, &Control::default()).unwrap();
        let out = folder.path().join(format!("out {}", format.extension()));
        let error = extract_with(&path, &out, &ExtractOptions::default()).unwrap_err();
        assert!(matches!(error, Error::PasswordRequired), "{error}");
        let options = ExtractOptions {
            password,
            ..ExtractOptions::default()
        };
        let result = extract_with(&path, &out, &options).unwrap();
        assert_eq!(tree(&out), ["d/", "d/._x=notes", "d/x=text"]);
        assert_eq!(result.hidden_files, [out.join("d/._x")]);
    }
}

#[test]
fn an_unreadable_file_with_the_name_of_metadata_is_not_lost_in_silence() {
    let folder = folder();
    let mut data = zip(&[("d/x", b"text"), ("d/._x", NOTES)]);
    // No program knows the method of the second file.
    for (start, offset) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
        let headers = data.windows(4).enumerate();
        let mut positions = headers.filter(|(_, part)| part == start);
        let position = positions.nth(1).unwrap().0 + offset;
        data[position] = 77;
    }
    let path = folder.path().join("a.zip");
    write(&path, data);
    let out = folder.path().join("out");
    let result = restore(&path, &out);
    assert_eq!(tree(&out), ["d/", "d/x=text"]);
    let refused = RefusedItem {
        path: "d/._x".to_owned(),
        reason: Refusal::Unidentified,
    };
    assert_eq!(result.refused, [refused]);
}

#[test]
fn visible_metadata_stays_an_item() {
    let sample = Sample::new();
    let archive = sample.create("a.tar.gz", &options(CreateFormat::TarGz));
    let options = ExtractOptions {
        mac_metadata: Some(functions()),
        includes_mac_metadata: true,
        ..ExtractOptions::default()
    };
    let out = sample.path().join("out");
    extract_with(&archive, &out, &options).unwrap();
    let root = out.join("a/旅行");
    assert!(root.join("._が.txt").is_file());
    assert_eq!(get(&root.join("が.txt"), TAG), None);
}

#[test]
fn a_new_item_of_an_existing_archive_keeps_its_metadata() {
    for name in ["a.zip", "a.7z", "a.tar.gz"] {
        let sample = Sample::new();
        let formats = CreateFormat::ALL.into_iter();
        let format = formats
            .rev()
            .find(|format| name.ends_with(format.extension()));
        let options = CreateOptions {
            format: format.unwrap(),
            ..CreateOptions::default()
        };
        let path = sample.create(name, &options);
        write(&sample.path().join("new"), "new");
        set(&sample.path().join("new"), TAG, "Green");
        let archive = open(&path);
        let mut changes = Changes::new(archive.clone()).unwrap();
        changes.add(
            &[sample.path().join("new")],
            Some(archive.roots()[0]),
            false,
        );
        let options = EditOptions {
            mac_metadata: Some(functions()),
            trash: Some(crate::common::trash(sample.path()).0),
            ..EditOptions::default()
        };
        changes.save(&options, &Control::default()).unwrap();
        let expected = match name {
            "a.tar.gz" => "旅行/._new",
            _ => "__MACOSX/旅行/._new",
        };
        let paths = paths(&open(&path));
        assert!(paths.contains(&expected.to_owned()), "{paths:?}");
        assert!(paths.contains(&"旅行/new".to_owned()), "{paths:?}");
    }
}
