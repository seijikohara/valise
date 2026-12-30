//! The files of an archive. A split archive has more than one.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use crate::{Control, Error};

/// The files of an archive in the order of their content.
#[derive(Clone, Debug)]
pub(crate) struct Volumes {
    parts: Vec<Part>,
    /// Whether the parts belong to the split format of ZIP (".z01").
    pub is_split_zip: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Part {
    path: PathBuf,
    length: u64,
    modified: Option<SystemTime>,
}

impl Part {
    fn new(path: PathBuf) -> Result<Self, Error> {
        let metadata = path.metadata().map_err(Error::file(&path))?;
        // A pipe would block the reader.
        if !metadata.is_file() {
            return Err(Error::NotAnArchive(path));
        }
        Ok(Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
            path,
        })
    }
}

impl Volumes {
    /// Finds all files of the archive. `path` can be any part of it.
    pub fn find(path: &Path) -> Result<Self, Error> {
        let sequence = Sequence::of(path, |path| path.exists());
        let paths = match &sequence {
            Some(sequence) => sequence.paths(|path| path.exists())?,
            None => vec![path.to_owned()],
        };
        Ok(Self {
            parts: paths.into_iter().map(Part::new).collect::<Result<_, _>>()?,
            is_split_zip: matches!(sequence, Some(Sequence::Zip { .. })),
        })
    }

    /// Returns the path of the first file.
    pub fn first(&self) -> &Path {
        &self.parts[0].path
    }

    /// Returns the paths of all files in the order of their content.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.parts.iter().map(|part| part.path.as_path())
    }

    /// Returns the size of all files in bytes.
    pub fn length(&self) -> u64 {
        self.parts.iter().map(|part| part.length).sum()
    }

    /// Returns the position of the first byte of each part.
    pub fn starts(&self) -> Vec<u64> {
        let mut position = 0;
        self.parts
            .iter()
            .map(|part| {
                let start = position;
                position += part.length;
                start
            })
            .collect()
    }

    /// Returns an error if another program changed a file since the creation of
    /// this value.
    pub fn check_unchanged(&self) -> Result<(), Error> {
        for part in &self.parts {
            if Part::new(part.path.clone())? != *part {
                return Err(Error::Changed(part.path.clone()));
            }
        }
        Ok(())
    }

    /// Starts to read the content of all files as one stream.
    pub fn reader(&self, control: &Control) -> VolumeReader {
        VolumeReader {
            parts: self.parts.clone(),
            control: control.clone(),
            position: 0,
            open: None,
            progress: Arc::default(),
        }
    }

    /// Turns an error of a [`VolumeReader`] into an error of this crate.
    pub fn read_error(&self, control: &Control, error: io::Error) -> Error {
        if control.is_canceled() {
            Error::Canceled
        } else if error.raw_os_error().is_some() {
            Error::File {
                path: self.first().to_owned(),
                source: error,
            }
        } else if error.kind() == io::ErrorKind::UnexpectedEof {
            Error::damaged("the archive ends too early")
        } else {
            Error::damaged(error.to_string())
        }
    }
}

/// A rule for the names of the parts.
#[derive(Debug, PartialEq, Eq)]
enum Sequence {
    /// "a.7z.001", "a.7z.002". `stem` is "a.7z".
    Numbers { stem: PathBuf, opened: usize },
    /// "a.part1.rar", "a.part2.rar". `stem` is "a.part".
    RarParts {
        stem: PathBuf,
        width: usize,
        extension: String,
        opened: usize,
    },
    /// "a.rar", "a.r00", "a.r01". `stem` is "a".
    OldRar { stem: PathBuf, extension: String },
    /// "a.z01", "a.z02", "a.zip". `stem` is "a".
    Zip { stem: PathBuf, extension: String },
}

/// The largest number of parts. It limits the search if a file system reports
/// that every file exists.
const MAXIMUM_PARTS: usize = 9999;

impl Sequence {
    /// Finds the rule for a path.
    fn of(path: &Path, exists: impl Fn(&Path) -> bool) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        let stem = path.with_extension("");
        let number = |digits: &str| -> Option<usize> {
            let is_number = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
            is_number.then(|| digits.parse().ok())?
        };
        if extension.len() == 3
            && let Some(opened) = number(extension)
        {
            return Some(Self::Numbers { stem, opened });
        }
        let lowercase = extension.to_ascii_lowercase();
        match lowercase.as_str() {
            "rar" => {
                let name = stem.file_name()?.to_str()?;
                let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
                let (prefix, digits) = name.split_at(name.len() - digits);
                if prefix.to_ascii_lowercase().ends_with(".part")
                    && let Some(opened) = number(digits)
                {
                    return Some(Self::RarParts {
                        stem: path.with_file_name(prefix),
                        width: digits.len(),
                        extension: extension.to_owned(),
                        opened,
                    });
                }
                let sequence = Self::OldRar {
                    stem,
                    extension: extension.to_owned(),
                };
                exists(&sequence.path(2)).then_some(sequence)
            }
            "zip" => {
                let sequence = Self::Zip {
                    stem,
                    extension: extension.to_owned(),
                };
                exists(&sequence.path(1)).then_some(sequence)
            }
            _ => {
                let (letter, digits) = lowercase.split_at_checked(1)?;
                number(digits).filter(|_| digits.len() == 2)?;
                let is_uppercase = extension.starts_with(|c: char| c.is_ascii_uppercase());
                let last = |name: &str| match is_uppercase {
                    true => name.to_ascii_uppercase(),
                    false => name.to_owned(),
                };
                match letter {
                    "z" => Some(Self::Zip {
                        stem,
                        extension: last("zip"),
                    }),
                    "r" => Some(Self::OldRar {
                        stem,
                        extension: last("rar"),
                    }),
                    _ => None,
                }
            }
        }
    }

    /// Returns the path of a part. The first part has the number 1.
    fn path(&self, number: usize) -> PathBuf {
        let with_ending = |stem: &Path, ending: String| {
            let mut path = stem.as_os_str().to_owned();
            path.push(ending);
            PathBuf::from(path)
        };
        let letter = |extension: &str, letter: u8| {
            if extension.starts_with(|c: char| c.is_ascii_uppercase()) {
                char::from(letter.to_ascii_uppercase())
            } else {
                char::from(letter)
            }
        };
        match self {
            Self::Numbers { stem, .. } => with_ending(stem, format!(".{number:03}")),
            Self::RarParts {
                stem,
                width,
                extension,
                ..
            } => with_ending(stem, format!("{number:0width$}.{extension}")),
            Self::OldRar { stem, extension } if number == 1 => {
                with_ending(stem, format!(".{extension}"))
            }
            Self::OldRar { stem, extension } => {
                // "s00" follows "r99".
                let index = number - 2;
                let step = u8::try_from(index / 100)
                    .unwrap_or(u8::MAX)
                    .min(b'z' - b'r');
                let first = letter(extension, b'r' + step);
                with_ending(stem, format!(".{first}{:02}", index % 100))
            }
            Self::Zip { stem, extension } => {
                let first = letter(extension, b'z');
                with_ending(stem, format!(".{first}{number:02}"))
            }
        }
    }

    /// Returns the paths of all parts in the order of their content.
    fn paths(&self, exists: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>, Error> {
        let mut paths: Vec<PathBuf> = (1..=MAXIMUM_PARTS)
            .map(|number| self.path(number))
            .take_while(|path| exists(path))
            .collect();
        let next = paths.len() + 1;
        let opened = match self {
            Self::Numbers { opened, .. } | Self::RarParts { opened, .. } => *opened,
            Self::OldRar { .. } | Self::Zip { .. } => 1,
        };
        // A later part proves that this one is missing. The archive itself can
        // still tell that more parts are necessary.
        if paths.is_empty() || opened >= next || exists(&self.path(next + 1)) {
            return Err(Error::MissingPart(self.path(next)));
        }
        if let Self::Zip { stem, extension } = self {
            let mut last = stem.as_os_str().to_owned();
            last.push(format!(".{extension}"));
            let last = PathBuf::from(last);
            if !exists(&last) {
                return Err(Error::MissingPart(last));
            }
            paths.push(last);
        }
        Ok(paths)
    }
}

/// Reads the parts of an archive as one stream.
#[derive(Debug)]
pub(crate) struct VolumeReader {
    parts: Vec<Part>,
    control: Control,
    position: u64,
    /// The index of the open part, the file, and the position in the file.
    open: Option<(usize, File, u64)>,
    progress: Arc<AtomicU64>,
}

impl VolumeReader {
    /// Returns a counter with the current position.
    pub fn progress(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.progress)
    }

    /// Returns the part at the current position, and the position in the part.
    fn locate(&self) -> Option<(usize, u64)> {
        let mut offset = self.position;
        for (index, part) in self.parts.iter().enumerate() {
            if offset < part.length {
                return Some((index, offset));
            }
            offset -= part.length;
        }
        None
    }
}

impl Read for VolumeReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.control.is_canceled() {
            return Err(io::Error::other(Error::Canceled));
        }
        let Some((index, offset)) = self.locate() else {
            return Ok(0);
        };
        let is_open = matches!(self.open, Some((open, _, _)) if open == index);
        if !is_open {
            self.open = Some((index, File::open(&self.parts[index].path)?, 0));
        }
        let (_, file, position) = self.open.as_mut().expect("the part is open");
        if *position != offset {
            file.seek(SeekFrom::Start(offset))?;
            *position = offset;
        }
        let rest = self.parts[index].length - offset;
        let limit = usize::try_from(rest)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let count = file.read(&mut buffer[..limit])?;
        if count == 0 && limit > 0 {
            // Another program made the file shorter.
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        *position += count as u64;
        self.position += count as u64;
        self.progress.store(self.position, Ordering::Relaxed);
        Ok(count)
    }
}

impl Seek for VolumeReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let position = match position {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => {
                let length: u64 = self.parts.iter().map(|part| part.length).sum();
                length.checked_add_signed(offset)
            }
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

/// Returns the name of an archive without the extensions, such as "a" for
/// "a.tar.gz" and for "a.part1.rar".
pub(crate) fn stem(path: &Path) -> String {
    /// The extensions that can stand before the last one.
    const INNER: [&str; 5] = [".tar", ".7z", ".zip", ".rar", ".cpio"];
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut stem = Path::new(&*name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let lowercase = stem.to_ascii_lowercase();
    let part = lowercase
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .strip_suffix(".part")
        .filter(|_| lowercase.ends_with(|c: char| c.is_ascii_digit()));
    let shorter = part.or_else(|| {
        INNER
            .iter()
            .find_map(|extension| lowercase.strip_suffix(extension))
    });
    if let Some(shorter) = shorter.filter(|shorter| !shorter.is_empty()) {
        stem.truncate(shorter.len());
    }
    stem
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn find(path: &str, existing: &[&str]) -> Result<Vec<String>, String> {
        let exists = |path: &Path| existing.contains(&path.to_str().unwrap());
        let names = |paths: Vec<PathBuf>| {
            paths
                .into_iter()
                .map(|path| path.to_str().unwrap().to_owned())
                .collect()
        };
        match Sequence::of(Path::new(path), exists) {
            None => Ok(vec![path.to_owned()]),
            Some(sequence) => match sequence.paths(exists) {
                Ok(paths) => Ok(names(paths)),
                Err(Error::MissingPart(path)) => Err(path.to_str().unwrap().to_owned()),
                Err(error) => panic!("{error}"),
            },
        }
    }

    fn assert_found(path: &str, expected: &[&str]) {
        let expected: Vec<String> = expected.iter().map(|&name| name.to_owned()).collect();
        let existing: Vec<&str> = expected.iter().map(String::as_str).collect();
        assert_eq!(find(path, &existing), Ok(expected.clone()), "{path}");
    }

    #[test]
    fn a_normal_archive_has_one_file() {
        for path in [
            "a.zip",
            "a.rar",
            "a.tar.gz",
            "a",
            "a.z",
            "a.mp3",
            "a.part.rar",
        ] {
            assert_found(path, &[path]);
        }
    }

    #[test]
    fn any_part_leads_to_all_parts() {
        for opened in ["d/a.7z.001", "d/a.7z.002", "d/a.7z.003"] {
            assert_found(opened, &["d/a.7z.001", "d/a.7z.002", "d/a.7z.003"]);
        }
        for opened in ["a.part1.rar", "a.part2.rar"] {
            assert_found(opened, &["a.part1.rar", "a.part2.rar"]);
        }
        assert_found("a.part01.rar", &["a.part01.rar", "a.part02.rar"]);
        for opened in ["a.rar", "a.r00", "a.r01"] {
            assert_found(opened, &["a.rar", "a.r00", "a.r01"]);
        }
        for opened in ["a.zip", "a.z01", "a.z02"] {
            assert_found(opened, &["a.z01", "a.z02", "a.zip"]);
        }
        assert_found("A.ZIP", &["A.Z01", "A.ZIP"]);
        assert_found("A.Z01", &["A.Z01", "A.ZIP"]);
    }

    #[test]
    fn the_letter_changes_after_one_hundred_old_parts() {
        let sequence = Sequence::of(Path::new("a.r00"), |_| true).unwrap();
        assert_eq!(sequence.path(101), Path::new("a.r99"));
        assert_eq!(sequence.path(102), Path::new("a.s00"));
    }

    #[test]
    fn names_the_missing_part() {
        assert_eq!(find("a.7z.002", &["a.7z.002"]), Err("a.7z.001".to_owned()));
        assert_eq!(
            find("a.7z.001", &["a.7z.001", "a.7z.003"]),
            Err("a.7z.002".to_owned())
        );
        assert_eq!(
            find("a.7z.005", &["a.7z.001", "a.7z.005"]),
            Err("a.7z.002".to_owned())
        );
        assert_eq!(find("a.z01", &["a.z01"]), Err("a.zip".to_owned()));
        assert_eq!(find("a.r00", &["a.r00"]), Err("a.rar".to_owned()));
    }

    #[test]
    fn reads_across_the_parts() {
        let folder = tempfile::tempdir().unwrap();
        for (name, content) in [("a.001", "abc"), ("a.002", ""), ("a.003", "defgh")] {
            fs::write(folder.path().join(name), content).unwrap();
        }
        let volumes = Volumes::find(&folder.path().join("a.002")).unwrap();
        assert_eq!(volumes.length(), 8);
        assert_eq!(volumes.starts(), [0, 3, 3]);
        let mut reader = volumes.reader(&Control::default());
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "abcdefgh");
        assert_eq!(reader.seek(SeekFrom::End(-6)).unwrap(), 2);
        let mut two = [0; 2];
        reader.read_exact(&mut two).unwrap();
        assert_eq!(&two, b"cd");
        assert!(reader.seek(SeekFrom::Current(-9)).is_err());
        assert_eq!(reader.seek(SeekFrom::Start(100)).unwrap(), 100);
        assert_eq!(reader.read(&mut two).unwrap(), 0);

        volumes.check_unchanged().unwrap();
        fs::write(folder.path().join("a.003"), "x").unwrap();
        assert!(matches!(volumes.check_unchanged(), Err(Error::Changed(_))));
    }

    #[test]
    fn removes_all_extensions() {
        for (name, expected) in [
            ("d/a.zip", "a"),
            ("a.tar.gz", "a"),
            ("a.b.TAR.XZ", "a.b"),
            ("a.part01.rar", "a"),
            ("a.7z.001", "a"),
            ("a.b.zip", "a.b"),
            ("a", "a"),
            (".tar.gz", ".tar"),
            ("写真.zip", "写真"),
        ] {
            assert_eq!(stem(Path::new(name)), expected, "{name}");
        }
    }
}
