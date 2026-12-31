//! Extracts normal archives.

use std::{
    fs,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::Path,
};

use valise_core::{
    Archive, ConflictPolicy, Control, Error, ExistingItem, ExtractOptions, NameEncoding,
    OpenOptions, Selection, Trash, TrashError,
};

use crate::common::{
    CpioRecord, MODIFIED, TarRecord, directory, extract, file, find, fixture, folder, hard_link,
    link, newc, no_trash, noise, not_replaced, open, read, rpm, run, tar, trash, tree, write, zip,
};

const QUARANTINE: &str = "0083;65000000;Browser;12345678-1234-1234-1234-123456789012";

fn extract_with(
    archive: &Archive,
    destination: &Path,
    options: &ExtractOptions,
) -> Result<valise_core::Extraction, Error> {
    archive.extract(&Selection::All, destination, options, &Control::default())
}

#[test]
fn creates_a_folder_only_for_more_than_one_item() {
    let folder = folder();
    let destination = folder.path().join("new/out");
    let path = folder.path().join("report.tar.gz");
    write(&path, tar(&[directory("d/"), file("d/a", b"1")]));
    let result = extract(&open(&path), &destination).unwrap();
    assert_eq!(tree(&destination), ["d/", "d/a=1"]);
    assert_eq!(result.items, [destination.join("d")]);
    assert_eq!((result.files, result.bytes), (1, 1));

    write(&path, tar(&[file("a", b"1"), file("b/c", b"23")]));
    let result = extract(&open(&path), &destination).unwrap();
    assert_eq!(
        tree(&destination),
        [
            "d/",
            "d/a=1",
            "report/",
            "report/a=1",
            "report/b/",
            "report/b/c=23"
        ]
    );
    assert_eq!(result.items, [destination.join("report")]);
    assert_eq!((result.files, result.bytes), (2, 3));
}

#[test]
fn restores_times_permissions_and_links() {
    let folder = folder();
    let path = folder.path().join("a.tar");
    let program = TarRecord {
        mode: 0o755,
        ..file("d/program", b"#!/bin/sh")
    };
    let locked = TarRecord {
        mode: 0o555,
        ..directory("d/locked/")
    };
    write(
        &path,
        tar(&[
            directory("d/"),
            program,
            locked,
            file("d/locked/a", b"1"),
            link("d/link", "locked/a"),
            hard_link("d/hard", "d/program"),
        ]),
    );
    let out = folder.path().join("out");
    let result = extract(&open(&path), &out).unwrap();
    assert!(result.refused.is_empty());
    let metadata = |path: &str| fs::symlink_metadata(out.join(path)).unwrap();
    for path in ["d", "d/program", "d/locked", "d/locked/a"] {
        assert_eq!(metadata(path).mtime(), i64::from(MODIFIED), "{path}");
    }
    assert_eq!(metadata("d/program").permissions().mode() & 0o777, 0o755);
    assert_eq!(metadata("d/locked/a").permissions().mode() & 0o777, 0o644);
    // The user can always change an own folder.
    assert_eq!(metadata("d/locked").permissions().mode() & 0o777, 0o755);
    assert_eq!(metadata("d/program").ino(), metadata("d/hard").ino());
    assert_eq!(fs::read(out.join("d/link")).unwrap(), b"1");
}

#[test]
fn a_hard_link_can_contain_the_data() {
    // newc stores the data only in the last link.
    let record = |name, data| CpioRecord {
        name,
        inode: 7,
        links: 3,
        data,
    };
    let payload = newc(&[
        record("d/one", b""),
        record("d/two", b""),
        CpioRecord {
            name: "d/other",
            inode: 8,
            links: 1,
            data: b"other",
        },
        record("d/three", b"the content"),
    ]);
    for (name, archive) in [("a.cpio", payload.clone()), ("a.rpm", rpm(&payload))] {
        let folder = folder();
        let path = folder.path().join(name);
        write(&path, archive);
        let archive = open(&path);
        let entry = |path| archive.entry(find(&archive, path));
        for path in ["d/one", "d/two", "d/three"] {
            assert_eq!(entry(path).size, Some(11), "{name}: {path}");
            assert_eq!(read(&archive, path), b"the content", "{name}: {path}");
        }
        assert_eq!(archive.verify(None, &Control::default()).unwrap().intact, 2);

        let out = folder.path().join("out");
        let result = extract(&archive, &out).unwrap();
        assert_eq!((result.files, result.bytes), (4, 16), "{name}");
        assert!(result.refused.is_empty(), "{name}");
        let expected = [
            "d/",
            "d/one=the content",
            "d/other=other",
            "d/three=the content",
            "d/two=the content",
        ];
        assert_eq!(tree(&out), expected, "{name}");
        let metadata = |path: &str| fs::metadata(out.join(path)).unwrap();
        for path in ["d/one", "d/two", "d/three"] {
            assert_eq!(metadata(path).ino(), metadata("d/one").ino(), "{name}");
            assert_eq!(metadata(path).mtime(), i64::from(MODIFIED), "{name}");
            assert_eq!(metadata(path).permissions().mode() & 0o777, 0o640);
        }

        // Each link has the data without the others.
        for path in ["d/one", "d/three"] {
            let out = tempfile::tempdir_in(folder.path()).unwrap();
            let selection = Selection::Items(vec![find(&archive, path)]);
            let options = ExtractOptions::default();
            archive
                .extract(&selection, out.path(), &options, &Control::default())
                .unwrap();
            let expected = format!("{}=the content", &path[2..]);
            assert_eq!(tree(out.path()), [expected], "{name}");
        }
    }
}

#[test]
fn a_hard_link_to_itself_keeps_the_file() {
    let folder = folder();
    let path = folder.path().join("a.tar");
    // GNU tar writes this record if the user names a file twice.
    let records = [
        file("d/a", b"hello"),
        hard_link("d/a", "d/a"),
        hard_link("d/b", "d/a"),
        hard_link("d/b", "./d/b"),
    ];
    write(&path, tar(&records));
    let out = folder.path().join("out");
    let result = extract(&open(&path), &out).unwrap();
    assert!(result.refused.is_empty(), "{:?}", result.refused);
    assert_eq!(tree(&out), ["d/", "d/a=hello", "d/b=hello"]);
    // cpio stores the data of the file in the second record.
    let record = |data| CpioRecord {
        name: "d/a",
        inode: 7,
        links: 2,
        data,
    };
    write(&path, newc(&[record(b""), record(b"hello")]));
    let out = folder.path().join("cpio");
    let result = extract(&open(&path), &out).unwrap();
    assert!(result.refused.is_empty(), "{:?}", result.refused);
    assert_eq!(tree(&out), ["d/", "d/a=hello"]);
}

#[test]
fn different_names_can_look_equal_after_the_decoding() {
    let raw = |name, data| TarRecord {
        name,
        ..file("", data)
    };
    let folder = folder();
    let path = folder.path().join("a.tar");
    let records = [
        raw(b"d/\x81?.txt", b"first"),
        raw(b"d/\x82?.txt", b"second"),
        raw(b"d/\x83?.txt", b"third"),
        file("d/normal", b"old"),
        TarRecord {
            target: b"d/\x82?.txt",
            ..hard_link("d/link", "")
        },
        // These records are new versions of existing ones.
        raw(b"./d//\x83?.txt", b"new third"),
        file("d/normal", b"new"),
        // The disk ignores the case.
        file("d/NORMAL", b"upper case"),
    ];
    write(&path, tar(&records));
    // The user can select the wrong encoding.
    let archive = open(&path).with_encoding(NameEncoding::Utf8).unwrap();
    let out = folder.path().join("out");
    let result = extract(&archive, &out).unwrap();
    assert!(result.refused.is_empty());
    let expected = [
        "d/",
        "d/NORMAL 2=upper case",
        "d/link=second",
        "d/normal=new",
        "d/\u{fffd}? 2.txt=second",
        "d/\u{fffd}? 3.txt=new third",
        "d/\u{fffd}?.txt=first",
    ];
    assert_eq!(tree(&out), expected);
    let new = |name: &str| out.join("d").join(name);
    let renamed = ["NORMAL 2", "\u{fffd}? 2.txt", "\u{fffd}? 3.txt"].map(new);
    assert_eq!(result.renamed, renamed);
}

#[test]
fn names_in_two_unicode_forms_are_different_items() {
    let (nfc, nfd) = ("d/が.txt", "d/か\u{3099}.txt");
    let archives = [
        ("a.zip", zip(&[(nfc, b"1"), (nfd, b"2")])),
        ("a.tar", tar(&[file(nfc, b"1"), file(nfd, b"2")])),
    ];
    for (name, archive) in archives {
        let folder = folder();
        let path = folder.path().join(name);
        write(&path, archive);
        let out = folder.path().join("out");
        let result = extract(&open(&path), &out).unwrap();
        assert_eq!(tree(&out), ["d/", "d/が 2.txt=2", "d/が.txt=1"], "{name}");
        assert_eq!(result.renamed, [out.join("d/が 2.txt")], "{name}");
    }
}

#[test]
fn copies_the_quarantine_attribute() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("a", b"1"), ("d/b", b"2")]));
    let set = ["-w", "com.apple.quarantine", QUARANTINE, "a.zip"];
    run(folder.path(), "xattr", &set);
    extract(&open(&path), folder.path()).unwrap();
    for path in ["a", "a/a", "a/d", "a/d/b"] {
        let value = run(
            folder.path(),
            "xattr",
            &["-p", "com.apple.quarantine", path],
        );
        // macOS can change the flags at the start.
        let (_, value) = value.trim_end().split_once(';').unwrap();
        assert_eq!(value, QUARANTINE.split_once(';').unwrap().1, "{path}");
    }
}

#[test]
fn a_conflict_has_three_solutions() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(&path, tar(&[directory("d/"), file("d/a", b"new")]));
    let archive = open(&path);
    let out = folder.path().join("out");
    let reset = || {
        if out.exists() {
            fs::rename(
                &out,
                tempfile::tempdir_in(folder.path())
                    .unwrap()
                    .keep()
                    .join("old"),
            )
            .unwrap();
        }
        write(&out.join("d/old"), "old");
    };
    let (trash, trash_content) = trash(folder.path());
    let options = |conflict| ExtractOptions {
        conflict,
        trash: Some(trash.clone()),
        ..ExtractOptions::default()
    };
    reset();
    let conflicts = archive.conflicts(&Selection::All, &out, &ExtractOptions::default());
    assert_eq!(conflicts, [out.join("d")]);

    for name in ["d 2", "d 3"] {
        let result = extract(&archive, &out).unwrap();
        assert_eq!(result.items, [out.join(name)]);
    }
    let expected = ["d 2/", "d 2/a=new", "d 3/", "d 3/a=new", "d/", "d/old=old"];
    assert_eq!(tree(&out), expected);

    reset();
    let result = extract_with(&archive, &out, &options(ConflictPolicy::Skip)).unwrap();
    assert_eq!(
        (result.items, result.skipped),
        (vec![], vec![out.join("d")])
    );
    assert_eq!(tree(&out), ["d/", "d/old=old"]);

    let result = extract_with(&archive, &out, &options(ConflictPolicy::Replace)).unwrap();
    assert_eq!(result.items, [out.join("d")]);
    assert_eq!(tree(&out), ["d/", "d/a=new"]);
    assert_eq!(trash_content(), ["d/", "d/old=old"]);
}

#[test]
fn all_replaced_items_move_to_the_trash_at_once() {
    let folder = folder();
    let path = folder.path().join("a.tar");
    write(
        &path,
        tar(&[file("a", b"1"), file("b", b"2"), file("c", b"3")]),
    );
    let archive = open(&path);
    let selection = Selection::Items(archive.roots().to_vec());
    let out = folder.path().join("out");
    write(&out.join("a"), "old a");
    write(&out.join("b"), "old b");
    let before = tree(&out);
    let replace = |trash| {
        let options = ExtractOptions {
            conflict: ConflictPolicy::Replace,
            trash,
            ..ExtractOptions::default()
        };
        archive.extract(&selection, &out, &options, &Control::default())
    };
    // Without a trash, the items stay as they are.
    for (trash, explanation) in [
        (None, "no trash"),
        (Some(no_trash()), "The volume has no trash"),
    ] {
        let error = replace(trash).unwrap_err();
        assert!(
            matches!(&error, Error::NotReplaced { items, reason }
                if items.iter().map(ExistingItem::path).eq([out.join("a"), out.join("b")])
                    && reason.contains(explanation)),
            "{error}"
        );
        assert!(
            error.to_string().contains("keep the existing item"),
            "{error}"
        );
        assert_eq!(tree(&out), before);
    }
    let (trash, trash_content) = trash(folder.path());
    replace(Some(trash)).unwrap();
    assert_eq!(tree(&out), ["a=1", "b=2", "c=3"]);
    let expected = [
        "Replaced items/",
        "Replaced items/a=old a",
        "Replaced items/b=old b",
    ];
    assert_eq!(trash_content(), expected);
}

#[test]
fn deletes_replaced_items_only_with_a_permission() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(&path, tar(&[file("a", b"1"), file("b", b"2")]));
    let archive = open(&path);
    let selection = Selection::Items(archive.roots().to_vec());
    let out = folder.path().join("out");
    write(&out.join("a"), "old a");
    write(&out.join("b/c"), "old c");
    let before = tree(&out);
    let replace = |trash, may_delete: &[ExistingItem]| {
        let options = ExtractOptions {
            conflict: ConflictPolicy::Replace,
            trash: Some(trash),
            may_delete: may_delete.to_vec(),
            ..ExtractOptions::default()
        };
        archive.extract(&selection, &out, &options, &Control::default())
    };
    let items = not_replaced(replace(no_trash(), &[]).unwrap_err());
    // The permission does not include the folder.
    let error = replace(no_trash(), &items[..1]).unwrap_err();
    assert_eq!(not_replaced(error), items);
    assert_eq!(tree(&out), before);

    // The permission concerns the content that the user knows.
    write(&out.join("b/d"), "new d");
    let error = replace(no_trash(), &items).unwrap_err();
    let items = not_replaced(error);
    assert_eq!(tree(&out).len(), before.len() + 1);

    // A working trash still receives the items.
    let (trash, trash_content) = trash(folder.path());
    replace(trash, &items).unwrap();
    assert_eq!(trash_content().len(), 5);

    let items = not_replaced(replace(no_trash(), &[]).unwrap_err());
    replace(no_trash(), &items).unwrap();
    assert_eq!(tree(&out), ["a=1", "b=2"]);
}

#[test]
fn a_new_item_with_a_number_replaces_nothing() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(&path, tar(&[file("x/a.txt", b"1"), file("y/a.txt", b"2")]));
    let archive = open(&path);
    let items = ["x/a.txt", "y/a.txt"].map(|path| find(&archive, path));
    let selection = Selection::Items(items.to_vec());
    let out = folder.path().join("out");
    write(&out.join("a.txt"), "old");
    write(&out.join("a 2.txt"), "other");
    let (trash, trash_content) = trash(folder.path());
    let options = ExtractOptions {
        conflict: ConflictPolicy::Replace,
        trash: Some(trash),
        ..ExtractOptions::default()
    };
    // The app asks only about this item.
    let conflicts = archive.conflicts(&selection, &out, &options);
    assert_eq!(conflicts, [out.join("a.txt")]);
    let result = archive.extract(&selection, &out, &options, &Control::default());
    let mut renamed = result.unwrap().renamed;
    renamed.sort_unstable();
    assert_eq!(renamed, [out.join("a 2 2.txt")]);
    assert_eq!(tree(&out), ["a 2 2.txt=2", "a 2.txt=other", "a.txt=1"]);
    assert_eq!(trash_content(), ["a.txt=old"]);
}

#[test]
fn a_replaced_item_keeps_the_case_of_its_name() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(&path, tar(&[directory("D/"), file("D/a", b"new")]));
    let archive = open(&path);
    let out = folder.path().join("out");
    write(&out.join("d/old"), "old");
    let replace = |trash| {
        let options = ExtractOptions {
            conflict: ConflictPolicy::Replace,
            trash: Some(trash),
            ..ExtractOptions::default()
        };
        extract_with(&archive, &out, &options)
    };
    let full = Trash::new(|_| Err(TrashError::Failed("The trash is full.".to_owned())));
    let error = replace(full).unwrap_err();
    assert!(matches!(error, Error::TrashFailed { .. }), "{error}");
    assert_eq!(tree(&out), ["d/", "d/old=old"]);

    let (trash, trash_content) = trash(folder.path());
    replace(trash).unwrap();
    assert_eq!(tree(&out), ["D/", "D/a=new"]);
    assert_eq!(trash_content(), ["d/", "d/old=old"]);
}

#[test]
fn an_extraction_never_replaces_its_archive() {
    let folder = folder();
    let (trash, trash_content) = trash(folder.path());
    let options = ExtractOptions {
        conflict: ConflictPolicy::Replace,
        trash: Some(trash),
        ..ExtractOptions::default()
    };
    // The disk ignores the case of the names.
    let archive = tar(&[file("Self.tar", b"new")]);
    let path = folder.path().join("self.tar");
    write(&path, &archive);
    let error = extract_with(&open(&path), folder.path(), &options).unwrap_err();
    assert!(
        matches!(&error, Error::ReplacesArchive(path) if *path == folder.path().join("Self.tar"))
    );
    assert!(error.to_string().contains("“Keep both”"), "{error}");
    assert!(fs::read(&path).unwrap() == archive);

    // The new folder would replace the folder with the archive.
    let archive = tar(&[directory("d/"), file("d/a", b"new")]);
    let path = folder.path().join("d/inner/a.tar");
    write(&path, &archive);
    std::os::unix::fs::symlink("d/inner", folder.path().join("link")).unwrap();
    for path in [path.clone(), folder.path().join("link/a.tar")] {
        let error = extract_with(&open(&path), folder.path(), &options).unwrap_err();
        assert!(matches!(error, Error::ReplacesArchive(path) if path == folder.path().join("d")));
    }
    assert!(fs::read(&path).unwrap() == archive);
    assert!(trash_content().is_empty());

    let result = extract(&open(&path), folder.path()).unwrap();
    assert_eq!(result.items, [folder.path().join("d 2")]);
}

#[test]
fn a_conflict_can_concern_some_of_the_items() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(&path, tar(&[file("d/a.txt", b"1"), file("d/b.txt", b"2")]));
    let archive = open(&path);
    let items = ["d/a.txt", "d/b.txt"].map(|path| find(&archive, path));
    let selection = Selection::Items(items.to_vec());
    let out = folder.path().join("out");
    write(&out.join("a.txt"), "old");
    let extract = |conflict| {
        let options = ExtractOptions {
            conflict,
            ..ExtractOptions::default()
        };
        archive
            .extract(&selection, &out, &options, &Control::default())
            .unwrap()
    };
    let result = extract(ConflictPolicy::Skip);
    assert_eq!(result.items, [out.join("b.txt")]);
    assert_eq!(result.skipped, [out.join("a.txt")]);
    assert_eq!(tree(&out), ["a.txt=old", "b.txt=2"]);
    extract(ConflictPolicy::KeepBoth);
    assert_eq!(
        tree(&out),
        ["a 2.txt=1", "a.txt=old", "b 2.txt=2", "b.txt=2"]
    );
}

#[test]
fn extracts_selected_items() {
    let folder = folder();
    let path = folder.path().join("archive.tar");
    write(
        &path,
        tar(&[
            file("a/b/c", b"1"),
            file("a/b/d", b"2"),
            hard_link("a/hard", "a/b/c"),
            file("x/b/e", b"3"),
        ]),
    );
    let archive = open(&path);
    let extract = |paths: &[&str]| {
        let out = tempfile::tempdir_in(folder.path()).unwrap();
        let ids = paths.iter().map(|path| find(&archive, path)).collect();
        let options = ExtractOptions::default();
        archive
            .extract(
                &Selection::Items(ids),
                out.path(),
                &options,
                &Control::default(),
            )
            .unwrap();
        tree(out.path())
    };
    assert_eq!(extract(&["a/b/c"]), ["c=1"]);
    // The folder already contains the file.
    assert_eq!(extract(&["a/b/c", "a/b"]), ["b/", "b/c=1", "b/d=2"]);
    // The target of the link is not selected.
    assert_eq!(extract(&["a/hard"]), ["hard=1"]);
    // Both items have the same name.
    let expected = ["b 2/", "b 2/e=3", "b/", "b/c=1", "b/d=2"];
    assert_eq!(extract(&["a/b", "x/b"]), expected);
    let options = ExtractOptions::default();
    let none = Selection::Items(Vec::new());
    let result = archive.extract(&none, folder.path(), &options, &Control::default());
    assert!(matches!(result, Err(Error::NothingToExtract)));
}

#[test]
fn skips_the_files_of_macos() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(
        &path,
        zip(&[
            ("d/a", b"1"),
            ("d/.DS_Store", b"2"),
            ("__MACOSX/d/._a", b"\x00\x05\x16\x07"),
        ]),
    );
    let archive = open(&path);
    let out = folder.path().join("out");
    extract(&archive, &out).unwrap();
    assert_eq!(tree(&out), ["d/", "d/a=1"]);
    let select = |path, options| {
        let out = tempfile::tempdir_in(folder.path()).unwrap();
        let selection = Selection::Items(vec![find(&archive, path)]);
        archive
            .extract(&selection, out.path(), options, &Control::default())
            .unwrap();
        tree(out.path())
    };
    // The folder does not show these files to the user.
    let options = ExtractOptions::default();
    assert_eq!(select("d", &options), ["d/", "d/a=1"]);
    assert_eq!(select("d/.DS_Store", &options), [".DS_Store=2"]);
    let options = ExtractOptions {
        includes_mac_metadata: true,
        ..ExtractOptions::default()
    };
    assert_eq!(select("d", &options), ["d/", "d/.DS_Store=2", "d/a=1"]);
    let out = folder.path().join("all");
    extract_with(&archive, &out, &options).unwrap();
    assert_eq!(tree(&out).len(), 7);
}

#[test]
fn an_error_leaves_no_file() {
    let folder = folder();
    write(&folder.path().join("d/a"), "text");
    write(&folder.path().join("d/b"), noise(100_000));
    run(folder.path(), "zip", &["-qr0", "a.zip", "d"]);
    let path = folder.path().join("a.zip");
    let mut data = fs::read(&path).unwrap();
    let middle = data.len() / 2;
    data[middle] ^= 1;
    write(&path, data);
    let out = folder.path().join("out");
    let error = extract(&open(&path), &out).unwrap_err();
    assert!(
        matches!(&error, Error::Damaged { item: Some(item), .. } if item == "d/b"),
        "{error}"
    );
    assert!(tree(&out).is_empty());

    let archive = open(&fixture("aes256.zip"));
    let with_password = |password: Option<&str>| ExtractOptions {
        password: password.map(str::to_owned),
        ..ExtractOptions::default()
    };
    let result = extract_with(&archive, &out, &with_password(None));
    assert!(matches!(result, Err(Error::PasswordRequired)));
    let result = extract_with(&archive, &out, &with_password(Some("wrong")));
    assert!(matches!(result, Err(Error::WrongPassword)));
    assert!(tree(&out).is_empty());
    extract_with(&archive, &out, &with_password(Some("password"))).unwrap();
    assert_eq!(fs::read(out.join("README")).unwrap().len(), 6818);
}

#[test]
fn a_canceled_extraction_leaves_no_file() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let files: Vec<(String, Vec<u8>)> = (0..50)
        .map(|index| (index.to_string(), noise(300_000)))
        .collect();
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    write(&path, zip(&files));
    let archive = open(&path);
    let out = folder.path().join("out");
    // The first report ends the extraction.
    let slot = std::sync::Arc::new(std::sync::OnceLock::<Control>::new());
    let control = Control::new({
        let slot = std::sync::Arc::clone(&slot);
        move |_| slot.get().expect("the control exists").cancel()
    });
    slot.set(control.clone()).unwrap();
    let options = ExtractOptions::default();
    let result = archive.extract(&Selection::All, &out, &options, &control);
    assert!(matches!(result, Err(Error::Canceled)));
    assert!(tree(&out).is_empty());
}

#[test]
fn extracts_links_of_7z() {
    let folder = folder();
    write(&folder.path().join("d/a"), "text");
    std::os::unix::fs::symlink("a", folder.path().join("d/good")).unwrap();
    std::os::unix::fs::symlink("../../secret", folder.path().join("d/evil")).unwrap();
    run(folder.path(), "bsdtar", &["-caf", "a.7z", "d"]);
    let out = folder.path().join("out");
    let result = extract(&open(&folder.path().join("a.7z")), &out).unwrap();
    assert_eq!(tree(&out), ["d/", "d/a=text", "d/good->a"]);
    assert_eq!(result.refused[0].path, "d/evil");
}

#[test]
fn extracts_encrypted_7z() {
    let folder = folder();
    let options = OpenOptions {
        password: Some("12345678".to_owned()),
        ..OpenOptions::default()
    };
    let path = fixture("encrypted-names.7z");
    let archive = Archive::open(&path, &options, &Control::default()).unwrap();
    let options = ExtractOptions {
        password: options.password,
        ..ExtractOptions::default()
    };
    extract_with(&archive, folder.path(), &options).unwrap();
    assert_eq!(tree(folder.path()).len(), 1);
}

#[test]
fn a_read_only_destination_is_an_error() {
    let folder = folder();
    let path = folder.path().join("a.zip");
    write(&path, zip(&[("a", b"1")]));
    let out = folder.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o555)).unwrap();
    let result = extract(&open(&path), &out);
    assert!(matches!(result, Err(Error::File { path, .. }) if path == out));
}
