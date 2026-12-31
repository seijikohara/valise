//! Creates archives, and reads them with other programs.

use std::{
    fs,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use tempfile::TempDir;
use valise_core::{
    Archive, Control, CreateFormat, CreateOptions, Creation, DEVELOPER_EXCLUSIONS, EntryKind,
    Error, ExtractOptions, Level, NameProblem, OpenOptions, Selection, Trash, TrashError, create,
    survey,
};

use crate::common::{
    MODIFIED, all, extract, folder, no_trash, noise, not_replaced, open, paths, read, read_with,
    run, trash, tree, write,
};

/// "が" as two characters, as some programs for the Mac write it.
const NFD_NAME: &str = "か\u{3099}.txt";

/// Creates the folder "旅行" with all types of items.
fn sample() -> TempDir {
    let folder = folder();
    let root = folder.path().join("旅行");
    write(&root.join(NFD_NAME), "hello");
    write(&root.join("b/large.bin"), noise(200_000));
    write(&root.join("b/empty"), "");
    write(&root.join("tool"), "#!/bin/sh");
    write(&root.join(".DS_Store"), "x");
    fs::create_dir(root.join("empty folder")).unwrap();
    symlink("b/large.bin", root.join("link")).unwrap();
    fs::set_permissions(root.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(MODIFIED.into());
    for path in ["b/large.bin", "tool", "empty folder", ""] {
        let file = fs::File::open(root.join(path)).unwrap();
        file.set_modified(time).unwrap();
    }
    folder
}

const SAMPLE_PATHS: [&str; 8] = [
    "旅行",
    "旅行/b",
    "旅行/b/empty",
    "旅行/b/large.bin",
    "旅行/empty folder",
    "旅行/link",
    "旅行/tool",
    "旅行/が.txt",
];

fn options(format: CreateFormat) -> CreateOptions {
    CreateOptions {
        format,
        ..CreateOptions::default()
    }
}

fn create_with(folder: &Path, name: &str, options: &CreateOptions) -> Result<Creation, Error> {
    let paths = [folder.join("旅行")];
    create(&paths, &folder.join(name), options, &Control::default())
}

/// Compares an extracted folder with the sample.
fn check_extracted(folder: &Path) {
    let root = folder.join("旅行");
    assert_eq!(fs::read(root.join("が.txt")).unwrap(), b"hello");
    assert_eq!(fs::read(root.join("b/large.bin")).unwrap(), noise(200_000));
    assert_eq!(fs::read(root.join("b/empty")).unwrap(), b"");
    assert!(root.join("empty folder").is_dir());
    let target = fs::read_link(root.join("link")).unwrap();
    assert_eq!(target, Path::new("b/large.bin"));
    let tool = fs::metadata(root.join("tool")).unwrap();
    assert_eq!(tool.permissions().mode() & 0o777, 0o755);
    for path in ["tool", "b/large.bin", "empty folder"] {
        let metadata = fs::metadata(root.join(path)).unwrap();
        assert_eq!(metadata.mtime(), i64::from(MODIFIED), "{path}");
    }
    assert!(!root.join(".DS_Store").exists());
}

#[test]
fn all_formats_keep_the_content() {
    let sample = sample();
    for format in CreateFormat::ALL {
        for level in [Level::Fast, Level::Normal, Level::Best] {
            let name = format!("{level:?}.{}", format.extension());
            let options = CreateOptions {
                level,
                ..options(format)
            };
            let result = create_with(sample.path(), &name, &options).unwrap();
            let path = sample.path().join(&name);
            assert_eq!(result.paths, std::slice::from_ref(&path));
            assert_eq!(result.files, 5);
            assert_eq!(result.bytes, 200_000 + 5 + 9 + 11);
            assert_eq!(result.archive_size, path.metadata().unwrap().len());

            let archive = open(&path);
            assert_eq!(paths(&archive), SAMPLE_PATHS, "{name}");
            assert!(!archive.is_encrypted());
            // All programs show the names without a setting.
            assert_eq!(
                archive.encoding().filter(|_| format == CreateFormat::Zip),
                None
            );
            assert!(
                archive
                    .verify(None, &Control::default())
                    .unwrap()
                    .is_intact()
            );
            let out = sample.path().join(format!("out {name}"));
            extract(&archive, &out).unwrap();
            check_extracted(&out);
        }
    }
    let hidden = tree(sample.path());
    assert!(!hidden.iter().any(|item| item.starts_with(".valise")));
}

#[test]
fn other_programs_read_the_archives() {
    let sample = sample();
    let folder = sample.path();
    for format in CreateFormat::ALL {
        let name = format!("a.{}", format.extension());
        create_with(folder, &name, &options(format)).unwrap();
        let out = format!("out {name}");
        fs::create_dir(folder.join(&out)).unwrap();
        // The bsdtar of macOS does not support Zstandard.
        if format == CreateFormat::TarZst {
            let tar = zstd::decode_all(fs::File::open(folder.join(&name)).unwrap()).unwrap();
            write(&folder.join("a.tar"), tar);
            run(folder, "bsdtar", &["-xpf", "a.tar", "-C", &out]);
        } else {
            run(folder, "bsdtar", &["-xpf", &name, "-C", &out]);
        }
        check_extracted(&folder.join(&out));
    }

    fs::create_dir(folder.join("ditto")).unwrap();
    run(folder, "ditto", &["-xk", "a.zip", "ditto"]);
    check_extracted(&folder.join("ditto"));
    run(folder, "unzip", &["-tq", "a.zip"]);
    let script = "import sys, zipfile\nz = zipfile.ZipFile(sys.argv[1])\n\
                  print(z.testzip(), '旅行/が.txt' in z.namelist())";
    let output = run(folder, "python3", &["-I", "-c", script, "a.zip"]);
    assert_eq!(output.trim(), "None True");
}

#[test]
fn encrypts_the_content() {
    let sample = sample();
    let folder = sample.path();
    for format in [CreateFormat::Zip, CreateFormat::SevenZip] {
        let name = format!("a.{}", format.extension());
        let options = CreateOptions {
            password: Some("パスワード".to_owned()),
            ..options(format)
        };
        create_with(folder, &name, &options).unwrap();
        let archive = open(&folder.join(&name));
        assert_eq!(paths(&archive), SAMPLE_PATHS);
        assert!(archive.is_encrypted());
        let has_open_file = all(&archive).map(|id| archive.entry(id)).any(|entry| {
            entry.kind == EntryKind::File && entry.size > Some(0) && !entry.is_encrypted
        });
        assert!(!has_open_file, "{name}");
        let read = |password| read_with(&archive, "旅行/が.txt", password);
        assert!(matches!(read(None), Err(Error::PasswordRequired)));
        assert!(matches!(read(Some("wrong")), Err(Error::WrongPassword)));
        assert_eq!(read(options.password.as_deref()).unwrap(), b"hello");
        let extract = ExtractOptions {
            password: options.password.clone(),
            ..ExtractOptions::default()
        };
        let out = folder.join(format!("out {name}"));
        archive
            .extract(&Selection::All, &out, &extract, &Control::default())
            .unwrap();
        check_extracted(&out);
    }
    // libarchive has its own implementation of the encryption in ZIP.
    fs::create_dir(folder.join("bsdtar")).unwrap();
    let arguments = [
        "-xpf",
        "a.zip",
        "--passphrase",
        "パスワード",
        "-C",
        "bsdtar",
    ];
    run(folder, "bsdtar", &arguments);
    check_extracted(&folder.join("bsdtar"));
}

#[test]
fn a_wrong_password_of_7z_is_not_a_damage() {
    let folder = folder();
    let content = folder.path().join("d");
    write(&content.join("a"), "one ".repeat(1000));
    // The encoder divides the data into parts of 16 MiB.
    write(&content.join("b"), noise(17 << 20));
    let options = CreateOptions {
        password: Some("right".to_owned()),
        level: Level::Fast,
        ..options(CreateFormat::SevenZip)
    };
    let path = folder.path().join("a.7z");
    create(&[content], &path, &options, &Control::default()).unwrap();
    let archive = open(&path);
    let extract = |archive: &Archive, password: &str| {
        let options = ExtractOptions {
            password: Some(password.to_owned()),
            ..ExtractOptions::default()
        };
        let out = folder.path().join("out");
        archive.extract(&Selection::All, &out, &options, &Control::default())
    };
    // Each password turns the data into other random bytes.
    for number in 0..4 {
        let password = format!("wrong {number}");
        let error = extract(&archive, &password).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{password}: {error}");
        let error = archive
            .verify(Some(&password), &Control::default())
            .unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{password}: {error}");
    }
    assert!(tree(&folder.path().join("out")).is_empty());

    // The first file proves that the password is right, so the second one is damaged.
    let mut data = fs::read(&path).unwrap();
    data[(16 << 20) + 500_000] ^= 1;
    write(&path, data);
    let archive = open(&path);
    let result = archive.verify(Some("right"), &Control::default()).unwrap();
    let damaged: Vec<&str> = result
        .damaged
        .iter()
        .map(|item| item.path.as_str())
        .collect();
    assert_eq!(damaged, ["d/b"]);
    let error = extract(&archive, "right").unwrap_err();
    assert!(
        matches!(&error, Error::Damaged { item: Some(item), .. } if item == "d/b"),
        "{error}"
    );
}

#[test]
fn encrypts_the_names_in_7z() {
    let sample = sample();
    let options = CreateOptions {
        password: Some("secret".to_owned()),
        encrypts_names: true,
        ..options(CreateFormat::SevenZip)
    };
    create_with(sample.path(), "a.7z", &options).unwrap();
    let path = sample.path().join("a.7z");
    let open = |password: Option<&str>| {
        let options = OpenOptions {
            password: password.map(str::to_owned),
            ..OpenOptions::default()
        };
        Archive::open(&path, &options, &Control::default())
    };
    assert!(matches!(open(None), Err(Error::PasswordRequired)));
    assert!(matches!(open(Some("wrong")), Err(Error::WrongPassword)));
    assert_eq!(paths(&open(Some("secret")).unwrap()), SAMPLE_PATHS);
}

#[test]
fn rejects_impossible_passwords() {
    let sample = sample();
    let options = |format, encrypts_names| CreateOptions {
        password: Some("secret".to_owned()),
        encrypts_names,
        ..options(format)
    };
    for options in [
        options(CreateFormat::TarGz, false),
        options(CreateFormat::Zip, true),
    ] {
        let error = create_with(sample.path(), "a", &options).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)));
    }
    assert!(!sample.path().join("a").exists());
}

#[test]
fn splits_archives() {
    const PART_SIZE: u64 = 70_000;
    let sample = sample();
    let folder = sample.path();
    for format in CreateFormat::ALL {
        let name = format!("a.{}", format.extension());
        let split = CreateOptions {
            part_size: Some(PART_SIZE),
            ..options(format)
        };
        let result = create_with(folder, &name, &split).unwrap();
        assert_eq!(result.paths.len(), 3, "{name}");
        assert_eq!(result.paths[0], folder.join(format!("{name}.001")));
        assert_eq!(result.paths[0].metadata().unwrap().len(), PART_SIZE);
        assert!(!folder.join(&name).exists());
        let archive = open(&result.paths[0]);
        assert_eq!(archive.file_size(), result.archive_size);
        assert_eq!(paths(&archive), SAMPLE_PATHS);
        assert_eq!(read(&archive, "旅行/b/large.bin"), noise(200_000));

        // Other programs need the joined parts.
        let parts: Vec<u8> = result
            .paths
            .iter()
            .flat_map(|path| fs::read(path).unwrap())
            .collect();
        write(&folder.join("joined"), parts);
        if format != CreateFormat::TarZst {
            run(folder, "bsdtar", &["-tf", "joined"]);
        }
    }
    let whole = CreateOptions {
        part_size: Some(1 << 30),
        ..CreateOptions::default()
    };
    let result = create_with(folder, "whole.zip", &whole).unwrap();
    assert_eq!(result.paths, [folder.join("whole.zip")]);
}

#[test]
fn replaces_all_parts_only_after_a_success() {
    let sample = sample();
    let folder = sample.path();
    let split = CreateOptions {
        part_size: Some(1 << 16),
        ..CreateOptions::default()
    };
    let result = create_with(folder, "a.zip", &split).unwrap();
    assert_eq!(result.paths.len(), 4);
    let before = tree(folder);

    let error = create_with(folder, "a.zip", &CreateOptions::default()).unwrap_err();
    assert!(matches!(error, Error::AlreadyExists(path) if path == result.paths[0]));
    let paths = [folder.join("旅行"), folder.join("missing")];
    let replace = CreateOptions {
        replaces: true,
        ..split
    };
    let destination = folder.join("a.zip");
    let error = create(&paths, &destination, &replace, &Control::default()).unwrap_err();
    assert!(matches!(error, Error::File { path, .. } if path == paths[1]));
    assert_eq!(tree(folder), before);

    // The parts 3 and 4 would belong to the smaller archive.
    let place = tempfile::tempdir().unwrap();
    let (trash, trash_content) = trash(place.path());
    let options = CreateOptions {
        exclusions: vec!["large.bin".to_owned()],
        trash: Some(trash),
        ..replace
    };
    let result = create_with(folder, "a.zip", &options).unwrap();
    assert_eq!(result.paths, [folder.join("a.zip")]);
    assert!(!folder.join("a.zip.001").exists());
    assert!(!folder.join("a.zip.004").exists());
    let replaced: Vec<String> = trash_content()
        .into_iter()
        .map(|item| item.split('=').next().unwrap().to_owned())
        .collect();
    let expected = [
        "Replaced items/",
        "Replaced items/a.zip.001",
        "Replaced items/a.zip.002",
        "Replaced items/a.zip.003",
        "Replaced items/a.zip.004",
    ];
    assert_eq!(replaced, expected);
}

#[test]
fn a_replaced_archive_moves_to_the_trash_at_the_end() {
    let sample = sample();
    let folder = sample.path();
    write(&folder.join("a.zip"), "old");
    let before = tree(folder);
    let place = tempfile::tempdir().unwrap();
    let (trash, trash_content) = trash(place.path());
    let replace = |trash, may_delete, control: &Control| {
        let options = CreateOptions {
            replaces: true,
            trash,
            may_delete,
            ..CreateOptions::default()
        };
        let paths = [folder.join("旅行")];
        create(&paths, &folder.join("a.zip"), &options, control)
    };
    // The existing archive stays if the trash refuses it, or if the user cancels.
    for trash in [None, Some(no_trash())] {
        let error = replace(trash, Vec::new(), &Control::default()).unwrap_err();
        assert!(
            matches!(&error, Error::NotReplaced { items, .. }
                if items.len() == 1 && items[0].path() == folder.join("a.zip")),
            "{error}"
        );
        assert_eq!(tree(folder), before);
    }
    let control = at_first_report(Control::cancel);
    let error = replace(Some(trash.clone()), Vec::new(), &control).unwrap_err();
    assert!(matches!(error, Error::Canceled));
    assert_eq!(tree(folder), before);
    assert_eq!(trash_content(), [""; 0]);

    // The new archive is complete when the existing one moves.
    let target = folder.join("a.zip");
    let trashed = place.path().join("trash/a.zip");
    let checked = Trash::new(move |item| {
        assert_eq!(paths(&open(&target)), SAMPLE_PATHS);
        fs::rename(item, &trashed).map_err(|error| TrashError::Failed(error.to_string()))
    });
    replace(Some(checked), Vec::new(), &Control::default()).unwrap();
    assert_eq!(trash_content(), ["a.zip=old"]);

    // The user allowed the deletion.
    write(&folder.join("a.zip"), "old");
    let ask = || {
        let error = replace(Some(no_trash()), Vec::new(), &Control::default());
        not_replaced(error.unwrap_err())
    };
    let may_delete = ask();
    // Another failure of the trash is no reason to delete the file.
    let full = Trash::new(|_| Err(TrashError::Failed("The trash is full".to_owned())));
    let error = replace(Some(full), may_delete.clone(), &Control::default()).unwrap_err();
    assert!(matches!(&error, Error::TrashFailed { .. }), "{error}");
    assert!(error.to_string().contains("The trash is full. "), "{error}");
    // Another program replaces the file after the answer of the user.
    fs::remove_file(folder.join("a.zip")).unwrap();
    write(&folder.join("a.zip"), "new");
    let error = replace(Some(no_trash()), may_delete, &Control::default()).unwrap_err();
    assert!(matches!(error, Error::NotReplaced { .. }), "{error}");
    assert_eq!(fs::read(folder.join("a.zip")).unwrap(), b"new");
    replace(Some(no_trash()), ask(), &Control::default()).unwrap();
    assert_eq!(paths(&open(&folder.join("a.zip"))), SAMPLE_PATHS);
    assert_eq!(items(folder).len(), 2);
    assert_eq!(trash_content(), ["a.zip=old"]);
}

#[test]
fn an_archive_never_replaces_its_own_content() {
    let folder = folder();
    let root = folder.path().join("d");
    write(&root.join("a"), "1");
    let place = tempfile::tempdir().unwrap();
    let mut options = CreateOptions {
        replaces: true,
        trash: Some(trash(place.path()).0),
        ..CreateOptions::default()
    };
    let destination = root.join("d.zip");
    let create = |source: &Path, options: &CreateOptions| {
        create(
            &[source.to_owned()],
            &destination,
            options,
            &Control::default(),
        )
    };
    create(&root, &options).unwrap();
    assert_eq!(paths(&open(&destination)), ["d", "d/a"]);

    // Now the archive is one of the items, or it is in one of them.
    let content = fs::read(&destination).unwrap();
    for source in [&destination, &root] {
        let error = create(source, &options).unwrap_err();
        assert!(matches!(&error, Error::ReplacesSource(path) if *path == destination));
        assert_eq!(fs::read(&destination).unwrap(), content);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }

    // An excluded file is not in the new archive.
    options.exclusions = vec!["*.zip".to_owned()];
    create(&root, &options).unwrap();
    assert_eq!(paths(&open(&destination)), ["d", "d/a"]);
}

#[test]
fn an_archive_never_replaces_a_part_from_its_content() {
    let folder = folder();
    let part = folder.path().join("a.zip.002");
    write(&part, "part");
    write(&folder.path().join("a.zip.001"), "part");
    let options = CreateOptions {
        replaces: true,
        ..CreateOptions::default()
    };
    let destination = folder.path().join("a.zip");
    let error = create(
        std::slice::from_ref(&part),
        &destination,
        &options,
        &Control::default(),
    )
    .unwrap_err();
    assert!(matches!(error, Error::ReplacesSource(path) if path == part));
    assert_eq!(fs::read(&part).unwrap(), b"part");
}

#[test]
fn finds_a_free_name() {
    let folder = folder();
    let path = |name: &str| folder.path().join(name);
    let free = || CreateFormat::TarGz.free_path(folder.path(), "a");
    assert_eq!(free(), path("a.tar.gz"));
    write(&path("a.tar.gz"), "");
    write(&path("a 2.tar.gz.001"), "");
    assert_eq!(free(), path("a 3.tar.gz"));
}

#[test]
fn excludes_files() {
    let folder = folder();
    let root = folder.path().join("d");
    for name in [".git/config", ".github/x", "._a", "a.o", "a", "b/.DS_Store"] {
        write(&root.join(name), "");
    }
    let mut options = CreateOptions::default();
    let list = |options: &CreateOptions| {
        let path = CreateFormat::Zip.free_path(folder.path(), "a");
        let sources = std::slice::from_ref(&root);
        create(sources, &path, options, &Control::default()).unwrap();
        paths(&open(&path)).join(" ")
    };
    assert_eq!(
        list(&options),
        "d d/.git d/.git/config d/.github d/.github/x d/a d/a.o d/b"
    );
    options
        .exclusions
        .extend(DEVELOPER_EXCLUSIONS.map(str::to_owned));
    options.exclusions.push("*.o".to_owned());
    assert_eq!(list(&options), "d d/.github d/.github/x d/a d/b");
    let survey = survey(&[root], &options, &Control::default()).unwrap();
    assert_eq!(survey.excluded, 4);
    options.exclusions = vec!["*".to_owned()];
    let sources = [folder.path().join("d")];
    let path = folder.path().join("none.zip");
    let error = create(&sources, &path, &options, &Control::default()).unwrap_err();
    assert!(matches!(error, Error::NothingToCompress));
}

#[test]
fn reproducible_archives_are_equal() {
    let first = sample();
    let second = sample();
    // The time, the permissions of a group, and the order of the creation differ.
    let root = second.path().join("旅行");
    fs::File::open(root.join("tool"))
        .unwrap()
        .set_modified(std::time::SystemTime::now())
        .unwrap();
    fs::set_permissions(root.join("tool"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(root.join("b/empty")).unwrap();
    write(&root.join("b/empty"), "");
    for format in CreateFormat::ALL {
        let create = |folder: &TempDir, is_reproducible| {
            let options = CreateOptions {
                is_reproducible,
                replaces: true,
                trash: Some(Trash::new(|item| {
                    fs::remove_file(item).map_err(|error| TrashError::Failed(error.to_string()))
                })),
                ..options(format)
            };
            create_with(folder.path(), "archive", &options).unwrap();
            fs::read(folder.path().join("archive")).unwrap()
        };
        assert!(create(&first, true) == create(&second, true), "{format:?}");
        assert!(create(&first, false) != create(&second, false));
    }
}

#[test]
fn keeps_the_form_of_names_on_request() {
    let sample = sample();
    let options = CreateOptions {
        converts_names: false,
        ..CreateOptions::default()
    };
    create_with(sample.path(), "nfd.zip", &options).unwrap();
    create_with(sample.path(), "nfc.zip", &CreateOptions::default()).unwrap();
    let contains = |name: &str, text: &str| {
        let data = fs::read(sample.path().join(name)).unwrap();
        data.windows(text.len()).any(|part| part == text.as_bytes())
    };
    assert!(contains("nfd.zip", NFD_NAME));
    assert!(!contains("nfc.zip", NFD_NAME));
    assert!(contains("nfc.zip", "が.txt"));
}

#[test]
fn equal_names_from_different_folders_are_possible() {
    let folder = folder();
    let sources = ["x/a.txt", "y/a.txt", "y/d/b"].map(|name| folder.path().join(name));
    for (path, data) in sources.iter().zip(["1", "2", "3"]) {
        write(path, data);
    }
    let path = folder.path().join("a.zip");
    let control = Control::default();
    create(&sources, &path, &CreateOptions::default(), &control).unwrap();
    let archive = open(&path);
    assert_eq!(paths(&archive), ["a 2.txt", "a.txt", "b"]);
    assert_eq!(read(&archive, "a 2.txt"), b"2");
}

#[test]
fn names_in_two_unicode_forms_get_a_number() {
    let folder = folder();
    let (composed, decomposed) = ("が.txt", "か\u{3099}.txt");
    let sources = [("a", composed), ("b", decomposed)].map(|(parent, name)| {
        let path = folder.path().join(parent).join(name);
        write(&path, parent);
        path
    });
    for format in CreateFormat::ALL {
        let path = format.free_path(folder.path(), "new");
        create(&sources, &path, &options(format), &Control::default()).unwrap();
        let archive = open(&path);
        let mut names = paths(&archive);
        names.sort_unstable();
        assert_eq!(names, ["が 2.txt", "が.txt"], "{format:?}");
        let mut contents = ["が 2.txt", "が.txt"].map(|name| read(&archive, name));
        contents.sort_unstable();
        assert_eq!(contents, [b"a", b"b"], "{format:?}");
    }
}

#[test]
fn surveys_the_files() {
    let folder = folder();
    let root = folder.path().join("d");
    // A socket needs a short path.
    let _socket = std::os::unix::net::UnixListener::bind(folder.path().join("s")).unwrap();
    write(&root.join("a:b"), "123");
    write(&root.join("aux.c"), "4");
    let paths = [root, folder.path().join("s")];
    let options = CreateOptions::default();
    let result = survey(&paths, &options, &Control::default()).unwrap();
    assert_eq!((result.files, result.folders, result.bytes), (2, 1, 4));
    assert_eq!(result.skipped, [folder.path().join("s")]);
    let issues: Vec<(&str, &NameProblem)> = result
        .issues
        .iter()
        .map(|issue| (issue.path.as_str(), &issue.problem))
        .collect();
    let expected = [
        ("d/a:b", &NameProblem::ForbiddenCharacter(':')),
        ("d/aux.c", &NameProblem::ReservedName),
    ];
    assert_eq!(issues, expected);
}

#[test]
fn an_error_leaves_no_archive() {
    let sample = sample();
    let folder = sample.path();
    let secret = folder.join("旅行/secret");
    write(&secret, "x");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    let before: Vec<PathBuf> = items(folder);
    for format in CreateFormat::ALL {
        let error = create_with(folder, "a", &options(format)).unwrap_err();
        assert!(
            matches!(&error, Error::File { path, .. } if *path == secret),
            "{format:?}: {error}"
        );
        assert_eq!(items(folder), before);
    }
}

fn items(folder: &Path) -> Vec<PathBuf> {
    let items = fs::read_dir(folder).unwrap();
    let mut items: Vec<PathBuf> = items.map(|item| item.unwrap().path()).collect();
    items.sort_unstable();
    items
}

/// Calls a function at the first report of the progress.
fn at_first_report(call: impl FnOnce(&Control) + Send + 'static) -> Control {
    let call = Mutex::new(Some(call));
    let slot = Arc::new(std::sync::OnceLock::<Control>::new());
    let control = Control::new({
        let slot = Arc::clone(&slot);
        move |_| {
            if let Some(call) = call.lock().unwrap().take() {
                call(slot.get().expect("the control exists"));
            }
        }
    });
    slot.set(control.clone()).unwrap();
    control
}

#[test]
fn a_canceled_creation_leaves_no_archive() {
    let sample = sample();
    let folder = sample.path();
    write(&folder.join("旅行/z.bin"), noise(30 << 20));
    let before = items(folder);
    for format in CreateFormat::ALL {
        let control = at_first_report(Control::cancel);
        let sources = [folder.join("旅行")];
        let result = create(&sources, &folder.join("a"), &options(format), &control);
        assert!(matches!(result, Err(Error::Canceled)), "{format:?}");
        assert_eq!(items(folder), before);
    }
}

#[test]
fn notices_a_file_that_becomes_shorter() {
    let folder = folder();
    let root = folder.path().join("d");
    for format in CreateFormat::ALL {
        let large = root.join("z.bin");
        write(&root.join("a"), "1");
        write(&large, noise(30 << 20));
        let control = at_first_report({
            let large = large.clone();
            move |_| {
                fs::File::options()
                    .write(true)
                    .open(large)
                    .unwrap()
                    .set_len(1000)
                    .unwrap()
            }
        });
        let sources = [root.clone()];
        let path = folder.path().join("archive");
        let error = create(&sources, &path, &options(format), &control).unwrap_err();
        assert!(
            matches!(&error, Error::File { path, .. } if *path == large),
            "{format:?}: {error}"
        );
    }
}

#[test]
fn reports_the_progress() {
    let sample = sample();
    for format in CreateFormat::ALL {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let control = Control::new({
            let reports = Arc::clone(&reports);
            move |progress| reports.lock().unwrap().push(progress)
        });
        let sources = [sample.path().join("旅行")];
        let path = sample.path().join(format.extension());
        create(&sources, &path, &options(format), &control).unwrap();
        let last = reports.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last.fraction(), Some(1.0), "{format:?}");
        assert_eq!((last.items, last.total_items), (5, Some(5)), "{format:?}");
    }
}
