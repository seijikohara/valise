//! Extracts into volumes that support less than APFS.

use std::{
    fs,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use tempfile::TempDir;
use valise_core::{
    Archive, ConflictPolicy, Control, Error, ExtractOptions, Selection, available_space, recover,
};

use crate::common::{
    MODIFIED, directory, extract, file, folder, hard_link, no_trash, noise, not_replaced, open,
    run, tar, trash, tree, write,
};
use crate::recovery::end_extraction_early;

const QUARANTINE: &str = "0083;65000000;Browser;12345678-1234-1234-1234-123456789012";

/// A disk image with the file system exFAT, such as on an USB flash drive.
struct Volume {
    folder: TempDir,
}

impl Volume {
    /// Creates and attaches an image with 40 MB.
    fn new() -> Self {
        let folder = folder();
        fs::create_dir(folder.path().join("volume")).unwrap();
        let options = ["create", "-quiet", "-size", "40m", "-fs", "ExFAT"];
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
