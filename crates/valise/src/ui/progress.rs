//! The progress of a running operation.

use std::panic::Location;

use gpui_kit::{
    App, Div, ElementId, InteractiveElement as _, ParentElement as _, Stateful, Styled as _,
    Window,
    component::{
        ActiveTheme as _, Sizable as _, StyledExt as _, button::Button, h_flex,
        progress::Progress as Bar, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    relative, text,
};
use valise_core::Progress;

use super::elements::{BAR_PADDING, caption, equal_digits, status_bar};
use crate::{format, theme::BODY};

/// The longest title compared with the line. The current item gets the rest.
const TITLE_SHARE: f32 = 0.6;

/// Shows the current item, the share, the speed, and the button "Stop" at the end
/// of a window. A window can show several operations, so the place of the call identifies
/// the elements.
#[track_caller]
pub fn progress_bar(
    verb: &str,
    progress: &Progress,
    cx: &App,
    stop: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let stop = Button::new("stop")
        .outline()
        .small()
        .label("Stop")
        .on_click(move |_, window, cx| stop(window, cx));
    div()
        .id(ElementId::CodeLocation(*Location::caller()))
        .flex_none()
        .w_full()
        .child(status_bar(
            BAR_PADDING,
            progress_lines(verb, progress, cx),
            [stop],
        ))
}

/// Shows the progress in two lines and a bar. VoiceOver reads the title as the name of the
/// bar.
pub fn progress_lines(title: &str, progress: &Progress, cx: &App) -> Div {
    let fraction = progress.fraction();
    let share = fraction.map(|fraction| format::percent(f64::from(fraction) * 100.));
    let amount = match (progress.total_items, progress.total_bytes) {
        (Some(total), _) => format!(
            "{} of {}",
            format::digits(progress.items),
            format::count(total, "item")
        ),
        (None, _) => format::size(progress.bytes),
    };
    let speed = format::speed(progress);
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .text_color(cx.theme().foreground)
        .font_features(equal_digits())
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .text_size(BODY)
                .child(
                    div()
                        .flex_none()
                        .max_w(relative(TITLE_SHARE))
                        .truncate()
                        .font_medium()
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .children(progress.item.clone().map(|item| text!(item))),
                )
                .children(share.map(|share| div().flex_none().child(text!(share)))),
        )
        .child(
            Bar::new("progress")
                .small()
                .accessibility_label(title.to_owned())
                .map(|bar| match fraction {
                    Some(fraction) => bar.value(fraction * 100.),
                    None => bar.loading(true),
                }),
        )
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .child(caption(amount, cx))
                .child(caption(speed, cx)),
        )
}
