//! The repetitions of a key that the user holds.

use gpui_kit::{
    App, FocusHandle, Global, InteractiveElement, KeyDownEvent, KeyUpEvent, Window,
    component::WindowExt as _,
};

#[derive(Default)]
struct Press {
    /// The latest key that the user pressed for the element with the keyboard focus.
    /// The value is absent for a key that performed a command.
    key: Option<(String, Option<FocusHandle>)>,
    /// Whether a key from another place repeats now.
    is_foreign: bool,
}

impl Global for Press {}

/// Keeps the text of the fields in `element` while a key from another place
/// repeats.
///
/// A command such as ⌘F moves the focus into a field. If the user releases the
/// Command key first, macOS repeats the letter without the Command key.
pub fn ignore_foreign_repeats<E: InteractiveElement>(element: E) -> E {
    element
        .capture_key_down(on_key_down)
        .capture_key_up(on_key_up)
}

/// Returns whether a key from another place repeats now. A field tells its owner about
/// Return before [`ignore_foreign_repeats`] can stop the key.
pub fn has_foreign_repeat(cx: &App) -> bool {
    cx.try_global::<Press>()
        .is_some_and(|press| press.is_foreign)
}

fn on_key_down(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let key = Some((event.keystroke.key.clone(), window.focused(cx)));
    let press = cx.default_global::<Press>();
    press.is_foreign = event.is_held && press.key != key;
    if !event.is_held {
        press.key = key;
    } else if press.is_foreign && window.has_focused_input(cx) {
        window.prevent_default();
        cx.stop_propagation();
    }
}

fn on_key_up(event: &KeyUpEvent, _: &mut Window, cx: &mut App) {
    let press = cx.default_global::<Press>();
    press.is_foreign = false;
    // The user can press the next key before the release of the previous key.
    if (press.key.as_ref()).is_some_and(|(key, _)| *key == event.keystroke.key) {
        press.key = None;
    }
}
