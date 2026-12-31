//! Extracts into volumes that support less than APFS.

use std::{
    fs,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use tempfile::TempDir;
use valise_core::{
    Archive, ConflictPolicy, Control, Error, ExtractOptions, Refusal, RefusedItem, Selection,
    available_space, recover,
};

use crate::common::{
    CpioRecord, MODIFIED, TarRecord, directory, extract, file, folder, hard_link, link, newc,
    no_trash, noise, not_replaced, open, run, tar, trash, tree, write,
};
use crate::recovery::end_extraction_early;

const QUARANTINE: &str = "0083;65000000;Browser;12345678-1234-1234-1234-123456789012";

/// A disk image with another file system, such as on an USB flash drive.
struct Volume {
    folder: TempDir,
}

impl Volume {
    /// Creates and attaches an image with the file system exFAT.
    fn new() -> Self {
        Self::with("ExFAT")
    }

    /// Creates and attaches an image with 40 MB.
    fn with(file_system: &str) -> Self {
        let folder = folder();
        fs::create_dir(folder.path().join("volume")).unwrap();
        let options = ["create", "-quiet", "-size", "40m", "-fs", file_system];
        let options = [&options[..], &["-volname", "Valise test", "image.dmg"]].concat();
        run(folder.path(), "hdiutil", &options);
        let options = ["attach", "-quiet", "-nobrowse", "-mountpoint", "volume"];
        let options = [&options[..], &["image.dmg"]].concat();
        run(folder.path(), "hdiutil", &options);
        Self { folder }
    }

    /// Returns a path on the volume. macOS adds its own files at the top.
    fn path(&self) -> PathBuf {
        self.folder.path().join("volume/out")
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        let detached = Command::new("hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(self.folder.path().join("volume"))
            .status();
        assert!(detached.is_ok_and(|status| status.success()) || std::thread::panicking());
    }
}

/// Returns the content of a folder without the files for the extended attributes.
fn visible(folder: &Path) -> Vec<String> {
    let mut items = tree(folder);
    items.retain(|item| !item.split('/').any(|part| part.starts_with("._")));
    items
}

fn quarantined_file(folder: &Path, name: &str, data: &[u8]) {
    write(&folder.join(name), data);
    run(
        folder,
        "xattr",
        &["-w", "com.apple.quarantine", QUARANTINE, name],
    );
}

fn quarantined(folder: &Path, name: &str, records: &[u8]) -> Archive {
    quarantined_file(folder, name, records);
    open(&folder.join(name))
}

fn check_quarantine(folder: &Path, path: &str) {
    let value = run(folder, "xattr", &["-p", "com.apple.quarantine", path]);
    // macOS can change the flags at the start.
    let (_, value) = value.trim_end().split_once(';').unwrap();
    assert_eq!(value, QUARANTINE.split_once(';').unwrap().1, "{path}");
}

#[test]
fn exfat_keeps_the_quarantine_attribute_of_all_items() {
    let volume = Volume::new();
    let out = volume.path();
    let folder = folder();
    let single = quarantined(folder.path(), "a.tar", &tar(&[file("single.txt", b"1")]));
    let result = extract(&single, &out).unwrap();
    assert_eq!(result.items, [out.join("single.txt")]);
    check_quarantine(&out, "single.txt");

    let records = [directory("top/"), file("top/program", b"2")];
    let with_folder = quarantined(folder.path(), "b.tar", &tar(&records));
    let result = extract(&with_folder, &out).unwrap();
    assert_eq!(result.items, [out.join("top")]);
    check_quarantine(&out, "top");
    check_quarantine(&out, "top/program");

    // The replaced item takes its own attribute along.
    let (trash, trash_content) = trash(volume.folder.path().join("volume").as_path());
    let options = ExtractOptions {
        conflict: ConflictPolicy::Replace,
        trash: Some(trash),
        ..ExtractOptions::default()
    };
    let result = single
        .extract(&Selection::All, &out, &options, &Control::default())
        .unwrap();
    assert_eq!(result.items, [out.join("single.txt")]);
    check_quarantine(&out, "single.txt");
    assert_eq!(visible(&out), ["single.txt=1", "top/", "top/program=2"]);
    check_quarantine(&volume.folder.path().join("volume/trash"), "single.txt");
    assert_eq!(trash_content().len(), 2, "{:?}", trash_content());
}

#[test]
fn exfat_deletes_an_unchanged_folder_after_one_permission() {
    let volume = Volume::new();
    let out = volume.path();
    let folder = folder();
    let path = folder.path().join("a.tar");
    write(&path, tar(&[directory("d/"), file("d/new", b"new")]));
    let archive = open(&path);
    for name in ["memo.txt", "empty"] {
        quarantined_file(&out, &format!("d/sub/{name}"), b"");
    }
    write(&out.join("d/sub/memo.txt"), "memo");
    let replace = |may_delete| {
        let options = ExtractOptions {
            conflict: ConflictPolicy::Replace,
            trash: Some(no_trash()),
            may_delete,
            ..ExtractOptions::default()
        };
        archive.extract(&Selection::All, &out, &options, &Control::default())
    };
    let known = not_replaced(replace(Vec::new()).unwrap_err());
    write(&out.join("d/sub/added.txt"), "added");
    let items = not_replaced(replace(known.clone()).unwrap_err());
    assert_ne!(items, known);
    replace(items).unwrap();
    assert_eq!(visible(&out), ["d/", "d/new=new"]);
}

#[test]
fn exfat_gets_the_replaced_items_back_after_an_early_end() {
    let volume = Volume::new();
    let (out, top) = (volume.path(), volume.folder.path().join("volume"));
    write(&top.join("archive"), tar(&[file("a.txt", b"new")]));
    fs::create_dir(&out).unwrap();
    quarantined_file(&out, "a.txt", b"old");
    end_extraction_early(&top);

    let recovery = recover(&top.join("records"));
    assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
    // The volume stores the attribute in another file, which is no item of the user.
    assert_eq!(recovery.restored.len(), 1, "{:?}", recovery.restored);
    assert_eq!(visible(&out), ["a 2.txt=old", "a.txt=new"]);
    check_quarantine(&out, "a 2.txt");
}

#[test]
fn exfat_gets_a_copy_for_each_hard_link() {
    let volume = Volume::new();
    let out = volume.path();
    let folder = folder();
    let content = noise(600_000);
    let records = [
        directory("d/"),
        file("d/a", &content),
        hard_link("d/b", "d/a"),
        hard_link("d/c", "d/b"),
    ];
    let archive = quarantined(folder.path(), "a.tar", &tar(&records));
    let result = extract(&archive, &out).unwrap();
    assert!(result.refused.is_empty());
    assert_eq!((result.files, result.bytes), (3, 1_800_000));
    for path in ["d/a", "d/b", "d/c"] {
        assert!(fs::read(out.join(path)).unwrap() == content, "{path}");
        let modified = fs::metadata(out.join(path)).unwrap().mtime();
        assert_eq!(modified, i64::from(MODIFIED), "{path}");
        check_quarantine(&out, path);
    }
}

#[test]
fn a_small_volume_shows_its_real_space() {
    let volume = Volume::new();
    let folder = folder();
    let path = folder.path().join("a.tar");
    write(&path, tar(&[file("a", &noise(45_000_000))]));
    let error = extract(&open(&path), &volume.path()).unwrap_err();
    let free = available_space(&volume.path()).unwrap();
    assert!(
        matches!(error, Error::NotEnoughSpace { needed, available }
            if needed > 45_000_000 && available.abs_diff(free) < 1_000_000),
        "{error}"
    );
    assert!(free > 30_000_000);
    assert!(tree(&volume.path()).is_empty());
}

/// The content of an ordinary file.
const NOTES: &[u8] = b"notes";
/// The start of a file with metadata of the Mac.
const APPLE_DOUBLE: &[u8] = b"\x00\x05\x16\x07 metadata";

/// The file systems that keep the attributes of the file "x" in the file "._x".
const WITH_COMPANIONS: [&str; 2] = ["ExFAT", "MS-DOS"];

/// Returns the archive "a.tar" with or without the quarantine attribute.
fn archive_of(folder: &Path, is_quarantined: bool, records: &[TarRecord<'_>]) -> Archive {
    if is_quarantined {
        quarantined(folder, "a.tar", &tar(records))
    } else {
        let path = folder.join("a.tar");
        write(&path, tar(records));
        open(&path)
    }
}

fn refused(paths: &[&str]) -> Vec<RefusedItem> {
    let items = paths.iter().map(|path| RefusedItem {
        path: (*path).to_owned(),
        reason: Refusal::ReservedName,
    });
    items.collect()
}

fn check_no_quarantine(folder: &Path, path: &str) {
    let names = run(folder, "xattr", &[path]);
    assert!(!names.contains("com.apple.quarantine"), "{path}: {names}");
}

#[test]
fn an_ordinary_file_never_takes_the_place_of_the_attributes() {
    for system in WITH_COMPANIONS {
        let volume = Volume::with(system);
        for is_quarantined in [true, false] {
            for (index, content) in [NOTES, b""].into_iter().enumerate() {
                let (x, notes) = (file("d/x", b"text"), file("d/._x", content));
                for (order, records) in [[x, notes], [notes, x]].iter().enumerate() {
                    let case = format!("{system} {is_quarantined} {index} {order}");
                    let folder = folder();
                    let archive = archive_of(folder.path(), is_quarantined, records);
                    let out = volume.path().join(&case);
                    let result = extract(&archive, &out).unwrap();
                    assert_eq!(result.refused, refused(&["d/._x"]), "{case}");
                    assert_eq!((result.files, result.bytes), (1, 4), "{case}");
                    assert_eq!(visible(&out), ["d/", "d/x=text"], "{case}");
                    assert!(!out.join("d/._x 2").exists(), "{case}");
                    if is_quarantined {
                        check_quarantine(&out, "d/x");
                    } else {
                        check_no_quarantine(&out, "d/x");
                    }
                }
            }
        }
    }
}

#[test]
fn exfat_gets_an_ordinary_file_without_a_neighbor() {
    let volume = Volume::new();
    let folder = folder();
    let records = [file("d/._y", NOTES), file("d/z", b"text")];
    // Nothing else needs the name.
    let archive = archive_of(folder.path(), false, &records);
    let out = volume.path().join("plain");
    let result = extract(&archive, &out).unwrap();
    assert!(result.refused.is_empty(), "{:?}", result.refused);
    assert_eq!((result.files, result.bytes), (2, 9));
    assert_eq!(fs::read(out.join("d/._y")).unwrap(), NOTES);
    let modified = fs::metadata(out.join("d/._y")).unwrap().mtime();
    assert_eq!(modified, i64::from(MODIFIED));
    // The file cannot get the quarantine attribute.
    let archive = archive_of(folder.path(), true, &records);
    let out = volume.path().join("quarantined");
    let result = extract(&archive, &out).unwrap();
    assert_eq!(result.refused, refused(&["d/._y"]));
    assert_eq!(visible(&out), ["d/", "d/z=text"]);
    assert!(!out.join("d/._y").exists());
    check_quarantine(&out, "d/z");
}

#[test]
fn exfat_refuses_an_ordinary_file_that_the_list_hides() {
    let volume = Volume::new();
    let folder = folder();
    let record = |name, inode, data| CpioRecord {
        name,
        inode,
        links: 1,
        data,
    };
    let records = [
        record("._x", 1, NOTES),
        record("x", 2, b"text"),
        record("__MACOSX/._y", 3, NOTES),
    ];
    quarantined_file(folder.path(), "a.cpio", &newc(&records));
    write(&folder.path().join("b.cpio"), newc(&records));

    let out = volume.path().join("quarantined");
    let result = extract(&open(&folder.path().join("a.cpio")), &out).unwrap();
    assert_eq!(result.refused, refused(&["._x", "__MACOSX/._y"]));
    assert!(result.hidden_files.is_empty());
    assert_eq!(visible(&out), ["x=text"]);
    check_quarantine(&out, "x");

    let out = volume.path().join("plain");
    let result = extract(&open(&folder.path().join("b.cpio")), &out).unwrap();
    assert_eq!(result.refused, refused(&["._x"]));
    assert_eq!(result.hidden_files, [out.join("__MACOSX/._y")]);
    assert_eq!(fs::read(out.join("__MACOSX/._y")).unwrap(), NOTES);
}

#[test]
fn exfat_keeps_the_attributes_of_an_existing_file() {
    let volume = Volume::new();
    let folder = folder();
    let records = [file("._x", NOTES), file("z", b"text")];
    let archive = archive_of(folder.path(), false, &records);
    let selection = Selection::Items(archive.roots().to_vec());
    for conflict in [ConflictPolicy::KeepBoth, ConflictPolicy::Replace] {
        let out = volume.path().join(format!("{conflict:?}"));
        write(&out.join("x"), "old");
        quarantined_file(&out, "x", b"old");
        let options = ExtractOptions {
            conflict,
            trash: Some(trash(&volume.folder.path().join("volume")).0),
            ..ExtractOptions::default()
        };
        let result = archive
            .extract(&selection, &out, &options, &Control::default())
            .unwrap();
        assert_eq!(result.refused, refused(&["._x"]), "{conflict:?}");
        assert_eq!(visible(&out), ["x=old", "z=text"], "{conflict:?}");
        check_quarantine(&out, "x");
    }
}

#[test]
fn exfat_gets_the_other_names_of_a_refused_file() {
    let volume = Volume::new();
    let folder = folder();
    let records = [
        file("d/._x", NOTES),
        hard_link("d/copy", "d/._x"),
        file("d/x", b"text"),
        link("d/link", "x"),
        file("d/._link", NOTES),
    ];
    let archive = archive_of(folder.path(), false, &records);
    let out = volume.path();
    let result = extract(&archive, &out).unwrap();
    assert_eq!(result.refused, refused(&["d/._x", "d/._link"]));
    assert_eq!((result.files, result.bytes), (2, 9));
    let expected = ["d/", "d/copy=notes", "d/link->x", "d/x=text"];
    assert_eq!(visible(&out), expected);
}

#[test]
fn exfat_refuses_visible_metadata_only_with_the_quarantine_attribute() {
    let volume = Volume::new();
    let records = [file("d/._x", APPLE_DOUBLE), file("d/x", b"text")];
    let options = ExtractOptions {
        includes_mac_metadata: true,
        ..ExtractOptions::default()
    };
    for (is_quarantined, expected) in [(true, &["d/._x"][..]), (false, &[])] {
        let folder = folder();
        let archive = archive_of(folder.path(), is_quarantined, &records);
        let out = volume.path().join(is_quarantined.to_string());
        let result = archive
            .extract(&Selection::All, &out, &options, &Control::default())
            .unwrap();
        assert_eq!(result.refused, refused(expected));
        assert_eq!(visible(&out), ["d/", "d/x=text"]);
    }
}

#[test]
fn hfs_keeps_an_ordinary_file_next_to_the_attributes() {
    let volume = Volume::with("HFS+");
    let folder = folder();
    let records = [file("d/._x", NOTES), file("d/x", b"text")];
    let archive = archive_of(folder.path(), true, &records);
    let out = volume.path();
    let result = extract(&archive, &out).unwrap();
    assert!(result.refused.is_empty(), "{:?}", result.refused);
    assert_eq!(tree(&out), ["d/", "d/._x=notes", "d/x=text"]);
    check_quarantine(&out, "d/x");
    check_quarantine(&out, "d/._x");
}
