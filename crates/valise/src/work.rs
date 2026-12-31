//! Operations that run in a background thread for a window.

use std::{
    cell::{OnceCell, RefCell},
    rc::{Rc, Weak as LocalWeak},
    sync::{Arc, Weak},
    time::Duration,
};

use futures_channel::mpsc;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Global, Task, Window, WindowId,
};
use valise_core::{Control, Progress};

use crate::ui::dialogs::{Question, ask};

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
pub struct Unsaved(#[expect(dead_code, reason = "the list looks for its end")] Rc<()>);

/// A window, and a value that ends together with the reason for the entry.
type Mark = (AnyWindowHandle, LocalWeak<()>);

impl Global for Running {}

#[derive(Clone)]
struct Entry {
    window: AnyWindowHandle,
    control: Control,
    /// The thread owns the other end until it has removed its unfinished files.
    thread: Weak<()>,
}

/// The window with the question whether the app can quit. The question owns the other end.
#[derive(Default)]
struct Asking(Option<Mark>);

impl Global for Asking {}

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

    /// Returns the window with unsaved changes, or all windows with them.
    fn unsaved(&self, window: Option<WindowId>) -> Vec<AnyWindowHandle> {
        self.unsaved
            .borrow()
            .iter()
            .filter(|(_, mark)| mark.strong_count() > 0)
            .map(|(handle, _)| *handle)
            .filter(|handle| window.is_none_or(|window| handle.window_id() == window))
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
    fn can_quit(&self) -> bool {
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

/// Marks the changes in a window that the user did not save.
pub fn mark_unsaved(window: &Window, cx: &mut App) -> Unsaved {
    let mark = Rc::new(());
    let mut unsaved = cx.default_global::<Running>().unsaved.borrow_mut();
    unsaved.retain(|(_, mark)| mark.strong_count() > 0);
    unsaved.push((window.window_handle(), Rc::downgrade(&mark)));
    Unsaved(mark)
}

/// Returns whether a window can close now. If an operation runs, or if changes are not
/// saved, the window asks the user.
pub fn can_close(window: &mut Window, cx: &mut App) -> bool {
    let handle = window.window_handle();
    let running = cx.default_global::<Running>();
    if running.is_idle(Some(handle.window_id())) {
        return true;
    }
    confirm(Then::CloseWindow(handle), Rc::default(), window, cx);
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
    if let Some((window, _)) = cx
        .default_global::<Asking>()
        .0
        .as_ref()
        .filter(|(_, question)| question.strong_count() > 0)
    {
        let window = *window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        });
        return;
    }
    let windows = cx.windows();
    let entries = running.entries(None).into_iter().map(|entry| entry.window);
    let mut candidates = entries.chain(running.unsaved(None));
    let Some(window) = candidates.find(|window| windows.contains(window)) else {
        // Nobody can answer, and the closed window canceled its operation.
        stop(Then::Quit, Rc::default(), cx);
        return;
    };
    let question = Rc::new(());
    cx.set_global(Asking(Some((window, Rc::downgrade(&question)))));
    // The command comes from an update of the window.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            confirm(Then::Quit, question, window, cx);
        });
    });
}

/// Asks the user. `token` lives as long as the question and its effect.
fn confirm(then: Then, token: Rc<()>, window: &mut Window, cx: &mut App) {
    let question = question(then, cx);
    let confirm = move |_: &mut Window, cx: &mut App| stop(then, token.clone(), cx);
    ask(question, window, cx, confirm, |_, _| {});
}

/// Describes what the user loses.
fn question(then: Then, cx: &mut App) -> Question {
    let running = cx.default_global::<Running>();
    let window = then.window();
    let has_changes = !running.unsaved(window).is_empty();
    if running.entries(window).is_empty() {
        return match then {
            Then::CloseWindow(_) => Question {
                title: "Close the window without saving?".into(),
                text: "The archive has unsaved changes. Valise discards the changes, and the \
                       archive stays the same."
                    .into(),
                button: "Discard and close".into(),
            },
            Then::Quit => Question {
                title: "Quit without saving?".into(),
                text: "At least one archive has unsaved changes. Valise discards the changes, and \
                       the archive stays the same."
                    .into(),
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
    let text = if has_changes {
        format!("{text} Valise also discards the unsaved changes of the archive.")
    } else {
        text.to_owned()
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
        let mark = window.cx.update(|window, cx| mark_unsaved(window, cx));
        assert!(!question.can_quit());
        window.settle();
        window.click("cancel");
        assert!(!window.cx.update(can_close));
        window.settle();
        window.click("cancel");
        drop(mark);
        assert!(window.cx.update(can_close));

        let _mark = window.cx.update(|window, cx| mark_unsaved(window, cx));
        assert!(!question.can_quit());
        window.settle();
        window.click("confirm");
        // GPUI asks again after the answer.
        assert!(question.can_quit());
    }

    #[gpui_kit::test]
    fn the_question_names_everything_that_ends(cx: &mut TestAppContext) {
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        let (_thread, _) = start(&mut window);
        let _mark = window.cx.update(|window, cx| mark_unsaved(window, cx));
        window.cx.update(|_, cx| {
            let text = question(Then::Quit, cx).text;
            assert!(text.contains("operation") && text.contains("changes"));
        });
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
