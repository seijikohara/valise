//! Writes an archive into one or more files.

use std::{
    fs::{File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// The largest number of parts that Valise can read again.
const MAXIMUM_PARTS: u64 = 9999;

/// Returns the path of a part, such as "a.zip.001". The first part has the number
/// 1.
pub fn part_path(path: &Path, number: u64) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(format!(".{number:03}"));
    path.into()
}

/// Writes a stream into files of the same size. The last one can be smaller.
#[derive(Debug)]
pub struct PartWriter {
    path: PathBuf,
    part_size: u64,
    position: u64,
    /// The size of all parts.
    length: u64,
    /// The index of the open part, the file, and the position in the file.
    open: Option<(u64, File, u64)>,
}

impl PartWriter {
    /// Writes to `path`, or to the paths of the parts. `None` means that there is
    /// only one file.
    pub fn new(path: PathBuf, part_size: Option<u64>) -> Self {
        Self {
            path,
            part_size: part_size.unwrap_or(u64::MAX),
            position: 0,
            length: 0,
            open: None,
        }
    }

    /// Returns the paths of all files. An archive that needs only one file has its
    /// normal name.
    pub fn finish(mut self) -> io::Result<Vec<PathBuf>> {
        self.open = None;
        let count = self.length.div_ceil(self.part_size).max(1);
        if count == 1 {
            std::fs::rename(part_path(&self.path, 1), &self.path)?;
            return Ok(vec![self.path]);
        }
        Ok((1..=count)
            .map(|number| part_path(&self.path, number))
            .collect())
    }
}

impl Write for PartWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let index = self.position / self.part_size;
        let offset = self.position % self.part_size;
        if index >= MAXIMUM_PARTS {
            return Err(io::Error::other(
                "the archive needs too many parts. Select a larger part size",
            ));
        }
        if !matches!(self.open, Some((open, _, _)) if open == index) {
            let path = part_path(&self.path, index + 1);
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            self.open = Some((index, file, 0));
        }
        let (_, file, position) = self.open.as_mut().expect("the part is open");
        if *position != offset {
            file.seek(SeekFrom::Start(offset))?;
            *position = offset;
        }
        let limit = usize::try_from(self.part_size - offset)
            .unwrap_or(usize::MAX)
            .min(data.len());
        let count = file.write(&data[..limit])?;
        *position += count as u64;
        self.position += count as u64;
        self.length = self.length.max(self.position);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for PartWriter {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let position = match position {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write(part_size: Option<u64>, data: &[u8]) -> (tempfile::TempDir, Vec<(String, Vec<u8>)>) {
        let folder = tempfile::tempdir().unwrap();
        let mut writer = PartWriter::new(folder.path().join("a.7z"), part_size);
        // The formats write the start again at the end.
        writer.write_all(&vec![0; data.len()]).unwrap();
        writer.rewind().unwrap();
        writer.write_all(data).unwrap();
        assert_eq!(writer.seek(SeekFrom::End(0)).unwrap(), data.len() as u64);
        let files = writer
            .finish()
            .unwrap()
            .into_iter()
            .map(|path| {
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                (name, fs::read(path).unwrap())
            })
            .collect();
        (folder, files)
    }

    #[test]
    fn splits_the_stream() {
        let file = |name: &str, data: &[u8]| (name.to_owned(), data.to_vec());
        let (folder, files) = write(Some(4), b"123456789");
        assert_eq!(
            files,
            [
                file("a.7z.001", b"1234"),
                file("a.7z.002", b"5678"),
                file("a.7z.003", b"9")
            ]
        );
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
        let (_folder, files) = write(Some(3), b"123456");
        assert_eq!(files.len(), 2, "no part is empty");
    }

    #[test]
    fn a_single_part_has_the_normal_name() {
        for part_size in [None, Some(4), Some(5)] {
            let (folder, files) = write(part_size, b"1234");
            assert_eq!(files, [("a.7z".to_owned(), b"1234".to_vec())]);
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn limits_the_number_of_parts() {
        let folder = tempfile::tempdir().unwrap();
        let mut writer = PartWriter::new(folder.path().join("a"), Some(4));
        writer.seek(SeekFrom::Start(MAXIMUM_PARTS * 4)).unwrap();
        assert!(writer.write(b"1").is_err());
    }
}
