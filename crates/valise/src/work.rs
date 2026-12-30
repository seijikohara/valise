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

/// The operations of all windows. All clones share one list, so that AppKit can ask for
/// it while GPUI updates the app.
#[derive(Clone, Default)]
struct Running(Rc<RefCell<Vec<Entry>>>);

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
struct Asking(Option<(AnyWindowHandle, LocalWeak<()>)>);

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

impl Running {
    /// Returns the operations of a window, or of all windows.
    fn entries(&self, window: Option<WindowId>) -> Vec<Entry> {
        self.0
            .borrow()
            .iter()
            .filter(|entry| {
                entry.thread.strong_count() > 0
                    && window.is_none_or(|window| entry.window.window_id() == window)
            })
            .cloned()
            .collect()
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

    /// Returns whether no operation runs. Otherwise a window asks the user, and the app
    /// quits after the answer.
    fn can_quit(&self) -> bool {
        let Some((app, running)) = self.app.get() else {
            return true;
        };
        if running.entries(None).is_empty() {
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
        let mut running = cx.default_global::<Running>().0.borrow_mut();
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

/// Returns whether a window can close now. If an operation runs, the window asks
/// the user.
pub fn can_close(window: &mut Window, cx: &mut App) -> bool {
    let handle = window.window_handle();
    if running(Some(handle.window_id()), cx).is_empty() {
        return true;
    }
    confirm(Then::CloseWindow(handle), Rc::default(), window, cx);
    false
}

/// Closes the app. If an operation runs, its window asks the user.
pub fn quit(cx: &mut App) {
    let entries = running(None, cx);
    if entries.is_empty() {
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
    let mut candidates = entries.iter().map(|entry| entry.window);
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
    let question = match then {
        Then::CloseWindow(_) => Question {
            title: "Stop the operation?".into(),
            text: "The operation in this window is not complete. Valise removes the unfinished \
                   files."
                .into(),
            button: "Stop and close".into(),
        },
        Then::Quit => Question {
            title: "Stop the operations and quit?".into(),
            text: "At least one operation is not complete. Valise removes the unfinished files."
                .into(),
            button: "Stop and quit".into(),
        },
    };
    let confirm = move |_: &mut Window, cx: &mut App| stop(then, token.clone(), cx);
    ask(question, window, cx, confirm, |_, _| {});
}

/// Cancels the operations, and waits until they have removed their files.
fn stop(then: Then, token: Rc<()>, cx: &mut App) {
    let id = match then {
        Then::CloseWindow(window) => Some(window.window_id()),
        Then::Quit => None,
    };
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
            Then::Quit => cx.update(|cx| cx.quit()),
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
            running.0.borrow_mut().push(Entry {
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
