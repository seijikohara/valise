//! Creates archives.
//!
//! The function writes into a hidden folder next to the new archive, and moves the
//! result at the end. An error leaves no unfinished archive.

mod ahead;
mod parts;
pub(crate) mod seven_zip;
mod sources;
pub(crate) mod tar;
mod windows;
pub(crate) mod zip;

use std::{
    cell::RefCell,
    fs::File,
    io::{self, BufReader, BufWriter, Read},
    path::{Path, PathBuf},
};

pub(crate) use self::sources::{FoundItem, Source, SourceKind, Sources, Unreadable};
pub use self::sources::{LeftOutItem, LeftOutReason};
pub use self::windows::{NameIssue, NameProblem};
use self::{
    ahead::ReadAhead,
    parts::{PartWriter, part_path},
    windows::name_issues,
};
use crate::{
    Control, Error, MacMetadata,
    archive::BUFFER_SIZE,
    control::Meter,
    files::{ExistingItem, Moves, Trash, exists},
    mac_metadata,
    staging::Staging,
};

/// The names of files that macOS makes only for its own use.
pub const MAC_EXCLUSIONS: [&str; 6] = [
    ".DS_Store",
    "._*",
    "__MACOSX",
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
];
/// The names of folders that contain the history of source code.
pub const DEVELOPER_EXCLUSIONS: [&str; 3] = [".git", ".hg", ".svn"];

/// The folder in the hidden folder for the metadata of the Mac.
pub(crate) const METADATA_FOLDER: &str = "Mac metadata";
/// The smallest size of a part in bytes. A smaller one would create thousands of
/// files.
const SMALLEST_PART: u64 = 64 << 10;

/// The format of a new archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CreateFormat {
    /// ZIP with Deflate. All systems can open it. A password uses AES-256, which
    /// the Finder and the Explorer do not support.
    #[default]
    Zip,
    /// 7z with LZMA2. It is small, and a password can also hide the names.
    SevenZip,
    /// tar with gzip.
    TarGz,
    /// tar with xz. It is small.
    TarXz,
    /// tar with Zstandard. It is fast.
    TarZst,
}

impl CreateFormat {
    /// All formats in the order of a menu.
    pub const ALL: [Self; 5] = [
        Self::Zip,
        Self::SevenZip,
        Self::TarGz,
        Self::TarXz,
        Self::TarZst,
    ];

    /// Returns the extension without a dot, such as "tar.gz".
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
        }
    }

    /// Returns whether the format supports a password.
    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }

    /// Returns a path for a new archive that does not exist, such as "a.zip" or "a
    /// 2.zip".
    pub fn free_path(self, folder: &Path, name: &str) -> PathBuf {
        let extension = self.extension();
        let mut path = folder.join(format!("{name}.{extension}"));
        let mut number = 2;
        while !outputs(&path).is_empty() {
            path = folder.join(format!("{name} {number}.{extension}"));
            number += 1;
        }
        path
    }
}

/// The strength of the compression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Level {
    /// A larger archive in less time.
    Fast,
    /// The best choice for most files.
    #[default]
    Normal,
    /// A smaller archive in more time.
    Best,
}

/// The options for [`create`] and [`survey`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateOptions {
    /// The format.
    pub format: CreateFormat,
    /// The strength of the compression.
    pub level: Level,
    /// The password. An empty text means no password.
    pub password: Option<String>,
    /// Whether the password also hides the names. Only 7z supports it.
    pub encrypts_names: bool,
    /// The size of each part in bytes. The function increases a size below 64 KiB.
    /// `None` creates one file.
    pub part_size: Option<u64>,
    /// The names of files and folders that stay outside. "*" stands for any text.
    pub exclusions: Vec<String>,
    /// Whether to change the names to NFC. Windows shows "が" in the form of some
    /// Mac programs as two characters.
    pub converts_names: bool,
    /// The functions that keep Finder tags, other extended attributes, and access control
    /// lists of files and folders. `None` creates an archive without them.
    pub mac_metadata: Option<MacMetadata>,
    /// Whether the same files always result in the same archive. All items get the
    /// same time and simple permissions. A password still makes each archive
    /// different.
    pub is_reproducible: bool,
    /// Whether the new archive replaces an existing file. The existing file moves to
    /// `trash` after the new archive is complete.
    pub replaces: bool,
    /// The trash for the replaced file. An error of the trash, or no trash at all, ends
    /// the creation, and the existing file stays.
    pub trash: Option<Trash>,
    /// The existing files that Valise deletes if their volume has no trash. Ask the
    /// user after [`Error::NotReplaced`], and pass the files of the error.
    pub may_delete: Vec<ExistingItem>,
    /// The folder for a small record of the running operation. [`crate::recover`] needs
    /// it after a crash to move the replaced archive back. Without the record, the
    /// archive stays in a hidden folder.
    pub recovery_folder: Option<PathBuf>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        Self {
            format: CreateFormat::default(),
            level: Level::default(),
            password: None,
            encrypts_names: false,
            part_size: None,
            exclusions: MAC_EXCLUSIONS.map(str::to_owned).to_vec(),
            converts_names: true,
            mac_metadata: None,
            is_reproducible: false,
            replaces: false,
            trash: None,
            may_delete: Vec::new(),
            recovery_folder: None,
        }
    }
}

impl CreateOptions {
    fn password(&self) -> Option<&str> {
        self.password.as_deref().filter(|text| !text.is_empty())
    }
}

/// The result of [`survey`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Survey {
    /// The number of files and links.
    pub files: usize,
    /// The number of folders.
    pub folders: usize,
    /// The size of all files in bytes.
    pub bytes: u64,
    /// The number of excluded files and folders.
    pub excluded: usize,
    /// The items that an archive cannot contain, such as sockets.
    pub skipped: Vec<PathBuf>,
    /// The names that cause problems on Windows.
    pub issues: Vec<NameIssue>,
}

/// The result of [`create`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Creation {
    /// The new files. A split archive has more than one.
    pub paths: Vec<PathBuf>,
    /// The number of files and links in the archive.
    pub files: usize,
    /// The size of the content in bytes.
    pub bytes: u64,
    /// The size of the archive in bytes.
    pub archive_size: u64,
    /// The items that an archive cannot contain, such as sockets.
    pub skipped: Vec<PathBuf>,
}

/// Looks at the files for a new archive, and finds names that cause problems on
/// Windows. The function does not read the content.
///
/// # Errors
///
/// Returns an error if a file does not exist or if a folder is not readable.
pub fn survey(
    paths: &[PathBuf],
    options: &CreateOptions,
    control: &Control,
) -> Result<Survey, Error> {
    let sources = Sources::find(paths, options, &[], control)?;
    let files = sources.files();
    let skipped = sources.special();
    Ok(Survey {
        files,
        folders: sources.items.len() - files,
        bytes: sources.bytes(),
        issues: name_issues(sources.items.iter().map(|item| item.name.as_str())),
        excluded: sources.left_out.len() - skipped.len(),
        skipped,
    })
}

/// Creates an archive at `destination`, which includes the extension. The parts of
/// a split archive get a number, such as "a.zip.001".
///
/// Two selected items with the same name are possible. The second one gets a
/// number.
///
/// # Errors
///
/// Returns [`Error::AlreadyExists`] if the destination exists and the options do not
/// replace it. Returns [`Error::ReplacesSource`] if the archive would replace a file from
/// its own content. Returns [`Error::NotReplaced`] if the volume has no trash for the
/// existing file, and [`Error::TrashFailed`] if the file cannot move to it. Returns other errors if the format does not support a password, or if
/// a file is not readable.
pub fn create(
    paths: &[PathBuf],
    destination: &Path,
    options: &CreateOptions,
    control: &Control,
) -> Result<Creation, Error> {
    check_password(options)?;
    let existing = outputs(destination);
    if let Some(path) = existing.first()
        && !options.replaces
    {
        return Err(Error::AlreadyExists(path.clone()));
    }
    let sources = Sources::find(paths, options, &existing, control)?;
    let skipped = sources.special();
    let mut items = sources.items;
    if items.is_empty() {
        return Err(Error::NothingToCompress);
    }
    let (files, bytes) = measure(&items);

    let folder = destination
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = destination
        .file_name()
        .ok_or_else(|| Error::file(destination)(io::ErrorKind::InvalidInput.into()))?;
    let mut staging = Staging::new(folder, options.recovery_folder.as_deref())?;
    if let Some(functions) = options.mac_metadata {
        let folder = staging.path().join(METADATA_FOLDER);
        items = mac_metadata::add_sources(items, functions, options.format, &folder, control)?;
    }
    let (all_files, all_bytes) = measure(&items);
    let part_size = options.part_size.map(|size| size.max(SMALLEST_PART));
    let output = PartWriter::new(staging.path().join(name), part_size);
    let write = |ahead: Option<&ReadAhead<'_>>| {
        let job = Job {
            sources: &items,
            options,
            control,
            destination,
            ahead,
            meter: RefCell::new(Meter::new(control, Some(all_bytes), Some(all_files))),
            failure: RefCell::new(None),
        };
        job.write(output)
    };
    let new_paths = if options.format == CreateFormat::Zip && options.password().is_none() {
        // The threads that compress the files also read them.
        write(None)
    } else {
        ReadAhead::run(&items, |ahead| write(Some(ahead)))
    }?;
    control.check()?;

    let paths = place(
        &new_paths,
        folder,
        options,
        destination,
        &mut staging,
        control,
    )?;
    let sizes = paths
        .iter()
        .map(|path| path.metadata().map(|data| data.len()));
    Ok(Creation {
        archive_size: sizes
            .sum::<io::Result<u64>>()
            .map_err(Error::file(destination))?,
        paths,
        files,
        bytes,
        skipped,
    })
}

/// Returns the number of files and links, and the size of their data.
pub(crate) fn measure(items: &[Source]) -> (usize, u64) {
    let files = items.iter().filter(|item| item.kind != SourceKind::Folder);
    (files.count(), items.iter().map(Source::size).sum())
}

fn check_password(options: &CreateOptions) -> Result<(), Error> {
    let has_password = options.password().is_some();
    if has_password && !options.format.supports_password() {
        return Err(Error::Unsupported(
            "A tar archive cannot have a password. Select ZIP or 7z".to_owned(),
        ));
    }
    if has_password && options.encrypts_names && options.format != CreateFormat::SevenZip {
        return Err(Error::Unsupported(
            "ZIP cannot hide the names of the files. Select 7z".to_owned(),
        ));
    }
    Ok(())
}

/// Returns the existing files of an archive: the file itself, and all parts.
fn outputs(destination: &Path) -> Vec<PathBuf> {
    let parts = (1..)
        .map(|number| part_path(destination, number))
        .take_while(|path| exists(path));
    let single = exists(destination).then(|| destination.to_owned());
    single.into_iter().chain(parts).collect()
}

/// Moves the finished files into the folder.
fn place(
    new_paths: &[PathBuf],
    folder: &Path,
    options: &CreateOptions,
    destination: &Path,
    staging: &mut Staging,
    control: &Control,
) -> Result<Vec<PathBuf>, Error> {
    let mut moves = Moves::new(staging, control);
    if options.replaces {
        // An old part with a higher number would belong to the new archive.
        for path in outputs(destination) {
            moves.put_aside(&path).map_err(Error::file(&path))?;
        }
    }
    let mut paths = Vec::new();
    for path in new_paths {
        let target = folder.join(path.file_name().unwrap_or_default());
        moves.rename(path, &target).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                Error::AlreadyExists(target.clone())
            } else {
                Error::file(&target)(error)
            }
        })?;
        paths.push(target);
    }
    if moves.has_replaced() {
        // The existing archive can be the only other copy, and the trash is not a must.
        for path in &paths {
            sync(path).map_err(Error::file(path))?;
        }
    }
    moves.trash_replaced(options.trash.as_ref(), &options.may_delete)?;
    moves.finish();
    Ok(paths)
}

/// Waits until the disk contains a file.
fn sync(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// The shared state of the writers.
pub(crate) struct Job<'a> {
    pub sources: &'a [Source],
    pub options: &'a CreateOptions,
    pub control: &'a Control,
    pub destination: &'a Path,
    /// The small files. `None` means that each reader opens its file.
    pub ahead: Option<&'a ReadAhead<'a>>,
    pub meter: RefCell<Meter>,
    /// The reason why a [`SourceReader`] failed. The encoders return only a text.
    pub failure: RefCell<Option<Error>>,
}

impl<'a> Job<'a> {
    /// Writes the archive, and returns the paths of its parts.
    fn write(self, output: PartWriter) -> Result<Vec<PathBuf>, Error> {
        let output = BufWriter::with_capacity(BUFFER_SIZE, output);
        let output = match self.options.format {
            CreateFormat::Zip => zip::write(&self, output),
            CreateFormat::SevenZip => seven_zip::write(&self, output),
            CreateFormat::TarGz | CreateFormat::TarXz | CreateFormat::TarZst => {
                tar::write(&self, output)
            }
        }?;
        let paths = output
            .into_inner()
            .map_err(io::IntoInnerError::into_error)
            .and_then(PartWriter::finish)
            .map_err(|error| self.fail(error))?;
        self.meter.into_inner().finish();
        Ok(paths)
    }

    fn reader(&'a self, source: &'a Source) -> SourceReader<'a> {
        SourceReader {
            job: self,
            source,
            data: None,
            rest: source.size(),
        }
    }

    /// Counts data that comes from another archive.
    pub fn count(&self, bytes: u64) -> Result<(), Error> {
        let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        self.meter.borrow_mut().advance(bytes)
    }

    /// Returns the reason for the failure of an encoder.
    pub fn fail(&self, error: io::Error) -> Error {
        if self.control.is_canceled() {
            return Error::Canceled;
        }
        let failure = self.failure.take();
        failure.unwrap_or_else(|| Error::file(self.destination)(error))
    }
}

/// Reads the data of an item, and reports the progress. The reader opens the file at
/// the first call, because an encoder can take thousands of readers.
struct SourceReader<'a> {
    job: &'a Job<'a>,
    source: &'a Source,
    data: Option<Box<dyn Read + 'a>>,
    /// The number of missing bytes.
    rest: u64,
}

impl SourceReader<'_> {
    fn try_read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut meter = self.job.meter.borrow_mut();
        let data = match &mut self.data {
            Some(data) => data,
            None => {
                meter.start_item(|| self.source.name.clone())?;
                let ahead = self.job.ahead.and_then(|ahead| ahead.take(self.source));
                self.data.insert(match ahead {
                    Some(data) => Box::new(data?),
                    None => open(self.source)?,
                })
            }
        };
        let limit = usize::try_from(self.rest)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let count = read_some(self.source, data, &mut buffer[..limit])?;
        self.rest -= count as u64;
        meter.advance(count)?;
        if self.rest == 0 && !buffer.is_empty() && count == 0 {
            meter.finish_item();
            // Many readers can wait for the end of the encoder.
            self.data = Some(Box::new(io::empty()));
        }
        Ok(count)
    }
}

impl Read for SourceReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.try_read(buffer).map_err(|error| {
            let result = io::Error::other(error.to_string());
            self.job.failure.replace(Some(error));
            result
        })
    }
}

/// Opens the data of an item.
fn open(source: &Source) -> Result<Box<dyn Read + '_>, Error> {
    Ok(match &source.kind {
        SourceKind::File { size } => {
            let file = File::open(&source.path).map_err(Error::file(&source.path))?;
            let capacity = usize::try_from(*size).unwrap_or(BUFFER_SIZE);
            Box::new(BufReader::with_capacity(capacity.min(BUFFER_SIZE), file))
        }
        SourceKind::Symlink(target) => Box::new(target.as_bytes()),
        SourceKind::Folder => Box::new(io::empty()),
    })
}

/// Reads data that must exist, because the size of the item is already fixed. An
/// empty buffer means the end of the item.
fn read_some(source: &Source, data: &mut dyn Read, buffer: &mut [u8]) -> Result<usize, Error> {
    if buffer.is_empty() {
        return Ok(0);
    }
    loop {
        match data.read(buffer) {
            Ok(0) => {
                let reason = "another program changed the file. Try again";
                return Err(Error::file(&source.path)(io::Error::other(reason)));
            }
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::file(&source.path)(error)),
        }
    }
}
