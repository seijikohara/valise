//! Files in the Finder.

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSFileManager, NSLocale, NSString, NSURL};

/// Selects files and folders in the Finder.
pub fn reveal_in_finder(files: &[PathBuf]) {
    let urls: Vec<_> = files.iter().map(|file| file_url(file)).collect();
    NSWorkspace::sharedWorkspace()
        .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&urls));
}

/// Moves a file to the trash.
///
/// # Errors
///
/// Returns the explanation of macOS, for example if the volume has no trash.
pub fn move_to_trash(file: &Path) -> Result<(), String> {
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&file_url(file), None)
        .map_err(|error| error.localizedDescription().to_string())
}

/// Returns the path of a URL that starts with `file:`.
pub fn file_from_url(url: &str) -> Option<PathBuf> {
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    let path = url.isFileURL().then(|| url.path())??;
    Some(PathBuf::from(path.to_string()))
}

/// Returns the first language in the settings of macOS, such as "ja-JP".
pub fn preferred_language() -> Option<String> {
    let languages = NSLocale::preferredLanguages();
    languages.firstObject().map(|language| language.to_string())
}

pub(crate) fn file_url(file: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_url_becomes_a_path() {
        assert_eq!(
            file_from_url("file:///Users/me/My%20trip.zip"),
            Some(PathBuf::from("/Users/me/My trip.zip"))
        );
        assert_eq!(file_from_url("https://example.com/trip.zip"), None);
    }

    #[test]
    fn a_missing_file_cannot_move_to_the_trash() {
        let folder = tempfile::tempdir().unwrap();
        assert!(move_to_trash(&folder.path().join("missing.zip")).is_err());
    }
}
