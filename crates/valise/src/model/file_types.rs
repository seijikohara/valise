//! The types of archives that the Finder can open with Valise.

use std::path::{Path, PathBuf};

use crate::{desktop::Desktop, settings::Values};

/// A line in the settings. Its extensions change together.
#[derive(Debug, PartialEq, Eq)]
pub struct FileType {
    pub label: &'static str,
    pub extensions: &'static [&'static str],
}

/// The types whose main purpose is an archive. A disk image or an installer has
/// another app on purpose. `Info.plist` declares all of them.
pub const FILE_TYPES: [FileType; 11] = [
    file_type("ZIP", &["zip"]),
    file_type("7z", &["7z"]),
    file_type("RAR", &["rar"]),
    file_type("LZH", &["lzh", "lha"]),
    file_type("CAB", &["cab"]),
    file_type("tar", &["tar"]),
    file_type("gzip", &["gz", "tgz"]),
    file_type("bzip2", &["bz2", "tbz2"]),
    file_type("xz", &["xz", "txz"]),
    file_type("Zstandard", &["zst", "tzst"]),
    file_type("LZ4", &["lz4"]),
];

const fn file_type(label: &'static str, extensions: &'static [&'static str]) -> FileType {
    FileType { label, extensions }
}

/// The app that opens the files of a type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opener {
    /// The name of the default app, if the type has one.
    pub name: Option<String>,
    pub is_valise: bool,
    /// Whether the user can select Valise, or return to another app.
    pub can_change: bool,
}

/// A new default app for an extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub extension: &'static str,
    pub app: PathBuf,
}

impl FileType {
    /// Returns the extensions for the user, such as ".gz, .tgz".
    pub fn names(&self) -> String {
        let names: Vec<String> = self
            .extensions
            .iter()
            .map(|extension| format!(".{extension}"))
            .collect();
        names.join(", ")
    }

    pub fn opener(&self, desktop: &dyn Desktop) -> Opener {
        let own = desktop.own_app();
        let apps: Vec<Vec<PathBuf>> = self
            .extensions
            .iter()
            .map(|extension| desktop.apps_for(extension))
            .collect();
        // The type belongs to Valise only if all of its extensions do.
        let is_valise = own.is_some() && apps.iter().all(|apps| apps.first() == own.as_ref());
        let default = apps
            .iter()
            .filter_map(|apps| apps.first())
            .find(|app| is_valise || Some(*app) != own.as_ref());
        let has_other = apps.iter().flatten().any(|app| Some(app) != own.as_ref());
        Opener {
            name: default.map(|app| desktop.app_name(app)),
            is_valise,
            can_change: own.is_some() && (!is_valise || has_other),
        }
    }

    /// Returns what makes Valise the default app. The settings remember the
    /// previous apps.
    pub fn select(&self, desktop: &dyn Desktop, values: &mut Values) -> Vec<Change> {
        let Some(own) = desktop.own_app() else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        for extension in self.extensions {
            let default = desktop.apps_for(extension).into_iter().next();
            if default.as_ref() == Some(&own) {
                continue;
            }
            if let Some(app) = default {
                values.previous_apps.insert((*extension).to_owned(), app);
            }
            changes.push(Change {
                extension,
                app: own.clone(),
            });
        }
        changes
    }

    /// Returns what gives the type back to the previous app. If that app is gone,
    /// another app gets the type.
    pub fn give_back(&self, desktop: &dyn Desktop, values: &Values) -> Vec<Change> {
        let own = desktop.own_app();
        let change = |extension: &&'static str| {
            let mut apps = desktop.apps_for(extension);
            apps.retain(|app| Some(app) != own.as_ref());
            let previous = values
                .previous_apps
                .get(*extension)
                .filter(|app| apps.contains(app))
                .cloned();
            Some(Change {
                extension,
                app: previous.or_else(|| preferred(&apps).map(Path::to_owned))?,
            })
        };
        self.extensions.iter().filter_map(change).collect()
    }
}

/// Returns the app of macOS for archives, or the first other app.
fn preferred(apps: &[PathBuf]) -> Option<&Path> {
    apps.iter()
        .find(|app| app.ends_with("Archive Utility.app"))
        .or(apps.first())
        .map(PathBuf::as_path)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{desktop::Pretend, model::kind::is_archive};

    const GZIP: FileType = file_type("gzip", &["gz", "tgz"]);

    fn desktop(apps: &[(&str, &[&str])]) -> Pretend {
        let desktop = Pretend::default();
        for (extension, apps) in apps {
            let apps = apps.iter().map(PathBuf::from).collect();
            desktop
                .apps
                .borrow_mut()
                .insert((*extension).to_owned(), apps);
        }
        desktop
    }

    #[test]
    fn a_type_returns_to_its_previous_app() {
        let (keka, utility, other) = ("/Keka.app", "/Archive Utility.app", "/Other.app");
        let desktop = desktop(&[("gz", &[keka, other, utility]), ("tgz", &[utility])]);
        let mut values = Values::default();
        let opener = GZIP.opener(&desktop);
        assert_eq!(opener.name.as_deref(), Some("Keka"));
        assert!(!opener.is_valise && opener.can_change);
        for change in GZIP.select(&desktop, &mut values) {
            desktop.set_default_app(change.extension, &change.app, Box::new(|_| ()));
        }
        let opener = GZIP.opener(&desktop);
        assert_eq!(opener.name.as_deref(), Some("Valise"));
        assert!(opener.is_valise && opener.can_change);
        assert_eq!(GZIP.select(&desktop, &mut values), []);
        let apps = |values: &Values| {
            let changes = GZIP.give_back(&desktop, values);
            changes
                .into_iter()
                .map(|change| change.app)
                .collect::<Vec<_>>()
        };
        assert_eq!(apps(&values), [PathBuf::from(keka), utility.into()]);
        // The user removed the previous app.
        values.previous_apps.insert("gz".into(), "/Gone.app".into());
        assert_eq!(apps(&values), [PathBuf::from(utility), utility.into()]);
    }

    #[test]
    fn a_type_without_another_app_stays() {
        let desktop = desktop(&[("rar", &["/Applications/Valise.app"])]);
        let rar = file_type("RAR", &["rar"]);
        let opener = rar.opener(&desktop);
        assert!(opener.is_valise && !opener.can_change);
        assert_eq!(rar.give_back(&desktop, &Values::default()), []);
        let unknown = file_type("LZ4", &["lz4"]).opener(&desktop);
        assert_eq!(unknown.name, None);
        assert!(!unknown.is_valise && unknown.can_change);
    }

    #[test]
    fn the_bundle_declares_each_type() {
        // macOS itself declares the types of these extensions.
        const KNOWN: [(&str, &str); 6] = [
            ("zip", "public.zip-archive"),
            ("tar", "public.tar-archive"),
            ("gz", "org.gnu.gnu-zip-archive"),
            ("tgz", "org.gnu.gnu-zip-tar-archive"),
            ("bz2", "public.bzip2-archive"),
            ("tbz2", "public.tar-bzip2-archive"),
        ];
        let declared = include_str!("../../../../resources/Info.plist");
        let mut extensions = BTreeSet::new();
        for extension in ["lzma", "lz"] {
            assert!(declared.contains(&format!("<string>{extension}</string>")));
        }
        for extension in FILE_TYPES.iter().flat_map(|file_type| file_type.extensions) {
            assert!(is_archive(Path::new(&format!("a.{extension}"))));
            assert!(extensions.insert(extension), "{extension}");
            let known = KNOWN.iter().find(|(known, _)| known == extension);
            let value = known.map_or(*extension, |(_, identifier)| identifier);
            assert!(
                declared.contains(&format!("<string>{value}</string>")),
                "{extension}"
            );
        }
    }
}
