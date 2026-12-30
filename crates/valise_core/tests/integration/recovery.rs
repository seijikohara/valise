//! Ends the process during an operation, and recovers the files of the user.

use std::{env, fs, path::Path, process::Command};

use valise_core::{
    ConflictPolicy, Control, CreateFormat, CreateOptions, ExtractOptions, Selection, Trash, create,
    recover,
};

use crate::common::{file, folder, open, tar, tree, write};

/// The variable with the folder for the process that ends too early.
const FOLDER: &str = "VALISE_TEST_RECOVERY";
/// The exit code of this process. The test program itself never uses it.
const EXIT_CODE: i32 = 42;

/// Runs a test in another process, in which [`FOLDER`] has a value.
fn run(test: &str, folder: &Path) {
    let status = Command::new(env::current_exe().unwrap())
        .args([test, "--exact"])
        .env(FOLDER, folder)
        .output()
        .unwrap()
        .status;
    assert_eq!(status.code(), Some(EXIT_CODE), "the process ends too early");
}

/// Extracts the file "archive" to the folder "out" in `folder`, and ends the process of
/// the extraction before the replaced items move to the trash. The folder "records"
/// contains the record.
pub fn end_extraction_early(folder: &Path) {
    run(
        "recovery::an_early_end_of_an_extraction_loses_no_file",
        folder,
    );
}

/// Ends the process without a cleanup.
fn exit() -> ! {
    std::process::exit(EXIT_CODE)
}

/// Extracts an archive, and ends the process between the replacement and the trash.
fn extract_until_the_end(folder: &Path) -> ! {
    let options = ExtractOptions {
        conflict: ConflictPolicy::Replace,
        trash: Some(Trash::new(|_| exit())),
        recovery_folder: Some(folder.join("records")),
        ..ExtractOptions::default()
    };
    let archive = open(&folder.join("archive"));
    let result = archive.extract(
        &Selection::All,
        &folder.join("out"),
        &options,
        &Control::default(),
    );
    panic!("the extraction does not end: {result:?}");
}

/// Creates an archive, and ends the process at the first progress.
fn create_until_the_end(folder: &Path) -> ! {
    let options = CreateOptions {
        format: CreateFormat::TarGz,
        replaces: true,
        recovery_folder: Some(folder.join("records")),
        ..CreateOptions::default()
    };
    let control = Control::new(|_| exit());
    let result = create(
        &[folder.join("source")],
        &folder.join("out/new.tar.gz"),
        &options,
        &control,
    );
    panic!("the creation does not end: {result:?}");
}

#[test]
fn an_early_end_of_an_extraction_loses_no_file() {
    if let Some(folder) = env::var_os(FOLDER) {
        extract_until_the_end(folder.as_ref());
    }
    let folder = folder();
    let path = |name: &str| folder.path().join(name);
    write(&path("archive"), tar(&[file("a.txt", b"new")]));
    fs::create_dir(path("out")).unwrap();
    write(&path("out/a.txt"), "old");
    end_extraction_early(folder.path());

    let recovery = recover(&path("records"));
    assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
    let restored = path("out").canonicalize().unwrap().join("a 2.txt");
    assert_eq!(recovery.restored, [restored]);
    assert_eq!(tree(&path("out")), ["a 2.txt=old", "a.txt=new"]);
    assert_eq!(tree(&path("records")), [""; 0]);
}

#[test]
fn an_early_end_of_a_creation_leaves_no_file() {
    if let Some(folder) = env::var_os(FOLDER) {
        create_until_the_end(folder.as_ref());
    }
    let folder = folder();
    let path = |name: &str| folder.path().join(name);
    write(&path("source"), "content");
    fs::create_dir(path("out")).unwrap();
    write(&path("out/new.tar.gz"), "old");
    run(
        "recovery::an_early_end_of_a_creation_leaves_no_file",
        folder.path(),
    );
    assert!(tree(&path("out")).len() > 1, "a hidden folder remains");

    let recovery = recover(&path("records"));
    assert!(recovery.failures.is_empty(), "{:?}", recovery.failures);
    assert!(recovery.restored.is_empty(), "{:?}", recovery.restored);
    assert_eq!(tree(&path("out")), ["new.tar.gz=old"]);
    assert_eq!(tree(&path("records")), [""; 0]);
}
