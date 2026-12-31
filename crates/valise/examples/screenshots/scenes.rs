//! The windows in the images, and the steps before each picture.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use crate::demo;
use anyhow::{Context as _, Result};
use gpui_kit::{
    Action, AnyWindowHandle, AppContext as _, Context, ElementId, Entity, HeadlessAppContext,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, PlatformInput, Render, Size, Window,
    WindowAppearance, base::Root, point, px, size, test::TestWindowExt as _,
};
use image::RgbaImage;
use valise::{
    actions::{About, SelectEncoding},
    assets::Assets,
    desktop::Pretend,
    settings::{Destination, Settings, Values},
    theme,
    ui::{
        archive::{self, ArchiveView},
        compress::{self, CompressView},
        extract::{self, ExtractView},
        start::{self, StartView},
    },
};
use valise_core::{CreateFormat, Selection};

/// Draws a scene. The function gets the home folder.
type Draw = fn(&Path, WindowAppearance) -> Result<RgbaImage>;

/// The pictures of the documentation.
pub const DOCUMENTED: &[(&str, Draw)] = &[
    ("content", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        // The keys open the folder "Photos", and select the first picture.
        scene.press("down down down down down right down")?;
        scene.picture()
    }),
    ("encoding", |home, appearance| {
        let path = demo::japanese(home)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.act(SelectEncoding)?;
        scene.picture()
    }),
    ("compress", |home, appearance| {
        compress(home, Values::default(), appearance)?.picture()
    }),
    ("start", |home, appearance| {
        // The other scenes use the first archive too.
        let mut recent = vec![demo::trip(home)?];
        for name in ["Tickets.7z", "旅行の写真.zip"] {
            let path = home.join("Downloads").join(name);
            std::fs::write(&path, "")?;
            recent.push(path);
        }
        let values = Values {
            recent,
            ..Values::default()
        };
        Scene::open(values, start::WINDOW_SIZE, appearance, StartView::new)?.picture()
    }),
];

/// Other states that show problems of the layout.
pub const OTHER: &[(&str, Draw)] = &[
    ("other-settings-extraction", |home, appearance| {
        let values = Values {
            destination: Destination::Folder,
            folder: Some(home.join("Desktop/Trips")),
            ..Values::default()
        };
        settings(values, 0, appearance)
    }),
    ("other-settings-compression", |_, appearance| {
        settings(Values::default(), 1, appearance)
    }),
    ("other-settings-file-types", |_, appearance| {
        settings(Values::default(), 2, appearance)
    }),
    ("other-settings-appearance", |_, appearance| {
        settings(Values::default(), 3, appearance)
    }),
    ("other-settings-wide", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("cmd-,")?;
        scene.picture()
    }),
    ("other-extract", |home, appearance| {
        let folder = home.join(format!("Library/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let values = Values {
            destination: Destination::Folder,
            folder: Some(folder),
            ..Values::default()
        };
        let paths = vec![demo::trip(home)?, demo::japanese(home)?];
        let notes = home.join("Downloads/Notes.zip");
        std::fs::write(&notes, "These are only notes")?;
        let size = extract::window_size(paths.len() + 1, 1.);
        let mut scene = Scene::open(values, size, appearance, |window, cx| {
            ExtractView::new(vec![notes], window, cx)
        })?;
        scene.add_partly(paths)?;
        scene.capture()
    }),
    ("other-extract-ended", |home, appearance| {
        extract(home, Values::default(), appearance)?.picture()
    }),
    ("other-extract-conflict", |home, appearance| {
        let path = demo::trip(home)?;
        let folder = home.join("Downloads/Trip to Kyoto");
        std::fs::create_dir_all(&folder)?;
        let size = extract::window_size(1, 1.);
        let scene = Scene::open(Values::default(), size, appearance, |window, cx| {
            ExtractView::new(vec![path], window, cx)
        })?;
        let picture = scene.picture();
        std::fs::remove_dir(&folder)?;
        picture
    }),
    ("other-extract-deletion", |home, appearance| {
        let path = demo::trip(home)?;
        let folder = home.join("Downloads/Trip to Kyoto");
        std::fs::create_dir_all(&folder)?;
        let size = extract::window_size(1, 1.);
        let mut scene = Scene::open(Values::default(), size, appearance, |window, cx| {
            ExtractView::new(vec![path], window, cx)
        })?;
        *scene
            .desktop
            .replace_error
            .lock()
            .expect("no test thread failed") =
            Some("The volume “Backup” doesn’t have a Trash.".to_owned());
        scene.click("replace")?;
        let picture = scene.picture();
        std::fs::remove_dir(&folder)?;
        picture
    }),
    ("other-drag", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("down down shift-down")?;
        let position = point(px(120.), px(226.));
        let press = PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            ..MouseDownEvent::default()
        });
        let drag = |distance| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: position + point(px(distance), px(distance / 2.)),
                pressed_button: Some(MouseButton::Left),
                ..MouseMoveEvent::default()
            })
        };
        scene.update(|window, cx| {
            window.dispatch_event(press, cx);
        })?;
        scene.update(|window, cx| {
            window.dispatch_event(drag(10.), cx);
            window.dispatch_event(drag(200.), cx);
        })?;
        // Another update would move the pointer to the corner.
        scene.advance(0)?;
        scene.capture()
    }),
    ("other-commands", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("cmd-k")?;
        scene.picture()
    }),
    ("other-about", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.act(About)?;
        scene.picture()
    }),
    ("other-compress-options", |home, appearance| {
        let values = Values {
            format: CreateFormat::SevenZip,
            ..Values::default()
        };
        let mut scene = compress(home, values, appearance)?;
        scene.click("protect")?;
        scene.press("k y o t o")?;
        scene.click("split")?;
        scene.press("end enter")?;
        scene.picture()
    }),
    ("other-compress-sizes", |home, appearance| {
        let mut scene = compress(home, Values::default(), appearance)?;
        scene.click("split")?;
        scene.picture()
    }),
    ("other-compress-empty", |_, appearance| {
        let size = size(px(compress::WIDTH), px(compress::INITIAL_HEIGHT));
        Scene::open(Values::default(), size, appearance, |window, cx| {
            CompressView::new(Vec::new(), window, cx)
        })?
        .picture()
    }),
    ("other-compress-issues", |home, appearance| {
        let mut scene = compress(home, Values::default(), appearance)?;
        scene.click("show-issues")?;
        scene.picture()
    }),
    ("other-compress-exists", |home, appearance| {
        let path = home.join("Documents/Trip to Kyoto/Photos.zip");
        let mut scene = compress(home, Values::default(), appearance)?;
        scene.press("cmd-a P h o t o s")?;
        std::fs::write(&path, "")?;
        scene.press("enter")?;
        std::fs::remove_file(&path)?;
        scene.picture()
    }),
    ("other-compress-done", |home, appearance| {
        let mut scene = compress(home, Values::default(), appearance)?;
        scene.press("cmd-a L u g g a g e")?;
        scene.click("create")?;
        std::fs::remove_file(home.join("Documents/Trip to Kyoto/Luggage.zip"))?;
        scene.picture()
    }),
    ("other-first-start", |_, appearance| {
        Scene::open(
            Values::default(),
            start::WINDOW_SIZE,
            appearance,
            StartView::new,
        )?
        .picture()
    }),
    ("other-no-selection", |home, appearance| {
        archive(&demo::trip(home)?, Values::default(), appearance)?.picture()
    }),
    ("other-source-code", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("cmd-f s p l i t enter")?;
        scene.picture()
    }),
    ("other-selection", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("down down shift-down shift-down shift-down shift-down")?;
        scene.picture()
    }),
    ("other-narrow", |home, appearance| {
        let path = demo::japanese(home)?;
        let mut scene = Scene::open(
            Values::default(),
            archive::MIN_WINDOW_SIZE,
            appearance,
            |window, cx| ArchiveView::new(path, window, cx),
        )?;
        scene.press("down down right down")?;
        scene.picture()
    }),
    ("other-large-text", |home, appearance| {
        let path = demo::long_names(home)?;
        let mut scene = Scene::open(
            large_text(),
            archive::MIN_WINDOW_SIZE,
            appearance,
            |window, cx| ArchiveView::new(path, window, cx),
        )?;
        scene.press("down down down")?;
        scene.picture()
    }),
    ("other-large-encoding", |home, appearance| {
        let path = demo::japanese(home)?;
        let mut scene = Scene::open(
            large_text(),
            archive::MIN_WINDOW_SIZE,
            appearance,
            |window, cx| ArchiveView::new(path, window, cx),
        )?;
        scene.act(SelectEncoding)?;
        // The list scrolls to the selected encoding.
        scene.press("tab down down down down down")?;
        scene.picture()
    }),
    ("other-large-content", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, large_text(), appearance)?;
        scene.press("down down down down down right down")?;
        scene.picture()
    }),
    ("other-large-compress", |home, appearance| {
        compress(home, large_text(), appearance)?.picture()
    }),
    ("other-large-settings-extraction", |home, appearance| {
        let values = Values {
            destination: Destination::Folder,
            folder: Some(home.join("Desktop/Trips")),
            ..large_text()
        };
        settings(values, 0, appearance)
    }),
    ("other-large-settings-compression", |_, appearance| {
        settings(large_text(), 1, appearance)
    }),
    ("other-large-settings-file-types", |_, appearance| {
        settings(large_text(), 2, appearance)
    }),
    ("other-large-settings-appearance", |_, appearance| {
        settings(large_text(), 3, appearance)
    }),
    ("other-large-extract", |home, appearance| {
        extract(home, large_text(), appearance)?.picture()
    }),
    ("other-no-result", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("cmd-f o s a k a")?;
        scene.picture()
    }),
    ("other-password", |home, appearance| {
        let mut scene = archive(&demo::encrypted(home)?, Values::default(), appearance)?;
        scene.press("end up cmd-e")?;
        scene.picture()
    }),
    ("other-locked", |_, appearance| {
        archive(&demo::locked(), Values::default(), appearance)?.picture()
    }),
    ("other-conflicts", |home, appearance| {
        let path = demo::trip(home)?;
        let folder = home.join("Downloads/Trip to Kyoto");
        std::fs::create_dir_all(&folder)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.press("cmd-e")?;
        let picture = scene.picture();
        std::fs::remove_dir(&folder)?;
        picture
    }),
    ("other-changes", |home, appearance| {
        changes(home, Values::default(), appearance)?.picture()
    }),
    ("other-changes-large", |home, appearance| {
        changes(home, large_text(), appearance)?.picture()
    }),
    ("other-changes-narrow", |home, appearance| {
        narrow_changes(home, Values::default(), appearance)?.picture()
    }),
    ("other-changes-narrow-large", |home, appearance| {
        narrow_changes(home, large_text(), appearance)?.picture()
    }),
    ("other-changes-narrow-extracting", |home, appearance| {
        let folder = home.join(format!("Templates/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let mut scene = narrow_changes(home, large_text(), appearance)?;
        scene.extract_partly(folder)?;
        scene.capture()
    }),
    ("other-left-out", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.add(vec![demo::trip_files(home)?])?;
        scene.click("keep-both")?;
        scene.click("show-left-out")?;
        scene.picture()
    }),
    ("other-left-out-large", |home, appearance| {
        let mut scene = narrow_changes(home, large_text(), appearance)?;
        scene.click("show-left-out")?;
        scene.picture()
    }),
    ("other-saved", |home, appearance| {
        let path = home.join("Downloads/Trip.zip");
        std::fs::copy(demo::trip(home)?, &path)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.add(vec![demo::trip_files(home)?])?;
        scene.click("keep-both")?;
        scene.press("cmd-s")?;
        scene.picture()
    }),
    ("other-saved-large", |home, appearance| {
        let path = home.join("Downloads/Trip.zip");
        std::fs::copy(demo::trip(home)?, &path)?;
        let mut scene = narrow(&path, large_text(), appearance)?;
        scene.add(vec![demo::trip_files(home)?])?;
        scene.click("keep-both")?;
        scene.press("cmd-s")?;
        scene.picture()
    }),
    ("other-replace-folder", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.add(vec![demo::trip_files(home)?])?;
        scene.picture()
    }),
    ("other-replace-folder-large", |home, appearance| {
        let mut scene = narrow(&demo::trip(home)?, large_text(), appearance)?;
        scene.add(vec![demo::trip_files(home)?])?;
        scene.picture()
    }),
    ("other-hidden-item", |home, appearance| {
        let path = demo::hidden_item(home)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.press("end cmd-backspace cmd-s")?;
        scene.picture()
    }),
    ("other-hidden-item-large", |home, appearance| {
        let mut scene = narrow(&demo::hidden_item(home)?, large_text(), appearance)?;
        scene.press("end cmd-backspace cmd-s")?;
        scene.picture()
    }),
    ("other-unsaved-archive", |home, appearance| {
        let folder = home.join(format!("Pictures/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let values = Values {
            destination: Destination::Folder,
            folder: Some(folder),
            moves_to_trash: true,
            ..Values::default()
        };
        let mut scene = changes(home, values, appearance)?;
        scene.press("escape cmd-e")?;
        scene.picture()
    }),
    ("other-unsaved-archive-large", |home, appearance| {
        let folder = home.join(format!("Shared/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let values = Values {
            destination: Destination::Folder,
            folder: Some(folder),
            moves_to_trash: true,
            ..large_text()
        };
        let mut scene = narrow_changes(home, values, appearance)?;
        scene.press("escape cmd-e")?;
        scene.picture()
    }),
    ("other-rename", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.press("end f2 / enter")?;
        scene.picture()
    }),
    ("other-add-conflict", |home, appearance| {
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        let file = demo::trip_files(home)?.join("Itinerary.md");
        scene.press("end")?;
        scene.add(vec![file])?;
        scene.picture()
    }),
    ("other-read-only", |_, appearance| {
        let path = demo::read_only();
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.press("home cmd-backspace")?;
        scene.picture()
    }),
    ("other-extracting", |home, appearance| {
        let folder = home.join(format!("Desktop/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let mut scene = archive(&demo::trip(home)?, Values::default(), appearance)?;
        scene.extract_partly(folder)?;
        scene.capture()
    }),
    ("other-extracted", |home, appearance| {
        let folder = home.join(format!("Movies/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let values = Values {
            destination: Destination::Folder,
            folder: Some(folder),
            ..Values::default()
        };
        let mut scene = archive(&demo::trip(home)?, values, appearance)?;
        scene.press("cmd-e")?;
        scene.picture()
    }),
    ("other-refused", |home, appearance| {
        let folder = home.join(format!("Music/{appearance:?}"));
        std::fs::create_dir_all(&folder)?;
        let values = Values {
            destination: Destination::Folder,
            folder: Some(folder),
            ..Values::default()
        };
        let mut scene = archive(&demo::unsafe_paths(home)?, values, appearance)?;
        scene.press("cmd-e")?;
        scene.picture()
    }),
    ("other-unsafe-item", |home, appearance| {
        let path = demo::unsafe_paths(home)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.press("down")?;
        scene.picture()
    }),
    ("other-damaged", |home, appearance| {
        let path = demo::damaged(home)?;
        let mut scene = archive(&path, Values::default(), appearance)?;
        scene.press("cmd-t")?;
        scene.picture()
    }),
    ("other-incomplete", |home, appearance| {
        let path = demo::incomplete(home)?;
        archive(&path, Values::default(), appearance)?.picture()
    }),
    ("other-incomplete-narrow-large", |home, appearance| {
        let path = demo::incomplete(home)?;
        Scene::open(
            large_text(),
            archive::MIN_WINDOW_SIZE,
            appearance,
            |window, cx| ArchiveView::new(path, window, cx),
        )?
        .picture()
    }),
    ("other-unknown", |home, appearance| {
        let path = home.join("Downloads/Notes.zip");
        std::fs::create_dir_all(home.join("Downloads"))?;
        std::fs::write(&path, "no archive")?;
        archive(&path, Values::default(), appearance)?.picture()
    }),
];

/// Returns the settings with the largest text.
fn large_text() -> Values {
    Values {
        text_size: 22,
        ..Values::default()
    }
}

/// Extracts three archives. Two of them have problems, so the window stays open.
fn extract(
    home: &Path,
    values: Values,
    appearance: WindowAppearance,
) -> Result<Scene<ExtractView>> {
    let folder = home.join(format!("Public/{appearance:?}"));
    std::fs::create_dir_all(&folder)?;
    let values = Values {
        destination: Destination::Folder,
        folder: Some(folder),
        ..values
    };
    // The example creates the folder of the archives together with the first one.
    let (damaged, trip) = (demo::damaged(home)?, demo::trip(home)?);
    let notes = home.join("Downloads/Notes.zip");
    std::fs::write(&notes, "These are only notes")?;
    let paths = vec![damaged, notes, trip];
    let size = extract::window_size(paths.len(), 1.);
    Scene::open(values, size, appearance, |window, cx| {
        ExtractView::new(paths, window, cx)
    })
}

/// Shows a page of the settings in front of the first window.
fn settings(values: Values, page: usize, appearance: WindowAppearance) -> Result<RgbaImage> {
    const UTILITY: &str = "/System/Library/CoreServices/Applications/Archive Utility.app";
    let size = start::window_size(f32::from(values.text_size) / 16.);
    let mut scene = Scene::open(values, size, appearance, StartView::new)?;
    for extension in ["zip", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz"] {
        scene.set_apps(extension, &[UTILITY]);
    }
    for extension in ["7z", "rar", "lzh", "lha", "zst", "tzst"] {
        scene.set_apps(extension, &["/Applications/Valise.app"]);
    }
    scene.press("cmd-,")?;
    scene.update(|window, cx| {
        let mut items = window.find_all("sidebar-item");
        items.retain(|item| item.path().contains(&"settings-sidebar".into()));
        // The parent of the item gets the clicks.
        if let [.., row, _] = items[page].path() {
            window.click(row.clone(), cx);
        }
    })?;
    scene.picture()
}

/// Opens the window for a new archive.
fn compress(
    home: &Path,
    values: Values,
    appearance: WindowAppearance,
) -> Result<Scene<CompressView>> {
    let trip = demo::trip_files(home)?;
    let items = vec![
        trip.join("Photos"),
        trip.join("Tickets"),
        trip.join("Itinerary.md"),
        demo::notes(home)?,
    ];
    let size = size(px(compress::WIDTH), px(compress::INITIAL_HEIGHT));
    Scene::open(values, size, appearance, |window, cx| {
        CompressView::new(items, window, cx)
    })
}

/// Shows an archive with changes of each kind.
fn changes(
    home: &Path,
    values: Values,
    appearance: WindowAppearance,
) -> Result<Scene<ArchiveView>> {
    let mut scene = archive(&demo::trip(home)?, values, appearance)?;
    let files = vec![
        demo::notes(home)?,
        demo::trip_files(home)?.join("Photos/Tea house.jpg"),
    ];
    scene.press("end")?;
    scene.add(files)?;
    scene.press("cmd-backspace up f2 cmd-a R o u t e s . g p x enter up")?;
    Ok(scene)
}

/// Shows many changes in the smallest window.
fn narrow_changes(
    home: &Path,
    values: Values,
    appearance: WindowAppearance,
) -> Result<Scene<ArchiveView>> {
    let mut scene = narrow(&demo::trip(home)?, values, appearance)?;
    let trip = demo::trip_files(home)?;
    let photos = trip.join("Photos");
    let files = vec![
        demo::notes(home)?,
        photos.join("Tea house.jpg"),
        photos.join("Night train.jpg"),
        photos.join("Arashiyama.jpg"),
        photos.join("Kinkaku-ji.jpg"),
        trip,
    ];
    scene.press("end")?;
    scene.add(files)?;
    scene.press("cmd-backspace up")?;
    Ok(scene)
}

/// Opens the smallest window of an archive.
fn narrow(path: &Path, values: Values, appearance: WindowAppearance) -> Result<Scene<ArchiveView>> {
    let path = path.to_owned();
    Scene::open(
        values,
        archive::MIN_WINDOW_SIZE,
        appearance,
        |window, cx| ArchiveView::new(path, window, cx),
    )
}

/// Opens the window of an archive.
fn archive(
    path: &Path,
    values: Values,
    appearance: WindowAppearance,
) -> Result<Scene<ArchiveView>> {
    let path = path.to_owned();
    Scene::open(values, archive::WINDOW_SIZE, appearance, |window, cx| {
        ArchiveView::new(path, window, cx)
    })
}

/// An open window.
struct Scene<V> {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<V>,
    desktop: Rc<Pretend>,
}

impl<V: Render> Scene<V> {
    fn open(
        values: Values,
        size: Size<Pixels>,
        appearance: WindowAppearance,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> Result<Self> {
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(Assets), || {
            gpui_kit::platform::current_headless_renderer()
        });
        // The windows wait for real files.
        cx.allow_parking();
        let desktop = Rc::new(Pretend::default());
        cx.update(|cx| {
            Settings::temporary(values, cx);
            valise::init(desktop.clone(), cx);
            cx.set_reduce_motion(true);
        });
        let mut content = None;
        let window = cx.open_window(size, |window, cx| {
            let view = cx.new(|cx| build(window, cx));
            content = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })?;
        cx.run_until_parked();
        // GPUI announces the appearance of a new window, which selects the theme.
        cx.update(|cx| theme::apply(appearance, cx));
        Ok(Self {
            cx,
            window: window.into(),
            view: content.context("The window has a content")?,
            desktop,
        })
    }

    /// Defines the apps for files with an extension.
    fn set_apps(&self, extension: &str, apps: &[&str]) {
        let apps = apps.iter().map(PathBuf::from).collect();
        let mut known = self.desktop.apps.borrow_mut();
        known.insert(extension.to_owned(), apps);
    }

    /// Lets the window draw, and performs a step.
    fn update(&mut self, act: impl FnOnce(&mut Window, &mut gpui_kit::App)) -> Result<()> {
        self.cx.update_window(self.window, |_, window, cx| {
            // The window can have a new size.
            window.bounds_changed(cx);
            window.draw(cx).clear(cx);
            act(window, cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    /// Runs a command of the menu.
    fn act(&mut self, action: impl Action) -> Result<()> {
        self.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx))
    }

    /// Presses keys, one after the other.
    fn press(&mut self, keys: &str) -> Result<()> {
        for key in keys.split_whitespace() {
            self.update(|window, cx| {
                window.press(key, cx);
            })?;
        }
        Ok(())
    }

    fn click(&mut self, id: impl Into<ElementId>) -> Result<()> {
        self.update(|window, cx| {
            window.click(id, cx);
        })
    }

    /// Draws the window as often as the layout needs it.
    fn picture(mut self) -> Result<RgbaImage> {
        // A part of the layout needs the size from the previous drawing.
        for _ in 0..3 {
            self.update(|_, _| {})?;
        }
        self.capture()
    }

    /// Runs a number of tasks, and draws the window.
    fn advance(&mut self, steps: usize) -> Result<()> {
        for _ in 0..steps {
            self.cx.background_executor().tick();
        }
        self.cx
            .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx))
    }

    fn capture(mut self) -> Result<RgbaImage> {
        self.cx.capture_screenshot(self.window)
    }
}

impl Scene<ExtractView> {
    /// Adds archives, and stops after a part of the messages.
    fn add_partly(&mut self, paths: Vec<PathBuf>) -> Result<()> {
        const STEPS: usize = 6;
        let view = self.view.clone();
        self.cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| view.add(paths, window, cx));
        })?;
        self.advance(STEPS)
    }
}

impl Scene<ArchiveView> {
    /// Adds files to the archive without the panel of macOS.
    fn add(&mut self, files: Vec<PathBuf>) -> Result<()> {
        let view = self.view.clone();
        self.update(|window, cx| {
            view.update(cx, |view, cx| view.add_paths(files, window, cx));
        })
    }

    /// Starts an extraction, and stops after a part of the messages.
    fn extract_partly(&mut self, folder: PathBuf) -> Result<()> {
        const STEPS: usize = 3;
        self.update(|_, _| {})?;
        let view = self.view.clone();
        self.cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                if let Some(archive) = view.archive().cloned() {
                    view.start_job(archive, Selection::All, folder, window, cx);
                }
            });
        })?;
        self.advance(STEPS)
    }
}
