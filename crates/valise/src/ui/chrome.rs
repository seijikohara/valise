//! The parts that all windows have in common.

use std::time::Duration;

use gpui_kit::{
    App, Context, Div, ExternalPaths, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Stateful, Styled as _, Subscription, Window,
    component::{ActiveTheme as _, StyledExt as _, TitleBar, v_flex},
    div,
};

use super::{about, commands, repeats::ignore_foreign_repeats, settings};
use crate::{
    actions::{
        About, CloseWindow, CompressFiles, Minimize, OpenArchive, ShowCommands, ShowSettings,
        WINDOW_CONTEXT, Zoom,
    },
    theme::{BODY, TITLE_BAR_HEIGHT},
    windows, work,
};

const DROP_GROUP: &str = "window";
/// The time after which a closed dialog has returned the focus. The library needs
/// 250 milliseconds.
const DIALOG_EXIT: Duration = Duration::from_millis(300);

/// Returns the area of a window with the commands that work in every window.
pub fn frame(focus: &FocusHandle, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    ignore_foreign_repeats(v_flex())
        .id("window")
        .group(DROP_GROUP)
        .key_context(WINDOW_CONTEXT)
        .track_focus(focus)
        .size_full()
        .bg(theme.background)
        .text_color(theme.foreground)
        .on_action(|_: &OpenArchive, _, cx| windows::select_archives(cx))
        .on_action(|_: &CompressFiles, _, cx| windows::select_files(cx))
        .on_action(|_: &ShowSettings, window, cx| {
            settings::open(window, cx);
        })
        .on_action(|_: &ShowCommands, window, cx| commands::open(window, cx))
        .on_action(|_: &About, window, cx| about::open(window, cx))
        .on_action(|_: &CloseWindow, window, cx| {
            if work::can_close(window, cx) {
                window.remove_window();
            }
        })
        .on_action(|_: &Minimize, window, _| window.minimize_window())
        .on_action(|_: &Zoom, window, _| window.zoom_window())
}

/// Moves the focus to `target` after the element with the focus disappeared. The keys of
/// a window work only while one of its elements has the focus.
pub fn keep_focus<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    target: fn(&V) -> &FocusHandle,
) -> Subscription {
    cx.on_focus_lost(window, move |this, window, cx| {
        if window.focused(cx).is_some() {
            target(this).focus(window, cx);
            return;
        }
        // A dialog that closes returns the focus itself. The button that opened the
        // dialog can be gone.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DIALOG_EXIT).await;
            // The window can be closed.
            let _ = this.update_in(cx, |this, window, cx| {
                let focused = window.focused(cx);
                if !focused.is_some_and(|focused| focused.is_rendered(window)) {
                    target(this).focus(window, cx);
                }
            });
        })
        .detach();
    })
}

/// Returns the title bar without content.
pub fn title_bar(cx: &App) -> TitleBar {
    TitleBar::new()
        .h(TITLE_BAR_HEIGHT)
        .bg(cx.theme().sidebar)
        .border_color(cx.theme().border)
}

/// Covers the window while the user drags files over it. The text tells what
/// happens to the files. The library has no component for the target of a drag.
///
/// The element is always part of the window, so VoiceOver would read a text with a node
/// also without a drag.
pub fn drop_target(text: &'static str, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    div()
        .absolute()
        .inset_2()
        .invisible()
        .flex()
        .items_center()
        .justify_center()
        .rounded(cx.theme().radius_lg)
        .border_2()
        .border_color(theme.primary)
        .bg(theme.background.opacity(0.9))
        .text_size(BODY)
        .font_semibold()
        .text_color(theme.primary)
        .child(text)
        .group_drag_over::<ExternalPaths>(DROP_GROUP, |style| style.visible())
}
