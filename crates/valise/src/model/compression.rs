//! The choices for a new archive.

use std::path::{Path, PathBuf};

use valise_core::{
    CreateFormat, CreateOptions, DEVELOPER_EXCLUSIONS, Level, MAC_EXCLUSIONS, NameIssue,
};

use crate::{desktop::MAC_METADATA, format, settings::Values};

/// The folders with files that programs can create again.
const GENERATED_FOLDERS: [&str; 7] = [
    "node_modules",
    "target",
    ".venv",
    "__pycache__",
    ".gradle",
    ".next",
    "DerivedData",
];
/// The name of an archive with more than one item.
const DEFAULT_NAME: &str = "Archive";
const MEGABYTE: u64 = 1_000_000;

/// The choices of the user in the window for a new archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub items: Vec<PathBuf>,
    /// The name without the extension.
    pub name: String,
    pub folder: PathBuf,
    pub format: CreateFormat,
    pub level: Level,
    /// Whether the archive has a password.
    pub is_protected: bool,
    pub password: String,
    /// The second input of the password.
    pub repeated: String,
    pub encrypts_names: bool,
    pub split: Split,
    /// The text for [`Split::Other`] in megabytes.
    pub part_size: String,
    pub keeps_mac_metadata: bool,
    pub omits_mac_files: bool,
    pub omits_developer_files: bool,
}

/// The size of the parts of an archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Split {
    #[default]
    None,
    /// The limit of many mail services.
    Mail,
    Small,
    /// The size of a CD.
    Disc,
    /// The largest file on a disk with the format FAT32.
    Fat,
    /// The user enters the size.
    Other,
}

impl Split {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Mail,
        Self::Small,
        Self::Disc,
        Self::Fat,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Mail => "25 MB",
            Self::Small => "100 MB",
            Self::Disc => "700 MB",
            Self::Fat => "4 GB",
            Self::Other => "Other",
        }
    }
}

/// Returns the name of a format in the window.
pub fn format_label(format: CreateFormat) -> &'static str {
    match format {
        CreateFormat::Zip => "ZIP",
        CreateFormat::SevenZip => "7z",
        format => format.extension(),
    }
}

/// Tells for whom a format is a good choice.
pub fn format_advice(format: CreateFormat) -> &'static str {
    match format {
        CreateFormat::Zip => "ZIP opens on every computer",
        CreateFormat::SevenZip => "7z is smaller than ZIP. The other person needs an app for it",
        CreateFormat::TarGz => "tar.gz opens on every Mac and on Linux",
        CreateFormat::TarXz => "tar.xz is small, and opens on every Mac and on Linux",
        CreateFormat::TarZst => {
            "tar.zst is the fastest one. Other computers can need an app for it"
        }
    }
}

pub fn level_label(level: Level) -> &'static str {
    match level {
        Level::Fast => "Fast",
        Level::Normal => "Normal",
        Level::Best => "Small",
    }
}

pub const LEVELS: [Level; 3] = [Level::Fast, Level::Normal, Level::Best];

impl Form {
    pub fn new(items: Vec<PathBuf>, settings: &Values) -> Self {
        let folder = items
            .first()
            .and_then(|path| path.parent())
            .map_or_else(|| PathBuf::from("/"), Path::to_owned);
        let mut form = Self {
            name: String::new(),
            items: Vec::new(),
            folder,
            format: settings.format,
            level: settings.level,
            is_protected: false,
            password: String::new(),
            repeated: String::new(),
            encrypts_names: false,
            split: Split::None,
            part_size: String::new(),
            keeps_mac_metadata: false,
            omits_mac_files: settings.omits_mac_files,
            omits_developer_files: settings.omits_developer_files,
        };
        form.add(items);
        form.name = form.default_name();
        form
    }

    /// Adds the items that the list does not contain.
    pub fn add(&mut self, items: Vec<PathBuf>) {
        for item in items {
            if !self.items.contains(&item) {
                self.items.push(item);
            }
        }
    }

    /// Returns a name that no file in the folder has.
    fn default_name(&self) -> String {
        let name = match &*self.items {
            [item] if item.is_dir() => file_name(item),
            [item] => item
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _ => DEFAULT_NAME.to_owned(),
        };
        let path = self.format.free_path(&self.folder, &name);
        let extension = format!(".{}", self.format.extension());
        let name = file_name(&path);
        name.strip_suffix(&extension).unwrap_or(&name).to_owned()
    }

    /// Returns the path of the new archive.
    pub fn destination(&self) -> PathBuf {
        let extension = format!(".{}", self.format.extension());
        let name = self.name.trim();
        // Some people also enter the extension.
        let name = name.strip_suffix(&extension).unwrap_or(name);
        self.folder.join(format!("{name}{extension}"))
    }

    /// Returns the size of a part in bytes. `None` means that the text is not a
    /// size.
    fn part_bytes(&self) -> Option<Option<u64>> {
        Some(Some(match self.split {
            Split::None => return Some(None),
            Split::Mail => 25 * MEGABYTE,
            Split::Small => 100 * MEGABYTE,
            Split::Disc => 700 * MEGABYTE,
            Split::Fat => 4_000 * MEGABYTE,
            Split::Other => {
                let size: u64 = self.part_size.trim().parse().ok()?;
                size.checked_mul(MEGABYTE).filter(|size| *size > 0)?
            }
        }))
    }

    pub fn has_password(&self) -> bool {
        self.is_protected && self.format.supports_password()
    }

    /// Tells for whom the archive is a good choice. A password or parts can need an app
    /// that the format alone does not need.
    pub fn advice(&self) -> Option<&'static str> {
        let is_simple = !self.has_password() && self.split == Split::None;
        // The advice for these formats already tells that an app is necessary.
        let needs_app = matches!(self.format, CreateFormat::SevenZip | CreateFormat::TarZst);
        (is_simple || needs_app).then(|| format_advice(self.format))
    }

    /// Tells who can read the parts of the archive.
    pub fn split_advice(&self) -> Option<&'static str> {
        (self.split != Split::None).then_some(
            "The other person needs all parts in one folder, and an app that joins them, such as \
             Valise or 7-Zip",
        )
    }

    /// Tells what the password does not hide, and who can open the archive.
    pub fn password_advice(&self) -> Option<&'static str> {
        match self.format {
            _ if !self.has_password() => None,
            CreateFormat::SevenZip if self.encrypts_names => None,
            CreateFormat::SevenZip => Some("Everybody can read the names of the files"),
            _ => Some(
                "The Finder and the Windows Explorer cannot open an encrypted ZIP. The other \
                 person needs an app such as Valise or 7-Zip. Everybody can read the names of the \
                 files and the targets of the links.",
            ),
        }
    }

    /// Returns what the user must change before the compression.
    pub fn problem(&self) -> Option<&'static str> {
        let name = self.name.trim();
        if self.items.is_empty() {
            Some("Add at least one file")
        } else if name.is_empty() {
            Some("Enter a name")
        } else if name.contains(['/', ':']) {
            Some("The name cannot contain “/” or “:”")
        } else if self.has_password() && self.password.is_empty() {
            Some("Enter a password")
        } else if self.has_password() && self.repeated.is_empty() {
            Some("Enter the same password again")
        } else if self.has_password() && self.password != self.repeated {
            Some("The two passwords are different")
        } else if self.part_bytes().is_none() {
            Some("Enter the size of a part in megabytes")
        } else {
            None
        }
    }

    pub fn options(&self) -> CreateOptions {
        let has_password = self.has_password();
        CreateOptions {
            format: self.format,
            level: self.level,
            password: has_password.then(|| self.password.clone()),
            encrypts_names: has_password
                && self.encrypts_names
                && self.format == CreateFormat::SevenZip,
            part_size: self.part_bytes().flatten(),
            mac_metadata: self.keeps_mac_metadata.then_some(MAC_METADATA),
            exclusions: exclusions(self.omits_mac_files, self.omits_developer_files),
            ..CreateOptions::default()
        }
    }
}

/// Returns the exact name of a file. [`format::name`] is only for the screen.
fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Returns the names that stay outside of an archive.
pub fn exclusions(mac_files: bool, developer_files: bool) -> Vec<String> {
    let mac = MAC_EXCLUSIONS.iter().filter(|_| mac_files);
    let developer = DEVELOPER_EXCLUSIONS.iter().chain(&GENERATED_FOLDERS);
    let developer = developer.filter(|_| developer_files);
    mac.chain(developer)
        .map(|name| (*name).to_owned())
        .collect()
}

/// Returns the title for names that cause problems on Windows.
pub fn issue_title(issues: &[NameIssue]) -> String {
    match issues.len() {
        1 => "1 name does not work on Windows".to_owned(),
        count => format!("{} do not work on Windows", format::count(count, "name")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{folder, write};

    fn form(items: &[&str]) -> Form {
        let items = items.iter().map(PathBuf::from).collect();
        Form::new(items, &Values::default())
    }

    #[test]
    fn the_name_comes_from_the_items() {
        let folder = folder();
        let item = folder.path().join("plan.txt");
        write(&item, b"Monday");
        let new = || Form::new(vec![item.clone()], &Values::default());
        assert_eq!(new().destination(), folder.path().join("plan.zip"));
        write(&folder.path().join("plan.zip"), b"");
        assert_eq!(new().destination(), folder.path().join("plan 2.zip"));
        assert_eq!(form(&["/none/a", "/none/b"]).name, "Archive");
        // A new archive has the exact name of the item.
        let item = folder.path().join("a\u{202E}b");
        std::fs::create_dir(&item).unwrap();
        let new = Form::new(vec![item], &Values::default());
        assert_eq!(new.name, "a\u{202E}b");
    }

    #[test]
    fn the_extension_appears_once() {
        let mut form = form(&["/none/a"]);
        form.name = " trip.zip ".to_owned();
        assert_eq!(form.destination(), Path::new("/none/trip.zip"));
        form.format = CreateFormat::TarGz;
        assert_eq!(form.destination(), Path::new("/none/trip.zip.tar.gz"));
    }

    #[test]
    fn an_incomplete_form_has_an_explanation() {
        let mut form = form(&["/none/a"]);
        assert_eq!(form.problem(), None);
        form.name = "a/b".to_owned();
        assert!(form.problem().is_some());
        form.name = "a".to_owned();
        form.is_protected = true;
        assert_eq!(form.problem(), Some("Enter a password"));
        form.password = "x".to_owned();
        assert_eq!(form.problem(), Some("Enter the same password again"));
        form.repeated = "y".to_owned();
        assert_eq!(form.problem(), Some("The two passwords are different"));
        form.repeated = "x".to_owned();
        assert_eq!(form.problem(), None);
        form.split = Split::Other;
        assert!(form.problem().is_some());
        form.part_size = "0".to_owned();
        assert!(form.problem().is_some());
        form.part_size = "50".to_owned();
        assert_eq!(form.options().part_size, Some(50_000_000));
        form.items.clear();
        assert_eq!(form.problem(), Some("Add at least one file"));
    }

    #[test]
    fn the_advice_matches_the_choices() {
        let mut form = form(&["/none/a"]);
        assert_eq!(form.advice(), Some("ZIP opens on every computer"));
        assert_eq!(form.split_advice(), None);
        for format in CreateFormat::ALL {
            form.format = format;
            form.split = Split::Mail;
            // No computer opens the parts without an app.
            assert!(form.advice().is_none_or(|text| !text.contains("opens on")));
            assert!(
                form.split_advice()
                    .is_some_and(|text| text.contains("7-Zip"))
            );
        }
        form.format = CreateFormat::Zip;
        form.split = Split::None;
        form.is_protected = true;
        assert_eq!(form.advice(), None);
    }

    #[test]
    fn the_password_does_not_hide_the_names() {
        let mut form = form(&["/none/a"]);
        assert_eq!(form.password_advice(), None);
        form.is_protected = true;
        let zip = form.password_advice().unwrap();
        assert!(zip.contains("names of the files and the targets of the links"));
        form.format = CreateFormat::SevenZip;
        assert!(
            form.password_advice()
                .unwrap()
                .contains("names of the files")
        );
        form.encrypts_names = true;
        assert_eq!(form.password_advice(), None);
        form.format = CreateFormat::TarGz;
        assert_eq!(form.password_advice(), None);
    }

    #[test]
    fn a_tar_archive_has_no_password() {
        let mut form = form(&["/none/a"]);
        form.is_protected = true;
        form.password = "x".to_owned();
        form.repeated = "x".to_owned();
        form.encrypts_names = true;
        assert!(!form.options().encrypts_names);
        form.format = CreateFormat::SevenZip;
        assert!(form.options().encrypts_names);
        form.format = CreateFormat::TarGz;
        assert_eq!(form.options().password, None);
        assert!(!form.options().encrypts_names);
    }

    #[test]
    fn the_choices_select_the_exclusions() {
        let mut form = form(&["/none/a"]);
        let has = |form: &Form, name: &str| form.options().exclusions.iter().any(|n| n == name);
        assert!(has(&form, ".DS_Store") && !has(&form, "node_modules"));
        form.omits_developer_files = true;
        form.omits_mac_files = false;
        assert!(!has(&form, ".DS_Store") && has(&form, ".git") && has(&form, "node_modules"));
    }

    #[test]
    fn an_item_appears_once() {
        let mut form = form(&["/none/a", "/none/a"]);
        assert_eq!(form.items.len(), 1);
        form.add(vec!["/none/b".into(), "/none/a".into()]);
        assert_eq!(form.items.len(), 2);
    }
}
