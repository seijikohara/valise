//! Archives for the tests.

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, KeyDownEvent, Keystroke, PlatformInput,
    Render, TestAppContext, VisualTestContext, Window,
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
    pub fn hold(&mut self, key: &'static str) {
        self.press_down(key);
        self.repeat(key);
    }

    /// Presses a key without its release.
    pub fn press_down(&mut self, key: &'static str) {
        self.key_down(key, false);
    }

    /// Repeats a key that is down.
    pub fn repeat(&mut self, key: &'static str) {
        const REPETITIONS: usize = 3;
        for _ in 0..REPETITIONS {
            self.key_down(key, true);
        }
    }

    fn key_down(&mut self, key: &'static str, is_held: bool) {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap().with_simulated_ime(),
            is_held,
            prefer_character_input: false,
        };
        let character = event.keystroke.key_char.clone();
        self.cx.update(|window, cx| {
            let result = window.dispatch_event(PlatformInput::KeyDown(event), cx);
            // macOS types the character if no part of the window uses the key.
            if let Some(character) = character.filter(|_| result.propagate) {
                window.input(&character, cx);
            }
        });
        self.settle();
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

    /// Clicks an element inside another one with the ID `scope`.
    pub fn click_within(&mut self, scope: impl Into<ElementId>, id: impl Into<ElementId>) {
        self.cx
            .update(|window, cx| window.within(scope).click(id, cx));
        self.settle();
    }

    /// Selects a page of the settings.
    pub fn select_page(&mut self, position: usize) {
        self.cx.update(|window, cx| {
            let sidebar = ElementId::from("settings-sidebar");
            let mut items = window.find_all("sidebar-item");
            items.retain(|item| item.path().contains(&sidebar));
            // The parent of the item gets the clicks.
            let [.., row, _] = items[position].path() else {
                panic!("the item is in no row");
            };
            window.click(row.clone(), cx);
        });
        self.settle();
    }

    /// Returns the tree that VoiceOver reads.
    fn accessibility_tree(&mut self) -> serde_json::Value {
        self.cx.simulate_accessibility_activation();
        let tree = self.cx.update(|window, cx| {
            window.render_frame(cx);
            window.debug_a11y_tree_json().unwrap()
        });
        serde_json::from_str(&tree).unwrap()
    }

    /// Returns the names of the elements with a role, as VoiceOver reads them.
    pub fn accessible_names(&mut self, role: &str) -> Vec<String> {
        let tree = self.accessibility_tree();
        let nodes = tree["nodes"].as_object().unwrap().values();
        nodes
            .filter(|node| node["aria"]["role"] == role)
            .filter_map(|node| {
                let aria = &node["aria"];
                let name = aria["label"].as_str().or(aria["value"].as_str());
                name.map(ToOwned::to_owned)
            })
            .collect()
    }

    /// Checks that VoiceOver reads each text as the name, the value, or the description of an
    /// element.
    #[track_caller]
    pub fn expect_spoken(&mut self, texts: &[&str]) {
        let tree = self.accessibility_tree();
        let nodes = tree["nodes"].as_object().unwrap().values();
        let spoken: Vec<&str> = nodes
            .flat_map(|node| ["label", "value", "description"].map(|key| &node["aria"][key]))
            .filter_map(serde_json::Value::as_str)
            .collect();
        for text in texts {
            assert!(spoken.contains(text), "“{text}” is not in {spoken:#?}");
        }
    }

    /// Returns the role of the element with the focus, as VoiceOver reads it.
    pub fn focused_role(&mut self) -> Option<String> {
        self.focused("role")
    }

    fn focused(&mut self, property: &str) -> Option<String> {
        let tree = self.accessibility_tree();
        let focus = tree["gpui_focus"].as_str()?;
        let value = tree["nodes"][focus]["aria"][property].as_str();
        value.map(ToOwned::to_owned)
    }

    /// Moves the focus with the key Tab to the element with a name.
    pub fn tab_to(&mut self, name: &str) {
        const MAX_STEPS: usize = 40;
        for _ in 0..MAX_STEPS {
            self.press("tab");
            if self.focused("label").as_deref() == Some(name) {
                return;
            }
        }
        panic!("the key Tab does not reach “{name}”");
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
