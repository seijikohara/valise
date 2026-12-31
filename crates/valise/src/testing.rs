//! Archives for the tests.

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, Render, TestAppContext, VisualTestContext,
    Window,
    base::Root,
    component::WindowExt as _,
    test::{TestEventExt as _, TestWindowExt as _},
};
use tempfile::TempDir;
use valise_core::{Archive, Control, CreateOptions, OpenOptions, Trash, create};

use crate::{
    desktop::Pretend,
    settings::{Settings, Values},
};

/// Creates a ZIP file in `folder`. The names are paths in the archive.
pub fn archive_file(folder: &Path, name: &str, items: &[(&str, &[u8])]) -> PathBuf {
    archive_file_with(folder, name, items, CreateOptions::default())
}

/// Creates an archive with options, such as a password.
pub fn archive_file_with(
    folder: &Path,
    name: &str,
    items: &[(&str, &[u8])],
    options: CreateOptions,
) -> PathBuf {
    let content = tempfile::tempdir().unwrap();
    for (name, data) in items {
        write(&content.path().join(name), data);
    }
    let tops = fs::read_dir(content.path()).unwrap();
    let tops: Vec<PathBuf> = tops.map(|entry| entry.unwrap().path()).collect();
    let options = CreateOptions {
        exclusions: Vec::new(),
        // The replaced archive ends together with its hidden folder.
        trash: Some(Trash::new(|_| Ok(()))),
        ..options
    };
    let path = folder.join(name);
    create(&tops, &path, &options, &Control::default()).unwrap();
    path
}

/// Returns the list of an archive. Its file does not exist any more.
pub fn archive(items: &[(&str, &[u8])]) -> Archive {
    let folder = folder();
    open(&archive_file(folder.path(), "a.zip", items))
}

pub fn open(path: &Path) -> Archive {
    Archive::open(path, &OpenOptions::default(), &Control::default()).unwrap()
}

pub fn folder() -> TempDir {
    tempfile::tempdir().unwrap()
}

/// Writes a file, and creates its folders.
pub fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

/// Returns an archive of the tests of the engine.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../valise_core/tests/fixtures")
        .join(name)
}

/// A window with a view of the app.
pub struct TestWindow<V> {
    pub cx: VisualTestContext,
    pub view: Entity<V>,
    pub desktop: Rc<Pretend>,
}

impl<V: Render> TestWindow<V> {
    pub fn open(
        values: Values,
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> Self {
        cx.executor().allow_parking();
        let desktop = Rc::new(Pretend::default());
        cx.update(|cx| {
            Settings::temporary(values, cx);
            crate::init(desktop.clone(), cx);
            cx.set_reduce_motion(true);
        });
        let mut view = None;
        let window = cx.add_window(|window, cx| {
            let content = cx.new(|cx| build(window, cx));
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let mut window = Self {
            cx: VisualTestContext::from_window(window.into(), cx),
            view: view.unwrap(),
            desktop,
        };
        window.settle();
        window
    }

    /// Waits for the background threads, and draws the window.
    pub fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            // The window can have a new size.
            window.bounds_changed(cx);
            window.render_frame(cx);
        });
        self.cx.run_until_parked();
    }

    pub fn press(&mut self, keys: &str) {
        for key in keys.split_whitespace() {
            self.cx.update(|window, cx| window.press(key, cx));
            self.settle();
        }
    }

    /// Holds a key until it repeats.
    pub fn hold(&mut self, key: &str) {
        const REPETITIONS: usize = 3;
        for repetition in 0..=REPETITIONS {
            self.cx
                .update(|window, cx| window.key_down(key, repetition > 0, cx));
            self.settle();
        }
    }

    pub fn release(&mut self, key: &str) {
        self.cx.update(|window, cx| window.key_up(key, cx));
        self.settle();
    }

    pub fn input(&mut self, text: &str) {
        self.cx.update(|window, cx| window.input(text, cx));
        self.settle();
    }

    pub fn click(&mut self, id: impl Into<ElementId>) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.settle();
    }

    pub fn read<T>(&self, read: impl FnOnce(&V, &App) -> T) -> T {
        self.view.read_with(&self.cx, read)
    }

    /// Returns the number of visible messages.
    pub fn notices(&mut self) -> usize {
        self.cx.update(|window, cx| window.notifications(cx).len())
    }

    pub fn has_dialog(&mut self) -> bool {
        self.cx.update(|window, cx| window.has_active_dialog(cx))
    }

    /// Returns whether the last drawing contained an element.
    pub fn has(&mut self, id: impl Into<ElementId>) -> bool {
        self.cx.update(|window, _| window.try_find(id).is_some())
    }
}
