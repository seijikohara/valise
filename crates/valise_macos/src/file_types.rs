//! The default apps for the types of files.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

use crate::files::file_url;

/// Returns the bundle of this app. An executable outside a bundle has none, so it
/// cannot open files from the Finder.
pub fn own_app() -> Option<PathBuf> {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier()?;
    file_path(&bundle.bundleURL())
}

/// Returns the apps that can open files with an extension. The first one is the
/// default app.
pub fn apps_for(extension: &str) -> Vec<PathBuf> {
    let Some(file_type) = file_type(extension) else {
        return Vec::new();
    };
    let workspace = NSWorkspace::sharedWorkspace();
    let default = workspace
        .URLForApplicationToOpenContentType(&file_type)
        .and_then(|url| file_path(&url));
    let mut apps: Vec<PathBuf> = default.into_iter().collect();
    for url in workspace.URLsForApplicationsToOpenContentType(&file_type) {
        if let Some(app) = file_path(&url).filter(|app| !apps.contains(app)) {
            apps.push(app);
        }
    }
    apps
}

/// Returns the name of an app in the language of the user.
pub fn app_name(app: &Path) -> String {
    let name = NSFileManager::defaultManager()
        .displayNameAtPath(&NSString::from_str(&app.to_string_lossy()))
        .to_string();
    name.strip_suffix(".app").unwrap_or(&name).to_owned()
}

/// Makes an app the default one for files with an extension.
///
/// macOS can ask the user first. The function calls `on_end` with an explanation
/// if the default app stays the same. The call can come from another thread.
pub fn set_default_app(
    extension: &str,
    app: &Path,
    on_end: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    let Some(file_type) = file_type(extension) else {
        on_end(Err(format!("macOS does not know the type .{extension}")));
        return;
    };
    // macOS calls the block once, but its type allows more calls.
    let on_end = Mutex::new(Some(on_end));
    let handler = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: macOS passes either no error, or an error that is valid during the call.
        let error = unsafe { error.as_ref() };
        let result = match error {
            Some(error) => Err(error.localizedDescription().to_string()),
            None => Ok(()),
        };
        let on_end = on_end.lock().ok().and_then(|mut on_end| on_end.take());
        if let Some(on_end) = on_end {
            on_end(result);
        }
    });
    NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenContentType_completionHandler(
        &file_url(app),
        &file_type,
        Some(&handler),
    );
}

fn file_type(extension: &str) -> Option<Retained<UTType>> {
    UTType::typeWithFilenameExtension(&NSString::from_str(extension))
}

fn file_path(url: &NSURL) -> Option<PathBuf> {
    url.path().map(|path| PathBuf::from(path.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_can_open_zip_files() {
        let apps = apps_for("zip");
        assert!(apps.iter().all(|app| app.is_absolute()));
        assert!(apps.iter().any(|app| app.ends_with("Archive Utility.app")));
        let mut unique = apps.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), apps.len());
    }

    #[test]
    fn the_name_of_an_app_has_no_extension() {
        let name = app_name(Path::new("/System/Applications/Calculator.app"));
        assert!(!name.is_empty() && !name.contains(['/', '.']), "{name}");
    }

    #[test]
    fn an_executable_outside_a_bundle_is_no_app() {
        assert_eq!(own_app(), None);
    }
}
