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
    Changes, Control, CreateFormat, CreateOptions, EditOptions, Error, ExtractOptions, Extraction,
    MacMetadata, Selection, create,
};

use crate::common::{MODIFIED, folder, open, paths, replace, tree, write, zip};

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
    assert_eq!(tree(&out), ["d/", "d/a=text"]);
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
