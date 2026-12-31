//! Operations that run in a background thread for a window.

use std::{
    cell::{Cell, OnceCell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak as LocalWeak},
    sync::{Arc, Weak},
    time::Duration,
};

use futures_channel::mpsc;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Global, Task, Window, WindowId,
};
use valise_core::{Control, Progress};

use crate::{
    format,
    ui::dialogs::{Question, ask},
};

/// The time between two looks at a canceled operation.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Work in a background thread. The end of its owner cancels it.
#[derive(Debug)]
pub struct Work {
    control: Control,
    _tasks: [Task<()>; 2],
}

/// The operations and the unsaved changes of all windows. All clones share the lists, so
/// that AppKit can ask for them while GPUI updates the app.
#[derive(Clone, Default)]
struct Running {
    entries: Rc<RefCell<Vec<Entry>>>,
    /// The windows with unsaved changes. The owner of the changes keeps the other end.
    unsaved: Rc<RefCell<Vec<Mark>>>,
}

/// A mark for changes that the user did not save. The window does not close before the
/// end of the mark without a question.
#[derive(Debug)]
pub struct Unsaved(Rc<UnsavedArchive>);

/// An archive with changes that the user did not save.
#[derive(Debug)]
struct UnsavedArchive {
    path: PathBuf,
    /// The number of changes.
    count: Cell<usize>,
}

/// A window with unsaved changes. The value ends together with the changes.
type Mark = (AnyWindowHandle, LocalWeak<UnsavedArchive>);

impl Global for Running {}

#[derive(Clone)]
struct Entry {
    window: AnyWindowHandle,
    control: Control,
    /// The thread owns the other end until it has removed its unfinished files.
    thread: Weak<()>,
}

/// The open questions whether a window or the app can close.
#[derive(Default)]
struct Asking(Vec<Asked>);

impl Global for Asking {}

struct Asked {
    then: Then,
    /// The window that shows the question.
    window: AnyWindowHandle,
    /// The question and its effect own the other end.
    token: LocalWeak<()>,
}

/// The question of AppKit whether the app can quit now.
///
/// The command Quit of the Dock and a logout do not use the action Quit. They reach the
/// app only in this way. GPUI also asks after `App::quit`.
#[derive(Clone, Default)]
pub struct QuitQuestion {
    /// The app and its operations. No value means that the app did not start yet.
    app: Rc<OnceCell<(AsyncApp, Running)>>,
}

/// What the app does after the end of the operations.
#[derive(Clone, Copy, Debug)]
enum Then {
    CloseWindow(AnyWindowHandle),
    Quit,
}

impl Then {
    /// Returns the window that closes. The end of the app closes all windows.
    fn window(self) -> Option<WindowId> {
        match self {
            Self::CloseWindow(window) => Some(window.window_id()),
            Self::Quit => None,
        }
    }
}

impl Running {
    /// Returns the operations of a window, or of all windows.
    fn entries(&self, window: Option<WindowId>) -> Vec<Entry> {
        self.entries
            .borrow()
            .iter()
            .filter(|entry| {
                entry.thread.strong_count() > 0
                    && window.is_none_or(|window| entry.window.window_id() == window)
            })
            .cloned()
            .collect()
    }

    /// Returns the archives with unsaved changes in a window, or in all windows.
    fn unsaved(&self, window: Option<WindowId>) -> Vec<(AnyWindowHandle, Rc<UnsavedArchive>)> {
        self.unsaved
            .borrow()
            .iter()
            .filter(|(handle, _)| window.is_none_or(|window| handle.window_id() == window))
            .filter_map(|(handle, mark)| Some((*handle, mark.upgrade()?)))
            .collect()
    }

    /// Returns whether the end of a window, or of the app, has no other effect.
    fn is_idle(&self, window: Option<WindowId>) -> bool {
        self.entries(window).is_empty() && self.unsaved(window).is_empty()
    }
}

impl QuitQuestion {
    /// Makes AppKit ask. The app must not run yet.
    pub fn install(&self) {
        let question = self.clone();
        if !valise_macos::ask_before_quit(move || question.can_quit()) {
            log::error!("the app cannot ask the user before macOS ends it");
        }
    }

    /// Looks at the operations of the app from now on.
    pub fn follow(&self, cx: &mut App) {
        let running = cx.default_global::<Running>().clone();
        // The app starts only once.
        let _ = self.app.set((cx.to_async(), running));
    }

    /// Returns whether no operation runs and all changes are saved. Otherwise a window asks
    /// the user, and the app quits after the answer.
    pub(crate) fn can_quit(&self) -> bool {
        let Some((app, running)) = self.app.get() else {
            return true;
        };
        if running.is_idle(None) {
            return true;
        }
        // GPUI can update the app at this moment, so the question follows later.
        app.spawn(async move |cx| cx.update(quit)).detach();
        false
    }
}

impl Work {
    /// Starts an operation that changes files. The window does not close before the
    /// end of the operation without a question.
    ///
    /// The function calls `perform` in a background thread, and the other functions
    /// in the thread of the windows.
    pub fn start<V: 'static, T: Send + 'static>(
        window: &Window,
        cx: &mut Context<V>,
        perform: impl FnOnce(&Control) -> T + Send + 'static,
        on_progress: impl Fn(&mut V, Progress, &mut Context<V>) + 'static,
        on_end: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        let token = Arc::new(());
        let work = Self::read(
            window,
            cx,
            {
                let token = token.clone();
                move |control| {
                    let result = perform(control);
                    drop(token);
                    result
                }
            },
            on_progress,
            on_end,
        );
        let mut running = cx.default_global::<Running>().entries.borrow_mut();
        running.retain(|entry| entry.thread.strong_count() > 0);
        running.push(Entry {
            window: window.window_handle(),
            control: work.control.clone(),
            thread: Arc::downgrade(&token),
        });
        work
    }

    /// Starts work that only reads. The window can close at any time.
    pub fn read<V: 'static, T: Send + 'static>(
        window: &Window,
        cx: &mut Context<V>,
        perform: impl FnOnce(&Control) -> T + Send + 'static,
        on_progress: impl Fn(&mut V, Progress, &mut Context<V>) + 'static,
        on_end: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        let (sender, mut reports) = mpsc::unbounded();
        let control = Control::new(move |progress| {
            // The window can be closed.
            let _ = sender.unbounded_send(progress);
        });
        let result = cx.background_spawn({
            let control = control.clone();
            async move { perform(&control) }
        });
        let progress = cx.spawn(async move |this, cx| {
            while let Ok(progress) = reports.recv().await {
                if this
                    .update(cx, |this, cx| on_progress(this, progress, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let end = cx.spawn_in(window, async move |this, cx| {
            let result = result.await;
            let _ = this.update_in(cx, |this, window, cx| on_end(this, result, window, cx));
        });
        Self {
            control,
            _tasks: [progress, end],
        }
    }

    /// Ends the operation as soon as possible. The operation returns an error.
    pub fn cancel(&self) {
        self.control.cancel();
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

fn running(window: Option<WindowId>, cx: &mut App) -> Vec<Entry> {
    cx.default_global::<Running>().entries(window)
}

impl Unsaved {
    /// Updates the number of changes.
    pub fn set_count(&self, count: usize) {
        self.0.count.set(count);
    }
}

/// Marks the changes of an archive in a window that the user did not save.
pub fn mark_unsaved(archive: &Path, count: usize, window: &Window, cx: &mut App) -> Unsaved {
    let mark = Rc::new(UnsavedArchive {
        path: real_path(archive),
        count: Cell::new(count),
    });
    let mut unsaved = cx.default_global::<Running>().unsaved.borrow_mut();
    unsaved.retain(|(_, mark)| mark.strong_count() > 0);
    unsaved.push((window.window_handle(), Rc::downgrade(&mark)));
    Unsaved(mark)
}

/// Returns whether a window contains unsaved changes of an archive with these files.
pub fn has_unsaved(files: &[PathBuf], cx: &mut App) -> bool {
    let unsaved = cx.default_global::<Running>().unsaved(None);
    let is_unsaved = |path| unsaved.iter().any(|(_, archive)| archive.path == path);
    files.iter().any(|file| is_unsaved(real_path(file)))
}

/// Returns the path without links, so that two paths of a file are equal.
fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Returns the open questions, and forgets the others.
fn asked(cx: &mut App) -> &mut Vec<Asked> {
    let asked = &mut cx.default_global::<Asking>().0;
    asked.retain(|asked| asked.token.strong_count() > 0);
    asked
}

/// Notes a question. The question lives as long as the result.
fn note_question(then: Then, window: AnyWindowHandle, cx: &mut App) -> Rc<()> {
    let token = Rc::new(());
    asked(cx).push(Asked {
        then,
        window,
        token: Rc::downgrade(&token),
    });
    token
}

/// Returns whether a window can close now. If an operation runs, or if changes are not
/// saved, the window asks the user. The command has no effect during such a question.
pub fn can_close(window: &mut Window, cx: &mut App) -> bool {
    let handle = window.window_handle();
    if asked(cx).iter().any(|asked| asked.window == handle) {
        return false;
    }
    let running = cx.default_global::<Running>();
    if running.is_idle(Some(handle.window_id())) {
        return true;
    }
    let then = Then::CloseWindow(handle);
    let token = note_question(then, handle, cx);
    confirm(then, token, false, window, cx);
    false
}

/// Closes the app. If an operation runs, or if changes are not saved, a window asks the
/// user.
pub fn quit(cx: &mut App) {
    let running = cx.default_global::<Running>().clone();
    if running.is_idle(None) {
        cx.quit();
        return;
    }
    let mut asked = asked(cx).iter();
    if let Some(asked) = asked.find(|asked| matches!(asked.then, Then::Quit)) {
        let window = asked.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        });
        return;
    }
    let windows = cx.windows();
    let entries = running.entries(None).into_iter().map(|entry| entry.window);
    let unsaved = running.unsaved(None).into_iter().map(|(window, _)| window);
    let mut candidates = entries.chain(unsaved);
    let Some(window) = candidates.find(|window| windows.contains(window)) else {
        // Nobody can answer, and the closed window canceled its operation.
        stop(Then::Quit, Rc::default(), cx);
        return;
    };
    let token = note_question(Then::Quit, window, cx);
    // The command comes from an update of the window.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            confirm(Then::Quit, token, false, window, cx);
        });
    });
}

/// Asks the user. `token` lives as long as the question and its effect. `is_repeated` means
/// that the user answered an earlier question about fewer changes.
fn confirm(then: Then, token: Rc<()>, is_repeated: bool, window: &mut Window, cx: &mut App) {
    let mut question = question(then, cx);
    if is_repeated {
        let text = &question.text;
        question.text =
            format!("The number of unsaved changes grew after the last question. {text}").into();
    }
    let unsaved = cx.default_global::<Running>().unsaved(then.window());
    let known: Vec<_> = unsaved
        .iter()
        .map(|(_, archive)| (Rc::downgrade(archive), archive.count.get()))
        .collect();
    let on_confirm = move |window: &mut Window, cx: &mut App| {
        // The user can change an archive in another window during the question.
        let unsaved = cx.default_global::<Running>().unsaved(then.window());
        let is_known = |archive: &Rc<UnsavedArchive>| {
            known.iter().any(|(known, count)| {
                known.as_ptr() == Rc::as_ptr(archive) && archive.count.get() <= *count
            })
        };
        if unsaved.iter().all(|(_, archive)| is_known(archive)) {
            stop(then, token.clone(), cx);
        } else {
            confirm(then, token.clone(), true, window, cx);
        }
    };
    ask(question, window, cx, on_confirm, |_, _| {});
}

/// Describes what the user loses.
fn question(then: Then, cx: &mut App) -> Question {
    let running = cx.default_global::<Running>();
    let window = then.window();
    let unsaved = running.unsaved(window);
    let count = unsaved.iter().map(|(_, archive)| archive.count.get()).sum();
    let changes = format::count(count, "unsaved change");
    if running.entries(window).is_empty() {
        let text = match unsaved.len() {
            0 | 1 => format!(
                "The archive has {changes}. Valise discards the changes, and the archive stays \
                 the same."
            ),
            archives => format!(
                "{} have {changes}. Valise discards the changes, and the archives stay the same.",
                format::count(archives, "archive")
            ),
        };
        let text = text.into();
        return match then {
            Then::CloseWindow(_) => Question {
                title: "Close the window without saving?".into(),
                text,
                button: "Discard and close".into(),
            },
            Then::Quit => Question {
                title: "Quit without saving?".into(),
                text,
                button: "Discard and quit".into(),
            },
        };
    }
    let (title, text, button) = match then {
        Then::CloseWindow(_) => (
            "Stop the operation?",
            "The operation in this window is not complete. Valise removes the unfinished files.",
            "Stop and close",
        ),
        Then::Quit => (
            "Stop the operations and quit?",
            "At least one operation is not complete. Valise removes the unfinished files.",
            "Stop and quit",
        ),
    };
    let text = match count {
        0 => text.to_owned(),
        _ => format!("{text} Valise also discards {changes}."),
    };
    Question {
        title: title.into(),
        text: text.into(),
        button: button.into(),
    }
}

/// Cancels the operations, and waits until they have removed their files.
fn stop(then: Then, token: Rc<()>, cx: &mut App) {
    let id = then.window();
    cx.spawn(async move |cx| {
        loop {
            // A list of archives can start the next operation after a canceled one.
            let entries = cx.update(|cx| running(id, cx));
            if entries.is_empty() {
                break;
            }
            for entry in entries {
                entry.control.cancel();
            }
            cx.background_executor().timer(POLL_INTERVAL).await;
        }
        match then {
            Then::CloseWindow(window) => {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            Then::Quit => cx.update(|cx| {
                // GPUI asks again, and the user already answered.
                cx.default_global::<Running>().unsaved.borrow_mut().clear();
                cx.quit();
            }),
        }
        drop(token);
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Empty, TestAppContext};

    use super::*;
    use crate::{settings::Values, testing::TestWindow};

    /// Adds an operation that runs until the test drops the first value.
    fn start(window: &mut TestWindow<Empty>) -> (Arc<()>, Control) {
        let (thread, control) = (Arc::new(()), Control::default());
        window.cx.update(|window, cx| {
            let running = cx.default_global::<Running>();
            running.entries.borrow_mut().push(Entry {
                window: window.window_handle(),
                control: control.clone(),
                thread: Arc::downgrade(&thread),
            });
        });
        (thread, control)
    }

    fn ask_app(window: &mut TestWindow<Empty>) -> QuitQuestion {
        let question = QuitQuestion::default();
        window.cx.update(|_, cx| question.follow(cx));
        question
    }

    #[test]
    fn the_delegate_of_gpui_accepts_the_question() {
        assert!(valise_macos::ask_before_quit(|| true));
    }

    #[gpui_kit::test]
    fn the_app_quits_at_once_without_an_operation(cx: &mut TestAppContext) {
        assert!(QuitQuestion::default().can_quit(), "the app did not start");
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        assert!(ask_app(&mut window).can_quit());
    }

    #[gpui_kit::test]
    fn a_running_operation_is_a_question(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let question = ask_app(&mut window);
        let (thread, control) = start(&mut window);
        // The Dock can repeat its command, also while GPUI updates the app.
        assert!(!question.can_quit());
        window.cx.update(|_, _| assert!(!question.can_quit()));
        window.settle();
        assert!(!question.can_quit());
        window.settle();
        assert!(window.has_dialog());
        window.click("cancel");
        assert!(!window.has_dialog(), "there is only one question");
        assert!(!control.is_canceled());

        assert!(!question.can_quit());
        window.settle();
        window.click("confirm");
        assert!(control.is_canceled());
        assert!(
            !question.can_quit(),
            "the operation still removes its files"
        );
        window.settle();
        assert!(!window.has_dialog(), "the user already answered");
        drop(thread);
        assert!(question.can_quit());
    }

    #[gpui_kit::test]
    fn unsaved_changes_are_a_question(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let question = ask_app(&mut window);
        let mark = window
            .cx
            .update(|window, cx| mark_unsaved(Path::new("/a.zip"), 2, window, cx));
        assert!(!question.can_quit());
        window.settle();
        window.click("cancel");
        assert!(!window.cx.update(can_close));
        window.settle();
        window.click("cancel");
        drop(mark);
        assert!(window.cx.update(can_close));

        let _mark = window
            .cx
            .update(|window, cx| mark_unsaved(Path::new("/a.zip"), 2, window, cx));
        assert!(!question.can_quit());
        window.settle();
        window.click("confirm");
        // GPUI asks again after the answer.
        assert!(question.can_quit());
    }

    #[gpui_kit::test]
    fn a_window_asks_only_once(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let question = ask_app(&mut window);
        let (thread, _) = start(&mut window);
        for is_quit in [false, true] {
            if is_quit {
                assert!(!question.can_quit());
                window.settle();
            }
            // The user can press the button of the window more than once.
            for _ in 0..2 {
                assert!(!window.cx.update(can_close));
                window.settle();
            }
            window.click("cancel");
            assert!(!window.has_dialog(), "there is only one question");
        }
        drop(thread);
        assert!(window.cx.update(can_close));
    }

    #[gpui_kit::test]
    fn the_question_names_everything_that_ends(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let (_thread, _) = start(&mut window);
        let _mark = window
            .cx
            .update(|window, cx| mark_unsaved(Path::new("/a.zip"), 2, window, cx));
        window.cx.update(|_, cx| {
            let text = question(Then::Quit, cx).text;
            assert!(text.contains("operation") && text.contains("2 unsaved changes"));
        });
    }

    #[gpui_kit::test]
    fn the_question_counts_the_changes(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let mark = |name: &str, window: &mut TestWindow<Empty>| {
            let path = PathBuf::from(name);
            window
                .cx
                .update(|window, cx| mark_unsaved(&path, 1, window, cx))
        };
        let text = |window: &mut TestWindow<Empty>| {
            let question = window.cx.update(|_, cx| question(Then::Quit, cx));
            question.text
        };
        let first = mark("/a.zip", &mut window);
        assert!(text(&mut window).starts_with("The archive has 1 unsaved change. "));
        first.set_count(3);
        let _second = mark("/b.zip", &mut window);
        assert!(text(&mut window).starts_with("2 archives have 4 unsaved changes. "));
    }

    #[gpui_kit::test]
    fn an_operation_without_a_window_needs_no_answer(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let question = ask_app(&mut window);
        let (_thread, control) = start(&mut window);
        window.cx.update(|window, _| window.remove_window());
        window.cx.run_until_parked();
        assert!(!question.can_quit());
        window.cx.run_until_parked();
        assert!(control.is_canceled());
    }

    #[gpui_kit::test]
    fn the_end_also_stops_the_next_operation(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let question = ask_app(&mut window);
        let (first, _) = start(&mut window);
        assert!(!question.can_quit());
        window.settle();
        window.click("confirm");
        let (_second, control) = start(&mut window);
        drop(first);
        window.cx.executor().advance_clock(POLL_INTERVAL);
        window.settle();
        assert!(control.is_canceled());
    }
}
