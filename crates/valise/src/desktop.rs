//! The functions of macOS that the windows call.
//!
//! The tests and the example replace them, so that they neither open the Finder
//! nor change this Mac.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt::Display,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

use gpui_kit::{App, Global, Window};
use valise_core::{AccessLists, MacMetadata, Trash, TrashError};
use valise_macos::PromisedFile;

/// The function that gets the result of an operation. The call can come from another
/// thread.
pub type OnEnd = Box<dyn FnOnce(Result<(), String>) + Send>;

/// The function that creates a promised file. The arguments are its position in the
/// list, its path, and the function for the result. Without a result, the user
/// canceled the operation.
pub type OnDrop = Box<dyn Fn(usize, PathBuf, OnEnd) + Send + Sync>;

/// The folder for the data of the app in the home folder.
const DATA_FOLDER: &str = "Library/Application Support/Valise";

/// The functions for the metadata of the Mac. They change only the files of an archive or of
/// an extraction, so the tests use them too.
pub const MAC_METADATA: MacMetadata = MacMetadata {
    pack: valise_macos::pack_metadata,
    unpack_attributes: valise_macos::unpack_attributes,
    unpack_access_list: valise_macos::unpack_access_list,
};

/// The function that keeps the access control list of a changed archive. It changes only the
/// new file, so the tests use it too.
pub const ACCESS_LISTS: AccessLists = AccessLists {
    copy: valise_macos::copy_access_list,
};

/// The functions of macOS outside the windows of the app.
pub trait Desktop {
    /// Selects files in the Finder.
    fn reveal(&self, files: &[PathBuf]);

    /// Moves a file to the trash.
    ///
    /// # Errors
    ///
    /// Returns an explanation for the user.
    fn move_to_trash(&self, file: &Path) -> Result<(), String>;

    /// Returns the trash for an operation, which runs in another thread.
    fn trash(&self) -> Trash;

    /// Returns the folder for the records of the running operations. The next start of
    /// the app needs them after a crash.
    fn recovery_folder(&self) -> Option<PathBuf>;

    /// Returns the preferred language of the user, such as "ja-JP".
    fn language(&self) -> Option<String>;

    /// Returns the bundle of this app. Without a bundle, the app cannot open files
    /// from the Finder.
    fn own_app(&self) -> Option<PathBuf>;

    /// Returns the apps that can open files with an extension. The first one is the
    /// default app.
    fn apps_for(&self, extension: &str) -> Vec<PathBuf>;

    /// Returns the name of an app for the user.
    fn app_name(&self, app: &Path) -> String;

    /// Makes an app the default one for files with an extension. macOS can ask the
    /// user first.
    fn set_default_app(&self, extension: &str, app: &Path, on_end: OnEnd);

    /// Continues the drag of the user outside the window with files that do not exist
    /// yet. Returns whether the drag started.
    fn drag_files(&self, window: &Window, files: Vec<PromisedFile>, on_drop: OnDrop) -> bool;
}

struct Current(Rc<dyn Desktop>);

impl Global for Current {}

/// Selects the implementation. Call the function once at the start.
pub fn install(desktop: Rc<dyn Desktop>, cx: &mut App) {
    cx.set_global(Current(desktop));
}

pub fn get(cx: &App) -> Rc<dyn Desktop> {
    cx.global::<Current>().0.clone()
}

/// The real functions.
#[derive(Debug)]
pub struct Mac;

impl Desktop for Mac {
    fn reveal(&self, files: &[PathBuf]) {
        valise_macos::reveal_in_finder(files);
    }

    fn move_to_trash(&self, file: &Path) -> Result<(), String> {
        valise_macos::move_to_trash(file).map_err(|failure| failure.reason)
    }

    fn trash(&self) -> Trash {
        Trash::new(|item| {
            valise_macos::move_to_trash(item).map_err(|failure| match failure.has_no_trash {
                true => TrashError::Missing(failure.reason),
                false => TrashError::Failed(failure.reason),
            })
        })
    }

    fn recovery_folder(&self) -> Option<PathBuf> {
        Some(std::env::home_dir()?.join(DATA_FOLDER))
    }

    fn language(&self) -> Option<String> {
        valise_macos::preferred_language()
    }

    fn own_app(&self) -> Option<PathBuf> {
        valise_macos::own_app()
    }

    fn apps_for(&self, extension: &str) -> Vec<PathBuf> {
        valise_macos::apps_for(extension)
    }

    fn app_name(&self, app: &Path) -> String {
        valise_macos::app_name(app)
    }

    fn set_default_app(&self, extension: &str, app: &Path, on_end: OnEnd) {
        valise_macos::set_default_app(extension, app, on_end);
    }

    fn drag_files(&self, window: &Window, files: Vec<PromisedFile>, on_drop: OnDrop) -> bool {
        valise_macos::drag_files(window, files, move |position, target, reply| {
            let on_end = move |result: Result<(), String>| match result {
                Ok(()) => reply.succeed(),
                Err(reason) => reply.fail(&reason),
            };
            on_drop(position, target, Box::new(on_end));
        })
    }
}

/// A function that runs while an operation replaces an item.
type OnReplace = Box<dyn Fn() + Send>;

/// A desktop that only remembers the calls.
#[derive(Default)]
pub struct Pretend {
    pub revealed: RefCell<Vec<PathBuf>>,
    pub trash: RefCell<Vec<PathBuf>>,
    /// Why no file can move to the trash.
    pub trash_error: RefCell<Option<String>>,
    /// The names of the items that an operation replaced.
    pub replaced: Arc<Mutex<Vec<PathBuf>>>,
    /// Why the volume of the replaced items has no trash.
    pub replace_error: Arc<Mutex<Option<String>>>,
    /// What another program does while an operation replaces an item.
    pub on_replace: Arc<Mutex<Option<OnReplace>>>,
    pub recovery_folder: Option<PathBuf>,
    /// The apps for each extension. The first one is the default app.
    pub apps: RefCell<BTreeMap<String, Vec<PathBuf>>>,
    /// Why no app can become the default app.
    pub default_app_error: RefCell<Option<String>>,
    /// The latest drag out of a window.
    pub drag: RefCell<Option<(Vec<PromisedFile>, OnDrop)>>,
}

impl Desktop for Pretend {
    fn reveal(&self, files: &[PathBuf]) {
        self.revealed.borrow_mut().extend_from_slice(files);
    }

    fn move_to_trash(&self, file: &Path) -> Result<(), String> {
        if let Some(error) = &*self.trash_error.borrow() {
            return Err(error.clone());
        }
        self.trash.borrow_mut().push(file.to_owned());
        Ok(())
    }

    fn trash(&self) -> Trash {
        let replaced = Arc::clone(&self.replaced);
        let replace_error = Arc::clone(&self.replace_error);
        let on_replace = Arc::clone(&self.on_replace);
        Trash::new(move |item| {
            let failed = |error: &dyn Display| TrashError::Failed(error.to_string());
            let reason = replace_error.lock().map_err(|error| failed(&error))?;
            if let Some(reason) = &*reason {
                return Err(TrashError::Missing(reason.clone()));
            }
            let name = item.file_name().unwrap_or_default();
            let mut replaced = replaced.lock().map_err(|error| failed(&error))?;
            replaced.push(name.into());
            if let Some(on_replace) = &*on_replace.lock().map_err(|error| failed(&error))? {
                on_replace();
            }
            Ok(())
        })
    }

    fn recovery_folder(&self) -> Option<PathBuf> {
        self.recovery_folder.clone()
    }

    fn language(&self) -> Option<String> {
        Some("ja-JP".to_owned())
    }

    fn own_app(&self) -> Option<PathBuf> {
        Some("/Applications/Valise.app".into())
    }

    fn apps_for(&self, extension: &str) -> Vec<PathBuf> {
        self.apps
            .borrow()
            .get(extension)
            .cloned()
            .unwrap_or_default()
    }

    fn app_name(&self, app: &Path) -> String {
        let name = app.file_stem().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn set_default_app(&self, extension: &str, app: &Path, on_end: OnEnd) {
        if let Some(error) = &*self.default_app_error.borrow() {
            on_end(Err(error.clone()));
            return;
        }
        let mut apps = self.apps.borrow_mut();
        let apps = apps.entry(extension.to_owned()).or_default();
        apps.retain(|known| known != app);
        apps.insert(0, app.to_owned());
        on_end(Ok(()));
    }

    fn drag_files(&self, _: &Window, files: Vec<PromisedFile>, on_drop: OnDrop) -> bool {
        *self.drag.borrow_mut() = Some((files, on_drop));
        true
    }
}
