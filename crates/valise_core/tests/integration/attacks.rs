//! Extracts malicious archives, and checks that nothing outside changes.

use std::{
    fs,
    io::{Read as _, Write as _},
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
};

use tempfile::TempDir;
use valise_core::{Control, Error, ExtractOptions, Extraction, Refusal, Selection};
use zip::{AesMode, CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::common::{
    TarRecord, directory, extract, file, folder, hard_link, link, open, replace, tar, tree, write,
    zip,
};

/// The password of the encrypted archives. The other archives do not use it.
const PASSWORD: &str = "password";

/// A folder with a secret file next to the destination.
struct Scene {
    folder: TempDir,
}

impl Scene {
    fn new() -> Self {
        let scene = Self { folder: folder() };
        write(&scene.folder.path().join("secret"), "secret");
        fs::create_dir(scene.destination()).unwrap();
        scene
    }

    fn destination(&self) -> PathBuf {
        self.folder.path().join("out")
    }

    fn archive(&self) -> PathBuf {
        self.folder.path().join("archive")
    }

    /// Extracts an archive. Returns the new items, and the refused items.
    fn extract(&self, archive: Vec<u8>) -> (Vec<String>, Vec<(String, Refusal)>) {
        let result = self.try_extract(archive);
        let refused = match result {
            Ok(result) => result
                .refused
                .into_iter()
                .map(|item| (item.path, item.reason))
                .collect(),
            Err(Error::NothingToExtract) => Vec::new(),
            Err(error) => panic!("{error}"),
        };
        (tree(&self.destination()), refused)
    }

    fn try_extract(&self, archive: Vec<u8>) -> Result<Extraction, Error> {
        write(&self.archive(), archive);
        let options = ExtractOptions {
            password: Some(PASSWORD.to_owned()),
            ..ExtractOptions::default()
        };
        let result = open(&self.archive()).extract(
            &Selection::All,
            &self.destination(),
            &options,
            &Control::default(),
        );
        fs::remove_file(self.archive()).unwrap();
        let mut outside = tree(self.folder.path());
        outside.retain(|item| !item.starts_with("out/"));
        assert_eq!(outside, ["secret=secret"], "nothing outside changes");
        result
    }
}

fn refused(items: &[(&str, Refusal)]) -> Vec<(String, Refusal)> {
    let items = items.iter();
    items
        .map(|(path, why)| ((*path).to_owned(), *why))
        .collect()
}

#[test]
fn refuses_paths_that_lead_outside() {
    let scene = Scene::new();
    let absolute = scene.folder.path().join("new").display().to_string();
    let names = [
        "../secret",
        "a/../../secret",
        "a/..",
        "..",
        absolute.as_str(),
        "//secret",
    ];
    let reasons = [
        Refusal::ParentFolder,
        Refusal::ParentFolder,
        Refusal::ParentFolder,
        Refusal::ParentFolder,
        Refusal::AbsolutePath,
        Refusal::AbsolutePath,
    ];
    let mut records: Vec<TarRecord<'_>> = names.iter().map(|name| file(name, b"evil")).collect();
    records.push(file("good", b"good"));
    let expected: Vec<_> = names.into_iter().zip(reasons).collect();
    let (items, actual) = scene.extract(tar(&records));
    assert_eq!(items, ["good=good"]);
    assert_eq!(actual, refused(&expected));

    // The crate `zip` changes such names, so the test writes them later.
    let scene = Scene::new();
    let mut archive = zip(&[("xx/secret", b"evil"), ("good", b"good")]);
    replace(&mut archive, b"xx/secret", b"../secret");
    let (items, actual) = scene.extract(archive);
    assert_eq!(items, ["good=good"]);
    assert_eq!(actual, refused(&[("../secret", Refusal::ParentFolder)]));
}

#[test]
fn refuses_paths_of_windows() {
    let scene = Scene::new();
    let mut archive = zip(&[
        ("xx1secret", b"evil"),
        ("C:/secret", b"evil"),
        ("a2b", b"good"),
    ]);
    replace(&mut archive, b"xx1secret", b"..\\secret");
    replace(&mut archive, b"a2b", b"a\\b");
    // The byte before the version tells the system. MS-DOS has the number 0.
    replace(&mut archive, b"PK\x01\x02\x0a\x03", b"PK\x01\x02\x0a\x00");
    let (items, actual) = scene.extract(archive);
    assert_eq!(items, ["a/", "a/b=good"]);
    let expected = [
        ("../secret", Refusal::ParentFolder),
        ("C:/secret", Refusal::AbsolutePath),
    ];
    assert_eq!(actual, refused(&expected));
}

#[test]
fn refuses_links_that_lead_outside() {
    let scene = Scene::new();
    let absolute = scene.folder.path().join("secret").display().to_string();
    let (items, actual) = scene.extract(tar(&[
        directory("d/"),
        file("d/file", b"good"),
        link("d/good", "file"),
        link("d/up", "../d/file"),
        link("d/parent", "../../secret"),
        link("d/absolute", &absolute),
        link("d/detour", "../../out/d/file"),
        // The first link is harmless alone. The second one leaves through it.
        link("d/here", "."),
        link("d/chain", "here/../../../secret"),
        // The links have no end.
        link("d/loop1", "loop2"),
        link("d/loop2", "loop1"),
    ]));
    assert_eq!(
        items,
        [
            "d/",
            "d/file=good",
            "d/good->file",
            "d/here->.",
            "d/up->../d/file"
        ]
    );
    let names: Vec<&str> = actual.iter().map(|(path, _)| path.as_str()).collect();
    let expected = [
        "d/parent",
        "d/absolute",
        "d/detour",
        "d/chain",
        "d/loop1",
        "d/loop2",
    ];
    assert_eq!(names, expected);
    assert!(actual.iter().all(|(_, why)| *why == Refusal::LinkOutside));
}

#[test]
fn a_link_cannot_lead_to_the_items_next_to_it() {
    let scene = Scene::new();
    write(&scene.destination().join("existing"), "private");
    write(
        &scene.archive(),
        tar(&[link("link", "existing"), file("a", b"")]),
    );
    let archive = open(&scene.archive());
    // Without a new folder, the target would be the file of the user.
    let selection = Selection::Items(archive.roots().to_vec());
    let options = ExtractOptions::default();
    let result = archive
        .extract(
            &selection,
            &scene.destination(),
            &options,
            &Control::default(),
        )
        .unwrap();
    assert_eq!(tree(&scene.destination()), ["a=", "existing=private"]);
    assert_eq!(result.refused[0].reason, Refusal::LinkOutside);
}

#[test]
fn never_writes_through_a_link() {
    let scene = Scene::new();
    let (items, actual) = scene.extract(tar(&[
        directory("d/"),
        link("d/link", "../.."),
        file("d/link/secret", b"evil"),
        link("d/file", "../../secret"),
        // The second record would write into the target of the first one.
        file("d/file", b"new"),
    ]));
    assert_eq!(items, ["d/", "d/file=new"]);
    let expected = [
        ("d/link/secret", Refusal::NotInFolder),
        ("d/link", Refusal::LinkOutside),
    ];
    let mut actual = actual;
    actual.sort_by_key(|(path, _)| std::cmp::Reverse(path.clone()));
    assert_eq!(actual, refused(&expected));
}

#[test]
fn equal_names_on_the_disk_do_not_collide() {
    // The disk ignores the case, and the form of the Unicode characters. The
    // archive has different names.
    let scene = Scene::new();
    let (items, _) = scene.extract(tar(&[
        directory("d/"),
        directory("d/target/"),
        link("d/Link", "target"),
        file("d/link/file", b"1"),
        link("d/File", "target/x"),
        file("d/file", b"2"),
        file("d/FILE", b"3"),
    ]));
    assert_eq!(
        items,
        [
            "d/",
            "d/FILE 2=3",
            "d/File 3->target/x",
            "d/Link 2->target",
            "d/file=2",
            "d/link/",
            "d/link/file=1",
            "d/target/",
        ]
    );
}

#[test]
fn refuses_links_through_the_case_of_a_name() {
    let scene = Scene::new();
    let (items, actual) = scene.extract(tar(&[
        directory("d/"),
        directory("d/sub/"),
        directory("d/sub/sub/"),
        link("d/Here", "."),
        // The names differ, so only the disk shows that "here" is a link. The path
        // leads to the folder above "d".
        link("d/evil", "sub/sub/../../here/../../secret"),
    ]));
    assert!(!items.iter().any(|item| item.starts_with("d/evil")));
    assert_eq!(actual, refused(&[("d/evil", Refusal::LinkOutside)]));
}

#[test]
fn hard_links_need_a_target_in_the_archive() {
    let scene = Scene::new();
    let absolute = scene.folder.path().join("secret").display().to_string();
    let (items, actual) = scene.extract(tar(&[
        directory("d/"),
        file("d/file", b"good"),
        link("d/link", "../../secret"),
        hard_link("d/good", "d/file"),
        hard_link("d/parent", "../secret"),
        hard_link("d/absolute", &absolute),
        hard_link("d/through", "d/link"),
        hard_link("d/missing", "secret"),
        // A second record would write into the target of the link.
        TarRecord {
            data: b"evil",
            ..hard_link("d/data", "secret")
        },
    ]));
    assert_eq!(items, ["d/", "d/file=good", "d/good=good"]);
    assert_eq!(actual.len(), 6, "{actual:?}");
}

#[test]
fn removes_special_permissions_and_devices() {
    let scene = Scene::new();
    let mode = |name, mode| TarRecord {
        mode,
        ..file(name, b"")
    };
    let device = |name, kind| TarRecord {
        kind,
        ..file(name, b"")
    };
    let (_, actual) = scene.extract(tar(&[
        TarRecord {
            mode: 0o7777,
            ..directory("d/")
        },
        mode("d/setuid", 0o4755),
        mode("d/all", 0o7777),
        mode("d/none", 0),
        mode("d/program", 0o711),
        device("d/character", b'3'),
        device("d/block", b'4'),
        device("d/pipe", b'6'),
    ]));
    let mode = |path: &str| {
        let metadata = fs::metadata(scene.destination().join(path)).unwrap();
        metadata.permissions().mode() & 0o7777
    };
    assert_eq!(mode("d"), 0o755);
    assert_eq!(mode("d/setuid"), 0o755);
    assert_eq!(mode("d/all"), 0o755);
    assert_eq!(mode("d/none"), 0o644);
    assert_eq!(mode("d/program"), 0o711);
    let expected = [
        ("d/character", Refusal::Special),
        ("d/block", Refusal::Special),
        ("d/pipe", Refusal::Special),
    ];
    assert_eq!(actual, refused(&expected));
}

#[test]
fn refuses_names_that_the_disk_cannot_store() {
    let scene = Scene::new();
    let long = "あ".repeat(256);
    let longest = "あ".repeat(255);
    let (items, actual) = scene.extract(zip(&[
        (&format!("d/{long}"), b""),
        (&format!("d/{longest}"), b""),
        ("d/..namedfork/rsrc", b"evil"),
    ]));
    assert_eq!(items, ["d/".to_owned(), format!("d/{longest}=")]);
    let reasons: Vec<Refusal> = actual.iter().map(|(_, reason)| *reason).collect();
    assert_eq!(reasons, [Refusal::TooLong, Refusal::InvalidName]);
}

#[test]
fn refuses_links_with_a_long_target() {
    // The target leads to the item "a".
    let target = |length: usize| format!("{}a", "./".repeat(length / 2));
    let targets = [target(1022), target(1024), target(30_000)];
    let links = ["d/longest", "d/long", "d/very long"];
    // The field in the header of tar is too short, so GNU tar adds a record.
    let mut records = vec![file("d/a", b"a")];
    for (name, target) in links.iter().zip(&targets) {
        records.push(TarRecord {
            kind: b'K',
            ..file("././@LongLink", target.as_bytes())
        });
        records.push(link(name, "short"));
    }
    let with_zip = |password: Option<&str>| {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut options = SimpleFileOptions::default();
        if let Some(password) = password {
            options = options.with_aes_encryption(AesMode::Aes256, password);
        }
        writer.start_file("d/a", options).unwrap();
        writer.write_all(b"a").unwrap();
        for (name, target) in links.iter().zip(&targets) {
            writer.add_symlink(*name, target.as_str(), options).unwrap();
        }
        writer.finish().unwrap().into_inner()
    };
    for archive in [tar(&records), with_zip(None), with_zip(Some(PASSWORD))] {
        let scene = Scene::new();
        let (items, actual) = scene.extract(archive);
        let longest = format!("d/longest->{}", targets[0]);
        assert_eq!(items, ["d/", "d/a=a", longest.as_str()]);
        let expected = [
            ("d/long", Refusal::TooLong),
            ("d/very long", Refusal::TooLong),
        ];
        assert_eq!(actual, refused(&expected));
    }
}

#[test]
fn long_names_need_little_memory() {
    let long = "a".repeat(900_000);
    let mut records = vec![file("d/good", b"good")];
    for kind in *b"LK" {
        records.push(TarRecord {
            kind,
            ..file("././@LongLink", long.as_bytes())
        });
        records.push(link("d/link", "good"));
    }
    let scene = Scene::new();
    write(&scene.archive(), tar(&records));
    let archive = open(&scene.archive());
    let texts = archive
        .entries()
        .iter()
        .flat_map(|entry| [Some(&entry.name), entry.link_target.as_ref()])
        .flatten();
    assert!(texts.map(String::len).sum::<usize>() < 20_000);

    let (items, actual) = scene.extract(tar(&records));
    assert_eq!(items, ["d/", "d/good=good"]);
    let reasons: Vec<Refusal> = actual.iter().map(|(_, reason)| *reason).collect();
    assert_eq!(reasons, [Refusal::TooLong, Refusal::TooLong]);
}

/// Creates a ZIP archive with `count` files that contain 100 MB of zeros.
fn bomb(count: usize) -> Vec<u8> {
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Zstd);
    let zeros = vec![0; 1 << 20];
    writer.start_file("0", options).unwrap();
    for _ in 0..100 {
        writer.write_all(&zeros).unwrap();
    }
    for index in 1..count {
        writer
            .deep_copy_file("0", &index.to_string())
            .expect("a copy");
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn stops_at_a_decompression_bomb() {
    let scene = Scene::new();
    let result = scene.try_extract(bomb(11));
    assert!(matches!(result, Err(Error::SuspiciousSize)));
    assert!(tree(&scene.destination()).is_empty());
}

#[test]
fn stops_at_a_bomb_without_a_size() {
    let scene = Scene::new();
    let path = scene.folder.path().join("zeros.zst");
    // A stream without a known end does not contain the size.
    let zeros = std::io::repeat(0).take(1_100_000_000);
    zstd::stream::copy_encode(zeros, fs::File::create(&path).unwrap(), 1).unwrap();
    let result = extract(&open(&path), &scene.destination());
    assert!(matches!(result, Err(Error::SuspiciousSize)), "{result:?}");
    assert!(tree(&scene.destination()).is_empty());
}

#[test]
fn a_wrong_size_does_not_hide_a_bomb() {
    // The list announces 1 byte, but the data has 100 MB.
    let scene = Scene::new();
    let mut archive = bomb(1);
    let size = (100_u32 << 20).to_le_bytes();
    let size = [size, [1, 0, 0, 0]].concat();
    replace(&mut archive, &size, &[1, 0, 0, 0, 1, 0, 0, 0]);
    let result = scene.try_extract(archive);
    assert!(
        !matches!(result, Ok(Extraction { bytes, .. }) if bytes > 1),
        "{result:?}"
    );
}
