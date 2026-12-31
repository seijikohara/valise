//! The parts that all windows have in common.

use gpui_kit::{
    App, Div, ExternalPaths, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Stateful, Styled as _,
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

/// Returns the title bar without content.
pub fn title_bar(cx: &App) -> TitleBar {
    TitleBar::new()
        .h(TITLE_BAR_HEIGHT)
        .bg(cx.theme().sidebar)
        .border_color(cx.theme().border)
}

/// Covers the window while the user drags files over it. The text tells what
/// happens to the files.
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
