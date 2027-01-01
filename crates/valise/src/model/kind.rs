//! The type of an item, by the extension of its name.

use std::path::Path;

use valise_core::{Entry, EntryKind};

use crate::format;

/// The purpose of a file. Each one has a color in the band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Content {
    /// Photos, drawings, films, and sound.
    Media,
    /// Texts, tables, and presentations.
    Documents,
    /// Source code, scripts, and executables.
    Programs,
    /// Databases, archives, and structured data.
    Data,
    /// All other files.
    Other,
}

impl Content {
    /// All types in the order of the band.
    pub const ALL: [Self; 5] = [
        Self::Media,
        Self::Documents,
        Self::Programs,
        Self::Data,
        Self::Other,
    ];

    /// Returns the name for the legend.
    pub fn label(self) -> &'static str {
        match self {
            Self::Media => "Photos and media",
            Self::Documents => "Documents",
            Self::Programs => "Programs",
            Self::Data => "Data",
            Self::Other => "Other",
        }
    }
}

/// How the app shows the content of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewer {
    /// As a picture.
    Image(ImageKind),
    /// As text, if the content is text.
    Text,
}

/// The format of a picture that the app can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    WebP,
    Svg,
}

/// A line of the table: the extensions, the purpose, and the name of the type.
type Type = (&'static [&'static str], Content, &'static str);

const TYPES: &[Type] = &[
    (&["png"], Content::Media, "PNG image"),
    (&["jpg", "jpeg"], Content::Media, "JPEG image"),
    (&["gif"], Content::Media, "GIF image"),
    (&["webp"], Content::Media, "WebP image"),
    (&["heic", "heif"], Content::Media, "HEIF image"),
    (&["tif", "tiff"], Content::Media, "TIFF image"),
    (&["bmp"], Content::Media, "BMP image"),
    (&["avif"], Content::Media, "AVIF image"),
    (&["svg"], Content::Media, "SVG drawing"),
    (
        &["psd", "ai", "sketch", "fig", "xcf"],
        Content::Media,
        "Drawing",
    ),
    (
        &["raw", "cr2", "cr3", "nef", "arw", "dng"],
        Content::Media,
        "Raw photo",
    ),
    (
        &["mp4", "m4v", "mov", "mkv", "avi", "webm"],
        Content::Media,
        "Video",
    ),
    (
        &["mp3", "m4a", "aac", "wav", "aiff", "flac", "ogg"],
        Content::Media,
        "Sound",
    ),
    (&["pdf"], Content::Documents, "PDF document"),
    (&["txt", "text", "log"], Content::Documents, "Text"),
    (&["md", "markdown"], Content::Documents, "Markdown text"),
    (&["rtf", "rtfd"], Content::Documents, "Rich text"),
    (
        &["doc", "docx", "pages", "odt"],
        Content::Documents,
        "Text document",
    ),
    (
        &["xls", "xlsx", "numbers", "ods"],
        Content::Documents,
        "Spreadsheet",
    ),
    (
        &["ppt", "pptx", "key", "odp"],
        Content::Documents,
        "Presentation",
    ),
    (&["epub", "mobi"], Content::Documents, "Book"),
    (&["ics"], Content::Documents, "Calendar"),
    (&["html", "htm", "xhtml"], Content::Documents, "Web page"),
    (&["tex", "rst", "adoc"], Content::Documents, "Text"),
    (&["rs"], Content::Programs, "Rust source"),
    (&["swift"], Content::Programs, "Swift source"),
    (&["c", "h", "m"], Content::Programs, "C source"),
    (
        &["cc", "cpp", "cxx", "hpp", "mm"],
        Content::Programs,
        "C++ source",
    ),
    (&["cs"], Content::Programs, "C# source"),
    (&["go"], Content::Programs, "Go source"),
    (&["java"], Content::Programs, "Java source"),
    (&["kt", "kts"], Content::Programs, "Kotlin source"),
    (&["py"], Content::Programs, "Python source"),
    (&["rb"], Content::Programs, "Ruby source"),
    (&["php"], Content::Programs, "PHP source"),
    (
        &["js", "mjs", "cjs", "jsx"],
        Content::Programs,
        "JavaScript",
    ),
    (&["ts", "tsx", "mts"], Content::Programs, "TypeScript"),
    (
        &["css", "scss", "sass", "less"],
        Content::Programs,
        "Style sheet",
    ),
    (
        &["lua", "pl", "r", "scala", "dart", "ex", "exs", "hs", "vue"],
        Content::Programs,
        "Source code",
    ),
    (
        &["sh", "bash", "zsh", "fish", "bat", "ps1", "command"],
        Content::Programs,
        "Script",
    ),
    (
        &[
            "exe", "msi", "dll", "so", "dylib", "o", "a", "class", "wasm",
        ],
        Content::Programs,
        "Program",
    ),
    (&["json", "jsonl"], Content::Data, "JSON data"),
    (&["xml", "plist", "xsd"], Content::Data, "XML data"),
    (&["yml", "yaml"], Content::Data, "YAML data"),
    (
        &["toml", "ini", "conf", "cfg", "properties"],
        Content::Data,
        "Settings",
    ),
    (&["csv", "tsv"], Content::Data, "Table"),
    (&["sql"], Content::Data, "SQL"),
    (
        &["db", "sqlite", "sqlite3", "parquet"],
        Content::Data,
        "Database",
    ),
    (&["gpx", "kml", "geojson"], Content::Data, "Map data"),
    (
        &["ttf", "otf", "woff", "woff2", "ttc"],
        Content::Data,
        "Font",
    ),
    (
        &[
            "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz", "lz4", "lzh", "lha",
            "cab",
        ],
        Content::Data,
        "Archive",
    ),
    (
        &["jar", "war", "apk", "ipa", "deb", "rpm", "pkg"],
        Content::Programs,
        "Package",
    ),
    (&["dmg", "iso", "img"], Content::Data, "Disk image"),
];

/// The names of text files without an extension.
const TEXT_NAMES: [&str; 6] = [
    "readme",
    "license",
    "copying",
    "makefile",
    "dockerfile",
    "changelog",
];

/// The extensions of archives that Valise can open.
const ARCHIVES: &[&str] = &[
    "zip", "zipx", "jar", "war", "ear", "apk", "ipa", "xpi", "cbz", "epub", "7z", "cb7", "rar",
    "cbr", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "tzst", "lz", "lz4", "z",
    "lzma", "tlz", "iso", "cab", "lha", "lzh", "xar", "pkg", "cpio", "ar", "a", "deb", "rpm",
];

fn extension(name: &str) -> Option<String> {
    let extension = Path::new(name).extension()?.to_str()?;
    Some(extension.to_lowercase())
}

/// Returns the purpose of an item, and the name of its type.
pub fn describe(entry: &Entry) -> (Content, String) {
    match entry.kind {
        EntryKind::Folder => (Content::Other, "Folder".to_owned()),
        EntryKind::Symlink => (Content::Other, "Link".to_owned()),
        EntryKind::Special => (Content::Other, "Device".to_owned()),
        EntryKind::File | EntryKind::HardLink | EntryKind::Copy => describe_name(&entry.name),
    }
}

fn describe_name(name: &str) -> (Content, String) {
    let Some(extension) = extension(name) else {
        return if TEXT_NAMES.contains(&name.to_lowercase().as_str()) {
            (Content::Documents, "Text".to_owned())
        } else {
            (Content::Other, "File".to_owned())
        };
    };
    TYPES
        .iter()
        .find(|(extensions, ..)| extensions.contains(&extension.as_str()))
        .map_or_else(
            || {
                (
                    Content::Other,
                    format!("{} file", format::visible(&extension.to_uppercase())),
                )
            },
            |(_, content, label)| (*content, (*label).to_owned()),
        )
}

/// Returns how the app can show a file. The content of a text file decides later
/// whether it is really text.
pub fn viewer(name: &str) -> Option<Viewer> {
    let Some(extension) = extension(name) else {
        // Many text files have no extension.
        return Some(Viewer::Text);
    };
    let image = match extension.as_str() {
        "png" => ImageKind::Png,
        "jpg" | "jpeg" => ImageKind::Jpeg,
        "gif" => ImageKind::Gif,
        "webp" => ImageKind::WebP,
        "svg" => ImageKind::Svg,
        _ => {
            let (content, label) = describe_name(name);
            let is_binary = match content {
                Content::Media => true,
                Content::Documents => {
                    !["Text", "Markdown text", "Calendar", "Web page"].contains(&label.as_str())
                }
                Content::Programs => ["Program", "Package"].contains(&label.as_str()),
                Content::Data => {
                    ["Database", "Font", "Archive", "Disk image"].contains(&label.as_str())
                }
                Content::Other => false,
            };
            return (!is_binary).then_some(Viewer::Text);
        }
    };
    Some(Viewer::Image(image))
}

/// Returns whether the name belongs to an archive that Valise can open.
pub fn is_archive(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some(extension) = extension(&name) else {
        return false;
    };
    // The parts of a split archive have numbers, such as "a.zip.001" and "a.z01".
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let is_part = is_number(&extension) && extension.len() == 3
        || extension
            .strip_prefix(['z', 'r'])
            .is_some_and(|number| number.len() == 2 && is_number(number));
    is_part || ARCHIVES.contains(&extension.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{folder, open, write};

    #[test]
    fn the_extension_decides_the_type() {
        let describe = |name| describe_name(name);
        assert_eq!(describe("a.JPG"), (Content::Media, "JPEG image".to_owned()));
        assert_eq!(
            describe("旅程.pdf"),
            (Content::Documents, "PDF document".to_owned())
        );
        assert_eq!(describe("a.qqq"), (Content::Other, "QQQ file".to_owned()));
        assert_eq!(describe("README"), (Content::Documents, "Text".to_owned()));
        assert_eq!(describe(".bashrc"), (Content::Other, "File".to_owned()));
    }

    #[test]
    fn each_extension_has_one_type() {
        let mut all: Vec<&str> = TYPES
            .iter()
            .flat_map(|(names, ..)| *names)
            .copied()
            .collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
    }

    #[test]
    fn binary_files_have_no_viewer() {
        assert_eq!(viewer("a.png"), Some(Viewer::Image(ImageKind::Png)));
        for name in ["a.rs", "a.txt", "a.json", "a.csv", "Makefile", "a.unknown"] {
            assert_eq!(viewer(name), Some(Viewer::Text), "{name}");
        }
        for name in ["a.pdf", "a.mov", "a.docx", "a.sqlite", "a.zip", "a.exe"] {
            assert_eq!(viewer(name), None, "{name}");
        }
    }

    #[test]
    fn a_file_with_lzip_opens() {
        // The program lzip compressed the text "hello".
        const HELLO: [u8; 41] = [
            0x4c, 0x5a, 0x49, 0x50, 0x01, 0x17, 0x00, 0x34, 0x19, 0x49, 0xee, 0x8e, 0x68, 0x21,
            0xff, 0xff, 0xff, 0xb9, 0xe0, 0x00, 0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0, 0, 0, 0, 0,
            0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0,
        ];
        let folder = folder();
        let path = folder.path().join("a.txt.lz");
        write(&path, &HELLO);
        assert!(is_archive(&path));
        assert_eq!(viewer("a.txt.lz"), None);
        let archive = open(&path);
        assert_eq!(archive.entry(archive.roots()[0]).name, "a.txt");
    }

    #[test]
    fn the_parts_of_an_archive_are_archives() {
        for name in [
            "a.zip",
            "a.tar.gz",
            "a.7Z",
            "a.7z.001",
            "a.z01",
            "a.part1.rar",
            "a.r00",
            "a.tar.lz",
            "a.LZ",
        ] {
            assert!(is_archive(Path::new(name)), "{name}");
        }
        for name in ["a", "a.txt", "a.z", "a.2024", "a.12", "zip", "a.rs"] {
            assert_eq!(is_archive(Path::new(name)), name == "a.z", "{name}");
        }
    }
}
