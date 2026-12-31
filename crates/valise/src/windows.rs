//! The windows of the app, and the files that they show.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Entity, Global, PathPromptOptions,
    Pixels, Render, Size, Subscription, TitlebarOptions, WeakEntity, Window, WindowBounds,
    WindowOptions,
    component::{Theme, TitleBar},
    point, px, size,
};
use valise_core::Recovery;

use crate::{
    desktop, format,
    model::kind::is_archive,
    settings::{OnOpen, Settings},
    theme,
    ui::{
        archive::{self, ArchiveView},
        compress::{self, CompressView},
        extract::{self, ExtractView},
        recovery,
        start::{self, StartView},
    },
    work,
};

/// The distance of the window buttons from the corner. The buttons are in the
/// middle of the title bar.
const WINDOW_BUTTONS: (f32, f32) = (16., 17.);

/// The distance between two new windows, so that the user sees both titles.
const CASCADE: f32 = 24.;
/// The number of windows after which the next one appears in the middle again.
const CASCADE_LENGTH: usize = 6;

/// The windows by their content.
#[derive(Default)]
struct Windows {
    start: Option<AnyWindowHandle>,
    /// The windows of the archives. A window without a handle appears soon.
    archives: HashMap<PathBuf, Option<AnyWindowHandle>>,
    extraction: Extraction,
    /// The number of windows that macOS has not created yet.
    opening: usize,
}

impl Global for Windows {}

/// The window that extracts archives without showing their content.
#[derive(Default)]
enum Extraction {
    #[default]
    None,
    /// macOS creates the window. These archives came later.
    Opening(Vec<PathBuf>),
    Open(AnyWindowHandle, WeakEntity<ExtractView>),
}

/// Follows the windows. The app quits after the user closed the last one.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.on_window_closed(|cx, id| {
        let windows = cx.global_mut::<Windows>();
        windows.start.take_if(|window| window.window_id() == id);
        windows
            .archives
            .retain(|_, window| window.is_none_or(|window| window.window_id() != id));
        if matches!(&windows.extraction, Extraction::Open(window, _) if window.window_id() == id) {
            windows.extraction = Extraction::None;
        }
        quit_without_windows(cx);
    })
    .detach();
}

fn quit_without_windows(cx: &App) {
    if !has_windows(cx) {
        cx.quit();
    }
}

/// Returns whether the app shows a window, or creates one.
pub fn has_windows(cx: &App) -> bool {
    cx.global::<Windows>().opening > 0 || !cx.windows().is_empty()
}

/// Shows the window without an archive.
pub fn show_start(cx: &mut App) {
    if let Some(window) = cx.global::<Windows>().start {
        activate(window, cx);
        return;
    }
    let size = start::window_size(theme::text_scale(cx));
    let options = options("Valise", size, None, cx);
    open_window(options, cx, StartView::new, |window, _, cx| {
        cx.global_mut::<Windows>().start = Some(window)
    });
}

/// Completes the operations that a crash of an earlier run ended, and reports the items
/// that it moved. An operation of this run can start at any time.
pub fn recover(cx: &mut App) {
    let Some(folder) = desktop::get(cx).recovery_folder() else {
        return;
    };
    let work = cx.background_spawn(async move { valise_core::recover(&folder) });
    cx.spawn(async move |cx| {
        let recovery = work.await;
        if !(recovery.restored.is_empty() && recovery.failures.is_empty()) {
            cx.update(|cx| report_recovery(recovery, cx));
        }
    })
    .detach();
}

/// Shows the report in a window that stays open. The first window closes itself when an
/// archive appears.
fn report_recovery(recovery: Recovery, cx: &mut App) {
    let size = start::window_size(theme::text_scale(cx));
    let options = options("Valise", size, None, cx);
    open_window(options, cx, StartView::new, move |window, _, cx| {
        // The user can close the window in the meantime.
        let _ = window.update(cx, |_, window, cx| {
            recovery::report(&recovery, window, cx);
        });
    });
}

/// Performs what the settings demand for files from the Finder or the Dock.
pub fn receive_from_finder(paths: &[PathBuf], cx: &mut App) {
    let extracts = Settings::get(cx).on_open == OnOpen::Extract;
    if extracts && paths.iter().all(|path| is_archive(path)) {
        extract(paths.to_vec(), cx);
    } else {
        receive(paths, cx);
    }
}

/// Extracts archives without showing their content. One window lists all of them.
pub fn extract(paths: Vec<PathBuf>, cx: &mut App) {
    if paths.is_empty() {
        return;
    }
    Settings::update(cx, |values| {
        for path in &paths {
            values.remember(path);
        }
    });
    match &mut cx.global_mut::<Windows>().extraction {
        Extraction::Opening(waiting) => waiting.extend(paths),
        Extraction::Open(window, view) => {
            let (window, view) = (*window, view.clone());
            // The window can close in the meantime.
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.add(paths, window, cx))
            });
            activate(window, cx);
        }
        state @ Extraction::None => {
            *state = Extraction::Opening(Vec::new());
            let size = extract::window_size(paths.len(), theme::text_scale(cx));
            let options = options("Extracting", size, None, cx);
            open_window(
                options,
                cx,
                |window, cx| ExtractView::new(paths, window, cx),
                |window, view, cx| {
                    let view = view.downgrade();
                    // A small archive can be ready before this function runs.
                    let state = match window.update(cx, |_, _, _| ()) {
                        Ok(()) => Extraction::Open(window, view.clone()),
                        Err(_) => Extraction::None,
                    };
                    let windows = cx.global_mut::<Windows>();
                    let previous = std::mem::replace(&mut windows.extraction, state);
                    if let Extraction::Opening(waiting) = previous {
                        extract(waiting, cx);
                    }
                    close_start(cx);
                },
            );
        }
    }
}

/// Opens the archives in a list of files. If the list contains another file or a
/// folder, the app compresses all of them.
pub fn receive(paths: &[PathBuf], cx: &mut App) {
    if paths.iter().all(|path| is_archive(path)) {
        for path in paths {
            open(path.clone(), cx);
        }
    } else {
        compress(paths.to_vec(), cx);
    }
}

/// Lets the user select archives, and shows their content.
pub fn select_archives(cx: &mut App) {
    select(false, "Open", cx, |paths, cx| {
        for path in paths {
            open(path, cx);
        }
    });
}

/// Lets the user select files and folders, and shows the options of an archive.
pub fn select_files(cx: &mut App) {
    select(true, "Compress", cx, compress);
}

fn select(
    directories: bool,
    button: &'static str,
    cx: &mut App,
    act: impl FnOnce(Vec<PathBuf>, &mut App) + 'static,
) {
    let selection = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories,
        multiple: true,
        prompt: Some(button.into()),
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok(Ok(Some(paths))) = selection.await {
            cx.update(|cx| act(paths, cx));
        }
    })
    .detach();
}

/// Shows the content of an archive. An archive has only one window.
pub fn open(path: PathBuf, cx: &mut App) {
    Settings::update(cx, |values| values.remember(&path));
    let key = path.canonicalize().unwrap_or_else(|_| path.clone());
    let windows = cx.global_mut::<Windows>();
    if let Some(window) = windows.archives.get(&key) {
        if let Some(window) = *window {
            activate(window, cx);
        }
        return;
    }
    let position = windows.archives.len() % CASCADE_LENGTH;
    windows.archives.insert(key.clone(), None);
    let size = Settings::get(cx)
        .window_size
        .map_or(archive::WINDOW_SIZE, |(width, height)| {
            size(px(width), px(height)).max(&archive::MIN_WINDOW_SIZE)
        });
    let mut options = options(
        &format::name(&path),
        size,
        Some(archive::MIN_WINDOW_SIZE),
        cx,
    );
    if let Some(WindowBounds::Windowed(bounds)) = &mut options.window_bounds {
        #[expect(clippy::cast_precision_loss, reason = "the number is small")]
        let distance = px(CASCADE * position as f32);
        bounds.origin += point(distance, distance);
    }
    open_window(
        options,
        cx,
        {
            let path = path.clone();
            move |window, cx| {
                window.set_document_path(Some(&path));
                ArchiveView::new(path, window, cx)
            }
        },
        move |window, _, cx| {
            let windows = cx.global_mut::<Windows>();
            windows.archives.insert(key, Some(window));
            close_start(cx);
        },
    );
}

/// Remembers the size of the window of an archive for the next one.
pub fn remember_size(size: Size<Pixels>, cx: &mut App) {
    let size = (f32::from(size.width), f32::from(size.height));
    Settings::update(cx, |values| values.window_size = Some(size));
}

/// Closes the window without an archive after another one appeared.
fn close_start(cx: &mut App) {
    if let Some(start) = cx.global_mut::<Windows>().start.take() {
        let _ = start.update(cx, |_, window, _| window.remove_window());
    }
}

/// Shows the options of a new archive with these files.
pub fn compress(paths: Vec<PathBuf>, cx: &mut App) {
    let size = size(px(compress::WIDTH), px(compress::INITIAL_HEIGHT));
    let options = options("New archive", size, None, cx);
    open_window(
        options,
        cx,
        |window, cx| CompressView::new(paths, window, cx),
        |_, _, cx| close_start(cx),
    );
}

/// Changes the colors together with macOS.
pub fn follow_appearance<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Subscription {
    cx.observe_window_appearance(window, |_, window, cx| {
        theme::apply(window.appearance(), cx);
    })
}

/// Resizes a window with a fixed size after a change of the text size. `size` gets the
/// result of [`theme::text_scale`].
pub fn follow_text_size<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    size: impl Fn(&V, f32) -> Size<Pixels> + 'static,
) -> Subscription {
    let mut previous = theme::text_scale(cx);
    cx.observe_global_in::<Theme>(window, move |this, window, cx| {
        let scale = theme::text_scale(cx);
        // The colors also belong to the theme.
        if std::mem::replace(&mut previous, scale) != scale {
            window.resize(size(this, scale));
        }
    })
}

fn activate(window: AnyWindowHandle, cx: &mut App) {
    // The call can come from an update of the same window.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
    });
}

fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    register: impl FnOnce(AnyWindowHandle, Entity<V>, &mut App) + 'static,
) {
    cx.global_mut::<Windows>().opening += 1;
    let window = gpui_kit::open_window(options, cx, |window, cx| {
        window.on_window_should_close(cx, work::can_close);
        cx.new(|cx| build(window, cx))
    });
    cx.spawn(async move |cx| {
        let window = window.await;
        cx.update(|cx| {
            cx.global_mut::<Windows>().opening -= 1;
            match window {
                Ok((window, view)) => {
                    register(window, view, cx);
                    cx.activate(true);
                }
                Err(error) => log::error!("macOS did not create the window: {error:#}"),
            }
            quit_without_windows(cx);
        })
    })
    .detach();
}

fn options(
    title: &str,
    size: Size<Pixels>,
    minimum: Option<Size<Pixels>>,
    cx: &App,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size, cx)),
        window_min_size: minimum,
        is_resizable: minimum.is_some(),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_owned().into()),
            traffic_light_position: Some(point(px(WINDOW_BUTTONS.0), px(WINDOW_BUTTONS.1))),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui_kit::{TestAppContext, test::TestWindowExt as _};

    use super::*;
    use crate::{
        desktop::Pretend,
        settings::Values,
        testing::{archive_file, folder, write},
    };

    fn count(cx: &mut TestAppContext) -> usize {
        cx.run_until_parked();
        cx.update(|cx| cx.windows().len())
    }

    #[gpui_kit::test]
    fn an_archive_has_one_window(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = folder();
        let archive = |name| archive_file(folder.path(), name, &[("a.txt", b"a")]);
        let (first, second) = (archive("a.zip"), archive("b.zip"));
        let plan = folder.path().join("plan.txt");
        write(&plan, b"Monday");
        cx.update(|cx| {
            Settings::temporary(Values::default(), cx);
            crate::init(Rc::new(Pretend::default()), cx);
            show_start(cx);
        });
        assert_eq!(count(cx), 1);
        cx.update(|cx| receive(&[first.clone(), second.clone()], cx));
        // The first window closes.
        assert_eq!(count(cx), 2);
        cx.update(|cx| {
            open(first.clone(), cx);
            assert_eq!(Settings::get(cx).recent, [first.clone(), second]);
        });
        assert_eq!(count(cx), 2);
        // The app compresses a list with another file.
        cx.update(|cx| receive(&[first, plan], cx));
        assert_eq!(count(cx), 3);
    }

    #[gpui_kit::test]
    fn the_app_reports_the_items_after_a_crash(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = folder();
        // The state after a crash during the replacement of "plan.txt".
        let (records, target) = (folder.path().join("records"), folder.path().join("target"));
        let hidden = target.join(".valise-test");
        write(&hidden.join("Replaced items/plan.txt"), b"old");
        write(&target.join("plan.txt"), b"new");
        let hidden = hidden.canonicalize().unwrap();
        write(
            &records.join("unfinished-test"),
            hidden.as_os_str().as_encoded_bytes(),
        );
        let start = |records: &std::path::Path, cx: &mut TestAppContext| {
            let desktop = Pretend {
                recovery_folder: Some(records.to_owned()),
                ..Pretend::default()
            };
            cx.update(|cx| {
                Settings::temporary(Values::default(), cx);
                crate::init(Rc::new(desktop), cx);
                recover(cx);
            });
        };
        start(&records, cx);
        assert_eq!(count(cx), 1);
        let has_button = cx.update(|cx| {
            let window = cx.windows()[0];
            window.update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("show-in-finder").is_some()
            })
        });
        assert!(has_button.unwrap());
        let returned = std::fs::read(target.join("plan 2.txt")).unwrap();
        assert_eq!(returned, b"old");
        assert!(!hidden.exists());
        // An archive that opens later does not close the report.
        let archive = archive_file(folder.path(), "a.zip", &[("a.txt", b"a")]);
        cx.update(|cx| open(archive, cx));
        assert_eq!(count(cx), 2);
    }

    #[gpui_kit::test]
    fn a_start_without_a_crash_has_no_report(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = folder();
        let desktop = Pretend {
            recovery_folder: Some(folder.path().join("records")),
            ..Pretend::default()
        };
        cx.update(|cx| {
            Settings::temporary(Values::default(), cx);
            crate::init(Rc::new(desktop), cx);
            recover(cx);
        });
        assert_eq!(count(cx), 0);
    }

    #[gpui_kit::test]
    fn the_finder_can_extract_at_once(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = folder();
        let archives = ["a", "b", "c"]
            .map(|name| archive_file(folder.path(), &format!("{name}.zip"), &[(name, b"a")]));
        cx.update(|cx| {
            let values = Values {
                on_open: OnOpen::Extract,
                ..Values::default()
            };
            Settings::temporary(values, cx);
            crate::init(Rc::new(Pretend::default()), cx);
            show_start(cx);
        });
        assert_eq!(count(cx), 1);
        cx.update(|cx| {
            receive_from_finder(&archives[..2], cx);
            // The same window gets the archive that comes later.
            receive_from_finder(&archives[2..], cx);
            assert_eq!(Settings::get(cx).recent.len(), 3);
        });
        // The window closes after the last archive.
        assert_eq!(count(cx), 0);
        for name in ["a", "b", "c"] {
            assert!(folder.path().join(name).exists(), "{name}");
        }
        // Each archive can be extracted again. The existing item is a question.
        cx.update(|cx| receive_from_finder(&archives[..1], cx));
        assert_eq!(count(cx), 1);
        cx.update(|cx| extract(vec![archives[1].clone()], cx));
        assert_eq!(count(cx), 1);
    }
}
