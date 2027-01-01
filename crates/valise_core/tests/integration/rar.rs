//! Reads RAR archives. Most of them have a password.

use std::{
    fs,
    ops::Deref,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
};

use tempfile::TempDir;
use valise_core::{Archive, Control, EntryKind, Error, OpenOptions, Verification};

use crate::{
    common::{
        MODIFIED, extract, extract_with_password, find, fixture, folder, noise, open, paths, read,
        read_with,
    },
    rar_writer::{
        File, RAR4_PASSWORD, Rar4Block, Secret, archive, encrypt_rar4, header, rar4, record,
        volumes,
    },
};

/// The names and the contents of files.
type Contents = Vec<(String, Vec<u8>)>;

fn open_with(path: &Path, password: Option<&str>) -> Result<Archive, Error> {
    let options = OpenOptions {
        password: password.map(str::to_owned),
        ..OpenOptions::default()
    };
    Archive::open(path, &options, &Control::default())
}

/// An archive in its own folder. The archive reads its files later again.
#[derive(Debug)]
struct Opened {
    archive: Archive,
    _folder: TempDir,
}

impl Deref for Opened {
    type Target = Archive;

    fn deref(&self) -> &Archive {
        &self.archive
    }
}

/// Opens an archive from the memory.
fn open_data(data: &[u8], password: Option<&str>) -> Result<Opened, Error> {
    open_parts(&[data.to_vec()], password)
}

fn open_parts(parts: &[Vec<u8>], password: Option<&str>) -> Result<Opened, Error> {
    let folder = folder();
    for (index, part) in parts.iter().enumerate() {
        fs::write(folder.path().join(format!("a.part{}.rar", index + 1)), part).unwrap();
    }
    Ok(Opened {
        archive: open_with(&folder.path().join("a.part1.rar"), password)?,
        _folder: folder,
    })
}

/// Extracts a fixture without a password from a file with the same name as in [`open_data`].
fn extract_fixture(name: &str) -> Vec<String> {
    let archive = open_data(&fs::read(fixture(name)).unwrap(), None).unwrap();
    extract_with_password(&archive, folder().path(), None).unwrap()
}

fn verify(archive: &Archive, password: &str) -> Result<Verification, Error> {
    archive.verify(Some(password), &Control::default())
}

/// Reads each file alone from the last one to the first one, and then all files together.
#[track_caller]
fn assert_contents(archive: &Archive, password: &str, contents: &Contents) {
    assert_eq!(archive.damage(), None);
    let mut names: Vec<&str> = contents.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(paths(archive), names);
    for (name, content) in contents.iter().rev() {
        let found = read_with(archive, name, Some(password)).unwrap();
        assert!(found == *content, "{name} has another content");
    }
    let result = verify(archive, password).unwrap();
    assert!(result.is_intact(), "{result:?}");
    assert_eq!(result.intact, contents.len());
}

/// Returns files without a compression. Their sizes are and are not a multiple of 16.
fn stored_files() -> (Vec<File>, Contents) {
    let contents: Contents = [0, 1, 16, 47, 300_000]
        .map(|size| (format!("{size}.bin"), noise(size)))
        .to_vec();
    let files = contents
        .iter()
        .map(|(name, content)| File::stored(name, content))
        .collect();
    (files, contents)
}

/// Returns compressed files. Each one needs the content of all files before it.
fn solid_files() -> (Vec<File>, Contents) {
    let plain = open(&fixture("rar5-solid.rar"));
    let files = File::from_fixture("rar5-solid.rar");
    let contents = files
        .iter()
        .map(|file| (file.name.clone(), read(&plain, &file.name)))
        .collect();
    (files, contents)
}

/// Returns the variants of an encryption: With and without a value that proves the password,
/// and with and without changed checksums.
fn secrets() -> impl Iterator<Item = Secret> {
    [(true, true), (true, false), (false, true), (false, false)]
        .into_iter()
        .map(|(has_check, changes_checksums)| Secret {
            has_check,
            changes_checksums,
            ..Secret::new("пароль")
        })
}

fn encrypt(files: &[File], secret: &Secret) -> Vec<File> {
    files
        .iter()
        .map(|file| file.clone().encrypted(secret))
        .collect()
}

#[test]
fn finds_damaged_files_without_a_password() {
    let damaged = |archive: &Archive| {
        let result = archive.verify(None, &Control::default()).unwrap();
        let damaged = result.damaged.into_iter().map(|item| item.path);
        (result.intact, damaged.collect::<Vec<_>>())
    };
    let (mut files, contents) = stored_files();
    files[3] = files[3].clone().with_hash(&contents[3].1);
    let data = archive(&files, None);
    assert_eq!(damaged(&open_data(&data, None).unwrap()), (5, vec![]));
    // libarchive does not notice a wrong byte in a file without a compression.
    for file in &mut files[2..4] {
        file.data[5] ^= 1;
    }
    let opened = open_data(&archive(&files, None), None).unwrap();
    let names = ["16.bin".to_owned(), "47.bin".to_owned()];
    assert_eq!(damaged(&opened), (3, names.to_vec()));

    let mut blocks = Rar4Block::from_fixture("rar4.rar");
    let file = blocks.iter_mut().find(|block| block.is_file()).unwrap();
    file.data[0] ^= 1;
    let opened = open_data(&rar4(&blocks, false), None).unwrap();
    let names = vec!["test.txt".to_owned()];
    assert_eq!(damaged(&opened).1, names);
    let error = read_with(&opened, "test.txt", None).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error}");
}

#[test]
fn reads_the_copy_of_a_file() {
    // The record describes the copy of a file instead of another name.
    let mut files = File::from_fixture("rar5-hard-link.rar");
    assert_eq!(files[1].records[..3], [0x0c, 5, 4]);
    files[1].records[2] = 5;
    let archive = open_data(&archive(&files, None), None).unwrap();
    let found = extract_with_password(&archive, folder().path(), None).unwrap();
    assert_eq!(found, extract_fixture("rar5-hard-link.rar"));
}

#[test]
fn reads_rar_4_with_a_password() {
    let contents = ["bar.txt", "foo.txt"]
        .map(|name| (name.to_owned(), format!("data of {name}\n").into_bytes()))
        .to_vec();
    let archive = open(&fixture("rar4-encrypted.rar"));
    assert_eq!(archive.format(), "RAR");
    assert!(archive.entries().iter().all(|entry| entry.is_encrypted));
    assert_contents(&archive, "12345678", &contents);
    let error = read_with(&archive, "foo.txt", None).unwrap_err();
    assert!(matches!(error, Error::PasswordRequired), "{error}");
    for password in ["1234567", "123456789"] {
        let error = read_with(&archive, "foo.txt", Some(password)).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{error}");
        let error = verify(&archive, password).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{error}");
    }

    let path = fixture("rar4-encrypted-names.rar");
    let error = open_with(&path, None).unwrap_err();
    assert!(matches!(error, Error::PasswordRequired), "{error}");
    let error = open_with(&path, Some("1234567")).unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");
    let archive = open_with(&path, Some("12345678")).unwrap();
    assert_contents(&archive, "12345678", &contents);
    let error = verify(&archive, "1234567").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");
}

#[test]
fn reads_encrypted_volumes_of_rar_4() {
    let name = "LibarchiveAddingTest.html";
    let content = read(&open(&fixture("volumes.part1.rar")), name);
    let mut parts = [1, 2, 3].map(|n| Rar4Block::from_fixture(&format!("volumes.part{n}.rar")));
    // No part ends at the end of an encrypted block.
    let data = encrypt_rar4(&content);
    let (first, rest) = data.split_at(7001);
    let (second, third) = rest.split_at(33);
    for (part, data) in parts.iter_mut().zip([first, second, third]) {
        let file = part.iter_mut().find(|block| block.is_file()).unwrap();
        file.set_encrypted(data.to_vec());
    }
    let contents = vec![(name.to_owned(), content)];
    for hides_names in [false, true] {
        let parts = parts.each_ref().map(|blocks| rar4(blocks, hides_names));
        let password = hides_names.then_some(RAR4_PASSWORD);
        let archive = open_parts(&parts, password).unwrap();
        assert_contents(&archive, RAR4_PASSWORD, &contents);

        // The last part is missing.
        let archive = open_parts(&parts[..2], password).unwrap();
        assert_eq!(paths(&archive), [name]);
        let damage = archive.damage().unwrap();
        assert!(damage.contains("the next part"), "{damage}");
        let error = read_with(&archive, name, Some(RAR4_PASSWORD)).unwrap_err();
        assert!(matches!(error, Error::Damaged { .. }), "{error}");
        // No file can prove the password, which is no reason to call it wrong.
        let result = check_password(&archive, RAR4_PASSWORD);
        assert_eq!(result.is_ok(), hides_names, "{result:?}");
        assert!(!matches!(result, Err(Error::WrongPassword)));
    }
}

#[test]
fn extracts_encrypted_links_of_rar_4() {
    let plain = Rar4Block::from_fixture("rar4.rar");
    let is_link = |block: &Rar4Block| block.data == b"test.txt";
    let is_file = |block: &Rar4Block| !block.data.is_empty() && !is_link(block);
    let encrypt = |needs_encryption: &dyn Fn(&Rar4Block) -> bool| {
        let mut blocks = plain.clone();
        for block in blocks.iter_mut().filter(|block| needs_encryption(block)) {
            block.set_encrypted(encrypt_rar4(&block.data));
        }
        open_data(&rar4(&blocks, false), None).unwrap()
    };
    let expected = extract_fixture("rar4.rar");
    assert!(expected.contains(&"a/testlink->test.txt".to_owned()));
    for archive in [
        encrypt(&is_link),
        encrypt(&is_file),
        encrypt(&|block| !block.data.is_empty()),
    ] {
        assert_eq!(
            archive.entry(find(&archive, "testlink")).kind,
            EntryKind::Symlink
        );
        let folder = folder();
        let error = extract_with_password(&archive, folder.path(), None).unwrap_err();
        assert!(matches!(error, Error::PasswordRequired), "{error}");
        let found = extract_with_password(&archive, folder.path(), Some(RAR4_PASSWORD));
        assert_eq!(found.unwrap(), expected);
    }
}

#[test]
fn explains_the_limits_of_rar_4() {
    let blocks = Rar4Block::from_fixture("rar4-encrypted.rar");
    let change_last = |change: fn(&mut Rar4Block)| {
        let mut blocks = blocks.clone();
        change(blocks.iter_mut().rfind(|block| block.is_file()).unwrap());
        open_data(&rar4(&blocks, false), None).unwrap_err()
    };
    let error = change_last(|block| block.flags |= 0x10);
    assert!(matches!(error, Error::Unsupported(_)), "{error}");
    let text = "Valise cannot read this archive: RAR solid archive support unavailable.";
    assert_eq!(error.to_string(), text);
    // RAR 2 has another encryption.
    let error = change_last(|block| block.fields[17] = 20);
    assert!(matches!(error, Error::Unsupported(_)), "{error}");
    let text = "Valise cannot open an archive that RAR 2 or an earlier version encrypted.";
    assert!(error.to_string().starts_with(text), "{error}");
    // The header has the largest possible size.
    let mut blocks = blocks.clone();
    let file = blocks.iter_mut().rfind(|block| block.is_file()).unwrap();
    let size = usize::from(u16::MAX) - 7;
    file.fields.resize(size, b'a');
    file.fields[19..21].copy_from_slice(&u16::try_from(size - 33).unwrap().to_le_bytes());
    let archive = open_data(&rar4(&blocks, false), None).unwrap();
    assert_eq!(paths(&archive), ["foo.txt"]);
    assert!(archive.damage().is_some());
}

#[test]
fn reads_rar_5_with_a_password() {
    for (files, contents) in [stored_files(), solid_files()] {
        for secret in secrets() {
            for has_hash in [false, true] {
                let files: Vec<File> = files
                    .iter()
                    .cloned()
                    .zip(&contents)
                    .map(|(file, (_, content))| match has_hash {
                        true => file.with_hash(content),
                        false => file,
                    })
                    .collect();
                let files = encrypt(&files, &secret);
                let visible = open_data(&archive(&files, None), None).unwrap();
                assert!(visible.is_encrypted());
                assert_contents(&visible, secret.password, &contents);

                let data = archive(&files, Some(&secret));
                let error = open_data(&data, None).unwrap_err();
                assert!(matches!(error, Error::PasswordRequired), "{error}");
                let hidden = open_data(&data, Some(secret.password)).unwrap();
                assert_contents(&hidden, secret.password, &contents);
            }
        }
    }
}

#[test]
fn reads_encrypted_volumes_of_rar_5() {
    let secret = Secret::new("password");
    // The sizes are not a multiple of the size of an encrypted block.
    for ((files, contents), size) in [(stored_files(), 70_001), (solid_files(), 90)] {
        // Each part has the end of a file and the start of the next one.
        let mut parts = vec![Vec::new()];
        for file in encrypt(&files, &secret) {
            let pieces = match file.data.len() {
                0 => vec![file],
                _ => file.split(size),
            };
            for (index, piece) in pieces.into_iter().enumerate() {
                if index > 0 {
                    parts.push(Vec::new());
                }
                parts.last_mut().unwrap().push(piece);
            }
        }
        assert!(parts.len() > 3);
        for names in [None, Some(&secret)] {
            let parts = volumes(&parts, names);
            let archive = open_parts(&parts, names.map(|secret| secret.password)).unwrap();
            assert_contents(&archive, secret.password, &contents);
        }
    }
}

#[test]
fn each_file_can_have_its_own_password() {
    let (solid, contents) = solid_files();
    let (first, second) = (Secret::new("first"), Secret::new("second"));
    let files = [
        File::stored("plain", b"plain"),
        solid[0].clone().encrypted(&first),
        File::stored("second", b"another content").encrypted(&second),
    ];
    let archive = open_data(&archive(&files, None), None).unwrap();
    let is_encrypted = |name| archive.entry(find(&archive, name)).is_encrypted;
    assert!(!is_encrypted("plain"));
    assert!(is_encrypted("test1.bin") && is_encrypted("second"));
    assert_eq!(read(&archive, "plain"), b"plain");
    assert_eq!(
        read_with(&archive, "test1.bin", Some("first")).unwrap(),
        contents[0].1
    );
    assert_eq!(
        read_with(&archive, "second", Some("second")).unwrap(),
        b"another content"
    );
    for (name, password) in [("test1.bin", "second"), ("second", "first")] {
        let error = read_with(&archive, name, Some(password)).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{error}");
        // The user can enter the password of each file.
        check_password(&archive, password).unwrap();
    }
    let error = check_password(&archive, "third").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");

    // The right checksum of a file without a password proves nothing.
    let secret = Secret {
        has_check: false,
        ..first
    };
    let files = [files[0].clone(), solid[0].clone().encrypted(&secret)];
    let archive = open_data(&self::archive(&files, None), None).unwrap();
    let error = verify(&archive, "second").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");

    // A file without a password can need the content of an encrypted file.
    let files = [solid[0].clone().encrypted(&first), solid[1].clone()];
    let archive = open_data(&self::archive(&files, None), None).unwrap();
    let error = read_with(&archive, "test2.bin", None).unwrap_err();
    assert!(matches!(error, Error::PasswordRequired), "{error}");
    assert_eq!(
        read_with(&archive, "test2.bin", Some("first")).unwrap(),
        contents[1].1
    );
}

#[test]
fn rejects_a_wrong_password_for_rar_5() {
    for (files, _) in [stored_files(), solid_files()] {
        for secret in secrets() {
            let files = encrypt(&files[1..2], &secret);
            let visible = open_data(&archive(&files, None), None).unwrap();
            let name = &files[0].name;
            let error = read_with(&visible, name, None).unwrap_err();
            assert!(matches!(error, Error::PasswordRequired), "{error}");
            let data = archive(&files, Some(&secret));
            let hidden = open_data(&data, Some(secret.password)).unwrap();
            for password in ["Пароль", "пароль "] {
                let results = [
                    read_with(&visible, name, Some(password)).map(|_| ()),
                    verify(&visible, password).map(|_| ()),
                    open_data(&data, Some(password)).map(|_| ()),
                    verify(&hidden, password).map(|_| ()),
                ];
                for result in results {
                    let error = result.unwrap_err();
                    assert!(matches!(error, Error::WrongPassword), "{secret:?}: {error}");
                }
            }
        }
    }
}

#[test]
fn rejects_all_wrong_passwords_without_a_proof() {
    let secret = Secret {
        rounds: 0,
        has_check: false,
        ..Secret::new("password")
    };
    let files = encrypt(&solid_files().0[..1], &secret);
    let archive = open_data(&archive(&files, None), None).unwrap();
    // libarchive has different errors for random data.
    for number in 0..500 {
        let password = number.to_string();
        let error = read_with(&archive, "test1.bin", Some(&password)).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{password}: {error}");
    }
}

#[test]
fn finds_damaged_files_in_an_encrypted_archive() {
    let damaged = |archive: &Archive, password| {
        let result = verify(archive, password).unwrap();
        let damaged = result.damaged.into_iter().map(|item| item.path);
        (result.intact, damaged.collect::<Vec<_>>())
    };
    let secret = Secret::new("password");
    let (files, _) = stored_files();
    let mut files = encrypt(&files, &secret);
    // One file has wrong data, and another one has a size that no encrypted data has.
    files[2].data[3] ^= 1;
    files[3].data.pop();
    let visible = open_data(&archive(&files, None), None).unwrap();
    let names = ["16.bin".to_owned(), "47.bin".to_owned()];
    assert_eq!(damaged(&visible, "password"), (3, names.to_vec()));
    let hidden = open_data(&archive(&files, Some(&secret)), Some("password")).unwrap();
    assert_eq!(damaged(&hidden, "password"), (3, names.to_vec()));

    // The first file without an error proves a password without a check.
    let secret = Secret {
        has_check: false,
        ..secret
    };
    let mut files = encrypt(&stored_files().0, &secret);
    files[2].crc = Some(0);
    let visible = open_data(&archive(&files, None), None).unwrap();
    assert_eq!(damaged(&visible, "password"), (4, names[..1].to_vec()));

    // All files after a damaged one need its content.
    let mut files = encrypt(&solid_files().0, &Secret::new("password"));
    files[1].data[0] ^= 1;
    let solid = open_data(&archive(&files, None), None).unwrap();
    let names = ["test2.bin", "test3.bin", "test4.bin"].map(str::to_owned);
    assert_eq!(damaged(&solid, "password"), (1, names.to_vec()));
}

#[test]
fn lists_the_start_of_an_incomplete_encrypted_archive() {
    let secret = Secret::new("password");
    let (files, contents) = stored_files();
    let files = encrypt(&files, &secret);
    for names in [None, Some(&secret)] {
        let mut data = archive(&files, names);
        data.truncate(data.len() - 100_000);
        let archive = open_data(&data, Some("password")).unwrap();
        let damage = archive.damage().unwrap();
        assert!(damage.contains("ends too early"), "{damage}");
        assert_eq!(archive.entries().len(), files.len());
        let (name, content) = &contents[3];
        assert_eq!(
            read_with(&archive, name, Some("password")).unwrap(),
            *content
        );
        let error = read_with(&archive, "300000.bin", Some("password")).unwrap_err();
        assert!(matches!(error, Error::Damaged { .. }), "{error}");
    }

    // The first part of a file is missing.
    let parts = files[4].split(200_000);
    let parts = [vec![files[1].clone()], vec![parts[1].clone()]];
    let archive = open_parts(&volumes(&parts, None), None).unwrap();
    assert_eq!(paths(&archive), ["1.bin"]);
    assert!(archive.damage().unwrap().contains("the start of an item"));
}

#[test]
fn explains_an_unknown_encryption_of_rar() {
    let (files, _) = stored_files();
    let mut files = encrypt(&files[..2], &Secret::new("password"));
    // The bytes are the size, the type, the version, the flags, and the number of rounds.
    for (index, value) in [(2, 1), (4, 25)] {
        let old = std::mem::replace(&mut files[1].encryption[index], value);
        let error = open_data(&archive(&files, None), None).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{error}");
        assert!(
            error
                .to_string()
                .contains("does not support the encryption"),
            "{error}"
        );
        files[1].encryption[index] = old;
    }
    let names = header(4, 0, &[&[1, 0, 15], [7; 16].as_slice()].concat(), &[], None);
    let data = [b"Rar!\x1a\x07\x01\x00", names.as_slice(), &[1; 64]].concat();
    let error = open_data(&data, None).unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)), "{error}");
}

#[test]
fn reads_an_encrypted_archive_in_other_files() {
    let secret = Secret::new("password");
    let (files, contents) = stored_files();
    let data = archive(&encrypt(&files, &secret), Some(&secret));
    let folder = folder();
    // The program contains the signature of an archive, too.
    let program = [
        b"MZ".as_slice(),
        &[0; 3000],
        b"Rar!\x1a\x07\x01\x00",
        &[1; 50],
    ]
    .concat();
    let path = folder.path().join("program.exe");
    fs::write(&path, [program, data.clone()].concat()).unwrap();
    assert_contents(
        &open_with(&path, Some("password")).unwrap(),
        "password",
        &contents,
    );
    // Another program split the archive.
    for (index, part) in data.chunks(100_001).enumerate() {
        let name = format!("a.rar.{:03}", index + 1);
        fs::write(folder.path().join(name), part).unwrap();
    }
    let archive = open_with(&folder.path().join("a.rar.002"), Some("password")).unwrap();
    assert_contents(&archive, "password", &contents);
}

#[test]
fn reads_the_links_of_an_encrypted_archive() {
    let secret = Secret::new("password");
    for fixture_name in ["rar5-links.rar", "rar5-hard-link.rar"] {
        let files: Vec<File> = File::from_fixture(fixture_name)
            .into_iter()
            .map(|file| match file.data.len() {
                0 => file,
                _ => file.encrypted(&secret),
            })
            .collect();
        let archive = open_data(&archive(&files, Some(&secret)), Some("password")).unwrap();
        let found = extract_with_password(&archive, folder().path(), Some("password"));
        assert_eq!(found.unwrap(), extract_fixture(fixture_name));
        assert!(verify(&archive, "password").unwrap().is_intact());
    }

    // The record describes the copy of a file instead of another name.
    let mut files = File::from_fixture("rar5-hard-link.rar");
    files[0] = files[0].clone().encrypted(&secret);
    assert_eq!(files[1].records[..3], [0x0c, 5, 4]);
    files[1].records[2] = 5;
    let archive = open_data(&archive(&files, None), None).unwrap();
    let found = extract_with_password(&archive, folder().path(), Some("password")).unwrap();
    assert_eq!(found, extract_fixture("rar5-hard-link.rar"));
}

#[test]
fn damaged_bytes_in_an_encrypted_archive_cause_no_panic() {
    let secret = Secret {
        rounds: 0,
        has_check: false,
        ..Secret::new("password")
    };
    let (files, _) = solid_files();
    let parts: Vec<Vec<File>> = encrypt(&files[..2], &secret)
        .iter()
        .flat_map(|file| file.split(200))
        .map(|file| vec![file])
        .collect();
    let folder = folder();
    let write = |index: usize, data: &[u8]| {
        fs::write(folder.path().join(format!("a.part{}.rar", index + 1)), data).unwrap();
    };
    let check = || {
        let path = folder.path().join("a.part1.rar");
        if let Ok(archive) = open_with(&path, Some("password")) {
            let _ = verify(&archive, "password");
        }
    };
    for names in [None, Some(&secret)] {
        let parts = volumes(&parts, names);
        for (index, part) in parts.iter().enumerate() {
            write(index, part);
        }
        for (index, part) in parts.iter().enumerate() {
            for position in (0..part.len()).step_by(3) {
                let mut damaged = part.clone();
                damaged[position] ^= 0x41;
                write(index, &damaged);
                check();
                write(index, &part[..position]);
                check();
            }
            write(index, part);
        }
    }
}

/// Returns the number of files without an error, and the paths of the damaged files.
fn damaged(archive: &Archive, password: Option<&str>) -> (usize, Vec<String>) {
    let result = archive.verify(password, &Control::default()).unwrap();
    let damaged = result.damaged.into_iter().map(|item| item.path);
    (result.intact, damaged.collect())
}

fn check_password(archive: &Archive, password: &str) -> Result<(), Error> {
    archive.check_password(password, &Control::default())
}

/// Returns a secret without the bytes that prove the password.
fn unproven(password: &'static str) -> Secret {
    Secret {
        has_check: false,
        ..Secret::new(password)
    }
}

#[test]
fn a_damaged_file_does_not_reject_the_right_password() {
    let secret = unproven("password");
    let (solid, contents) = solid_files();
    let good = File::stored("good.bin", &noise(20_000));
    let mut stored = File::stored("bad.bin", &noise(20));
    stored.data[3] ^= 1;
    // The damaged file is the smallest one, and the first one.
    let mut compressed = solid[0].clone().encrypted(&secret);
    compressed.data[100..200].fill(0);
    let bad_files = [stored.encrypted(&secret), compressed];
    let good = good.encrypted(&secret);
    for bad in bad_files {
        let name = bad.name.clone();
        let opened = open_data(&archive(&[bad, good.clone()], None), None).unwrap();
        check_password(&opened, "password").unwrap();
        assert_eq!(
            damaged(&opened, Some("password")),
            (1, vec![name.clone()]),
            "{name}"
        );
        let error = read_with(&opened, &name, Some("password")).unwrap_err();
        assert!(matches!(error, Error::Damaged { .. }), "{error}");
        assert!(read_with(&opened, "good.bin", Some("password")).is_ok());
        for result in [
            check_password(&opened, "Password"),
            verify(&opened, "Password").map(|_| ()),
            read_with(&opened, &name, Some("Password")).map(|_| ()),
        ] {
            let error = result.unwrap_err();
            assert!(matches!(error, Error::WrongPassword), "{name}: {error}");
        }
    }

    // A later file of a solid archive needs the files before it.
    let mut files = encrypt(&solid, &secret);
    files[2].crc = Some(0);
    let opened = open_data(&archive(&files, None), None).unwrap();
    check_password(&opened, "password").unwrap();
    let error = read_with(&opened, "test3.bin", Some("password")).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error}");
    let found = read_with(&opened, "test4.bin", Some("password")).unwrap();
    assert_eq!(found, contents[3].1);

    // RAR 4 never has bytes that prove the password.
    let mut blocks = Rar4Block::from_fixture("rar4-encrypted.rar");
    let file = blocks.iter_mut().find(|block| block.is_file()).unwrap();
    file.data[0] ^= 1;
    let opened = open_data(&rar4(&blocks, false), None).unwrap();
    check_password(&opened, "12345678").unwrap();
    assert_eq!(damaged(&opened, Some("12345678")).0, 1);
    let error = verify(&opened, "1234567").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");
}

#[test]
fn the_search_for_a_proof_has_a_limit() {
    let secret = Secret {
        rounds: 0,
        ..unproven("password")
    };
    let check = |count: usize| {
        let mut files: Vec<File> = (0..count)
            .map(|index| File::stored(&format!("{index}.bin"), &noise(20)))
            .map(|file| file.encrypted(&secret))
            .collect();
        for file in &mut files {
            file.crc = Some(0);
        }
        files.push(File::stored("good.bin", &noise(200)).encrypted(&secret));
        let opened = open_data(&archive(&files, None), None).unwrap();
        check_password(&opened, "password")
    };
    check(15).unwrap();
    let error = check(16).unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");

    let file = File::stored("a", b"data").encrypted(&secret);
    let opened = open_data(&archive(&[file], None), None).unwrap();
    let control = Control::default();
    control.cancel();
    let error = opened.check_password("password", &control).unwrap_err();
    assert!(matches!(error, Error::Canceled), "{error}");
}

#[test]
fn the_start_of_a_file_needs_the_right_password() {
    let content = noise(100_000);
    let secret = unproven("password");
    let file = File::stored("a.bin", &content).encrypted(&secret);
    let opened = open_data(&archive(&[file], None), None).unwrap();
    let start = |password| {
        let id = find(&opened, "a.bin");
        opened.read(id, 1000, Some(password), &Control::default())
    };
    let error = start("Password").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");
    let found = start("password").unwrap();
    assert_eq!(found.data, content[..1000]);
    assert!(!found.is_complete);
    let error = check_password(&opened, "Password").unwrap_err();
    assert!(matches!(error, Error::WrongPassword), "{error}");
}

#[test]
fn a_file_of_rar_4_can_have_another_password() {
    let mut blocks = Rar4Block::from_fixture("rar4-encrypted.rar");
    let plain = Rar4Block::from_fixture("rar4.rar");
    let mut other = plain.into_iter().find(Rar4Block::is_file).unwrap();
    other.set_encrypted(encrypt_rar4(&other.data));
    let last = blocks.iter().rposition(Rar4Block::is_file).unwrap();
    blocks.insert(last + 1, other);
    let opened = open_data(&rar4(&blocks, false), None).unwrap();
    let results = [("12345678", 2, "test.txt"), (RAR4_PASSWORD, 1, "bar.txt")];
    for (password, intact, path) in results {
        check_password(&opened, password).unwrap();
        let result = verify(&opened, password).unwrap();
        assert_eq!(result.intact, intact);
        let item = result.damaged.iter().find(|item| item.path == path);
        let reason = &item.unwrap().reason;
        assert!(
            reason.ends_with(", or the file has another password"),
            "{reason}"
        );
    }
    assert!(read_with(&opened, "test.txt", Some(RAR4_PASSWORD)).is_ok());

    // The start of the file is random data without its own password.
    let start = |password| {
        let id = find(&opened, "test.txt");
        opened.read(id, 5, Some(password), &Control::default())
    };
    assert_eq!(start(RAR4_PASSWORD).unwrap().data, b"test ");
    let error = start("12345678").unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error}");
}

#[test]
fn a_compression_without_support_does_not_reject_the_password() {
    /// A method that no version of RAR uses.
    const UNKNOWN_METHOD: u8 = 0x36;
    let mut blocks = Rar4Block::from_fixture("rar4-encrypted.rar");
    for block in blocks.iter_mut().filter(|block| block.is_file()) {
        block.fields[18] = UNKNOWN_METHOD;
    }
    let opened = open_data(&rar4(&blocks, false), None).unwrap();
    let error = check_password(&opened, "12345678").unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)), "{error}");
}

#[test]
fn the_copy_of_a_file_is_an_independent_file() {
    let (later, latest) = (MODIFIED + 100, MODIFIED + 200);
    let mut files = [
        File::stored("a.txt", b"content").with_time(MODIFIED),
        File::link("copy.txt", 5, b"a.txt").with_time(later),
        File::link("name.txt", 4, b"a.txt").with_time(MODIFIED),
        // The second name of a copy belongs to the copy.
        File::link("copy name.txt", 4, b"copy.txt").with_time(later),
        File::link("second copy.txt", 5, b"copy.txt").with_time(latest),
    ];
    for (file, mode) in files.iter_mut().zip([0o644, 0o755, 0o644, 0o755, 0o600]) {
        file.attributes = 0o100_000 | mode;
    }
    let secret = Secret::new("password");
    let mut encrypted = files.to_vec();
    encrypted[0] = encrypted[0].clone().encrypted(&secret);
    for files in [files.to_vec(), encrypted] {
        let opened = open_data(&archive(&files, None), None).unwrap();
        let kind = |name| opened.entry(find(&opened, name)).kind;
        assert_eq!(kind("copy.txt"), EntryKind::Copy);
        assert_eq!(kind("name.txt"), EntryKind::HardLink);
        assert_eq!(kind("copy name.txt"), EntryKind::HardLink);
        assert_eq!(damaged(&opened, Some("password")), (1, vec![]));
        let found = read_with(&opened, "second copy.txt", Some("password"));
        assert_eq!(found.unwrap(), b"content");

        let folder = folder();
        extract_with_password(&opened, folder.path(), Some("password")).unwrap();
        let file = |name: &str| {
            let path = folder.path().join("a").join(name);
            assert_eq!(fs::read(&path).unwrap(), b"content", "{name}");
            let metadata = fs::metadata(path).unwrap();
            (metadata.ino(), metadata.mtime(), metadata.mode() & 0o777)
        };
        let (original, copy) = (file("a.txt"), file("copy.txt"));
        let second = file("second copy.txt");
        assert_eq!(file("name.txt"), original);
        assert_eq!(file("copy name.txt"), copy);
        assert_ne!(original.0, copy.0);
        assert!(second.0 != original.0 && second.0 != copy.0);
        assert_eq!((original.1, original.2), (MODIFIED.into(), 0o644));
        assert_eq!((copy.1, copy.2), (later.into(), 0o755));
        assert_eq!((second.1, second.2), (latest.into(), 0o600));
    }
}

#[test]
fn the_times_of_a_link_do_not_hide_its_target() {
    let long = "folder/".repeat(30) + "a.txt";
    for target in ["a.txt", &long] {
        // All times with and without nanoseconds, and the times of Windows.
        for (flags, size) in [(0x13, 4), (0x1b, 4), (0x1f, 4), (0x0f, 4), (0x0e, 8)] {
            let flags: u8 = flags;
            let count = (flags & 0x0e).count_ones() as usize;
            let mut fields = vec![flags];
            for _ in 0..count {
                match size {
                    4 => fields.extend(MODIFIED.to_le_bytes()),
                    _ => fields.extend(133_444_736_000_000_000_u64.to_le_bytes()),
                }
            }
            if flags & 0x10 != 0 {
                fields.extend([123_456_789_u32.to_le_bytes(); 4][..count].concat());
            }
            let time = record(3, &fields);
            let item = |name: &str, kind| {
                let mut file = File::link(name, kind, target.as_bytes());
                file.records = [time.clone(), file.records].concat();
                file
            };
            let files = [
                File::stored(target, b"hello"),
                item("hard", 4),
                item("copy", 5),
                item("link", 1),
                File::stored("last", b"world"),
            ];
            let opened = open_data(&archive(&files, None), None).unwrap();
            assert_eq!(opened.damage(), None);
            let entry = |name| opened.entry(find(&opened, name));
            assert_eq!(entry("hard").kind, EntryKind::HardLink, "{flags:#x}");
            assert_eq!(entry("link").link_target.as_deref(), Some(target));
            for name in ["hard", "copy", "link"] {
                let modified = entry(name).modified.unwrap();
                assert_eq!(modified.as_second(), i64::from(MODIFIED), "{flags:#x}");
            }
            let found = extract(&opened, folder().path());
            assert!(found.unwrap().refused.is_empty());
            for name in ["hard", "copy"] {
                assert_eq!(read(&opened, name), b"hello");
            }
            assert_eq!(read(&opened, "last"), b"world");
        }
    }
}

#[test]
fn a_link_without_a_readable_target_is_damaged() {
    for kind in [1, 4, 5] {
        let files = [
            File::stored("a.txt", b"hello"),
            File::link("b.txt", kind, b"\xff\xfe"),
        ];
        let opened = open_data(&archive(&files, None), None).unwrap();
        let entry = opened.entry(find(&opened, "b.txt"));
        if entry.kind == EntryKind::File {
            assert_eq!(damaged(&opened, None), (1, vec!["b.txt".to_owned()]));
        } else {
            assert!(entry.refusal.is_some() || entry.link_target.is_some());
        }
    }
}

#[test]
fn a_part_can_have_no_end_header() {
    let secret = Secret::new("password");
    let (files, contents) = stored_files();
    let files = encrypt(&files[1..4], &secret);
    let parts: Vec<Vec<File>> = files.into_iter().map(|file| vec![file]).collect();
    let end = header(5, 0, &[1], &[], None);
    let parts: Vec<Vec<u8>> = volumes(&parts, None)
        .into_iter()
        .map(|part| part.strip_suffix(end.as_slice()).unwrap_or(&part).to_vec())
        .collect();
    let opened = open_parts(&parts, None).unwrap();
    assert_contents(&opened, "password", &contents[1..4].to_vec());
}

#[test]
fn a_header_across_two_parts_is_damaged() {
    const SIGNATURE: &str = "Rar!\x1a\x07\x01\0";
    let secret = Secret::new("password");
    // The second part starts inside the name of a file.
    let files = [
        File::stored("a", b"data").encrypted(&secret),
        File::stored(&format!("b{SIGNATURE}c"), b"more").encrypted(&secret),
    ];
    let data = archive(&files, None);
    let position = data
        .windows(8)
        .rposition(|part| part == SIGNATURE.as_bytes());
    let (first, second) = data.split_at(position.unwrap());
    let opened = open_parts(&[first.to_vec(), second.to_vec()], None).unwrap();
    let damage = opened.damage().unwrap();
    assert!(damage.contains("ends too early"), "{damage}");
    let _ = verify(&opened, "password");
    assert_eq!(read_with(&opened, "a", Some("password")).unwrap(), b"data");
}

#[test]
fn reads_a_solid_group_with_an_unusual_start() {
    let (mut files, contents) = solid_files();
    files[0].compression |= 0x40;
    for first in [File::stored("empty", b""), File::stored("stored", b"data")] {
        let content = (first.name.clone(), first.data.clone());
        let files = [&[first], files.as_slice()].concat();
        let contents = [&[content], contents.as_slice()].concat();
        let secret = Secret::new("password");
        for files in [files.clone(), encrypt(&files, &secret)] {
            let opened = open_data(&archive(&files, None), None).unwrap();
            assert_contents(&opened, "password", &contents);
        }
    }
}

#[test]
fn the_last_block_of_a_solid_file_can_be_empty() {
    /// The flag of the last block. It is also a part of the checksum.
    const LAST: u8 = 0x40;
    let (mut files, contents) = solid_files();
    for file in &mut files {
        file.data[0] ^= LAST;
        file.data[1] ^= LAST;
        file.data.extend([LAST, 0x5a ^ LAST, 0]);
    }
    let secret = Secret::new("password");
    for files in [files.clone(), encrypt(&files, &secret)] {
        let opened = open_data(&archive(&files, None), None).unwrap();
        assert_contents(&opened, "password", &contents);
    }
}

#[test]
fn an_empty_file_needs_no_password() {
    for secret in secrets() {
        let files = [
            File::stored("empty", b"").encrypted(&secret),
            File::stored("plain", b"data"),
        ];
        let opened = open_data(&archive(&files, None), None).unwrap();
        assert!(!opened.is_encrypted());
        assert_eq!(read_with(&opened, "empty", None).unwrap(), b"");
        assert_eq!(damaged(&opened, None), (2, vec![]));
    }
}

/// The archives of `script/fetch-rar-archives`. RAR created them. CI downloads them.
fn archives_of_other_projects() -> PathBuf {
    std::env::var_os("VALISE_RAR_ARCHIVES").unwrap().into()
}

#[test]
#[ignore = "needs the folder VALISE_RAR_ARCHIVES with the files of script/fetch-rar-archives"]
fn reads_the_archives_of_other_projects() {
    let problem = |path: &Path| {
        let archive = open_with(path, None).map_err(|error| error.to_string())?;
        if let Some(damage) = archive.damage() {
            return Err(damage.to_owned());
        }
        match archive.verify(None, &Control::default()) {
            Ok(result) if result.is_intact() && result.intact > 0 => Ok(()),
            Ok(result) => Err(format!("{result:?}")),
            Err(error) => Err(error.to_string()),
        }
    };
    let files = fs::read_dir(archives_of_other_projects().join("plain")).unwrap();
    // Each part of a split archive opens the whole archive.
    let mut results: Vec<(PathBuf, Result<(), String>)> = files
        .map(|file| file.unwrap().path())
        .map(|path| (path.clone(), problem(&path)))
        .collect();
    assert!(!results.is_empty());
    results.retain(|(_, result)| result.is_err());
    assert!(results.is_empty(), "{results:#?}");
}

#[test]
#[ignore = "needs the folder VALISE_RAR_ARCHIVES with the files of script/fetch-rar-archives"]
fn reads_the_encrypted_archives_of_other_projects_but_no_solid_rar4() {
    let folder = archives_of_other_projects();
    let path = |name: &str| folder.join(format!("{name}.rar"));
    let assert_hidden = |name: &str| {
        let error = open_with(&path(name), None).unwrap_err();
        assert!(matches!(error, Error::PasswordRequired), "{name}: {error}");
        let error = open_with(&path(name), Some("passwort")).unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{name}: {error}");
        open_with(&path(name), Some("password")).unwrap()
    };
    let assert_visible = |name: &str| {
        let archive = open(&path(name));
        let error = verify(&archive, "passwort").unwrap_err();
        assert!(matches!(error, Error::WrongPassword), "{name}: {error}");
        archive
    };

    let content = |name: &str| format!("This is from {name}").into_bytes();
    let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
    let contents = names.map(|name| (name.to_owned(), content(name))).to_vec();
    for version in ["rar4", "rar5"] {
        let archive = assert_visible(&format!("test_read_format_{version}_encrypted"));
        assert_eq!(paths(&archive), names);
        for (name, password) in
            names
                .into_iter()
                .zip([None, Some("password"), None, Some("password2")])
        {
            let is_encrypted = archive.entry(find(&archive, name)).is_encrypted;
            assert_eq!(is_encrypted, password.is_some(), "{name}");
            assert_eq!(read_with(&archive, name, password).unwrap(), content(name));
        }
        let archive = assert_hidden(&format!("test_read_format_{version}_encrypted_filenames"));
        assert_contents(&archive, "password", &contents);
    }
    let archive = assert_visible("test_read_format_rar5_solid_encrypted");
    assert_contents(&archive, "password", &contents);
    let archive = assert_hidden("test_read_format_rar5_solid_encrypted_filenames");
    assert_contents(&archive, "password", &contents);
    // libarchive cannot read the solid archives of RAR 4.
    for name in ["test_read_format_rar4_solid_encrypted", "unicode"] {
        let error = open_with(&path(name), None).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{name}: {error}");
    }

    // The checksums of both files are equal.
    for archive in [
        assert_visible("rar5-psw"),
        assert_visible("rar5-psw-blake"),
        assert_hidden("rar5-hpsw"),
    ] {
        let data = read_with(&archive, "stest1.txt", Some("password")).unwrap();
        assert_eq!(data.len(), 2048);
        let contents = ["stest1.txt", "stest2.txt"].map(|name| (name.to_owned(), data.clone()));
        assert_contents(&archive, "password", &contents.to_vec());
    }
    let contents = ["file1.txt", "file2.txt"].map(|name| (name.to_owned(), Vec::new()));
    for archive in [
        open(&path("rar3-comment-psw")),
        assert_hidden("rar3-comment-hpsw"),
    ] {
        assert_contents(&archive, "password", &contents.to_vec());
    }
}
