//! Small elements that several parts of the window share.

use std::sync::Arc;

use gpui_kit::{
    App, Div, ElementId, FontFeatures, Hsla, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        h_flex,
        spinner::Spinner,
    },
    div,
    prelude::FluentBuilder as _,
};

use crate::{
    assets::IconName,
    theme::{BODY, CAPTION, TITLE, scaled},
};

/// The widest line of an explanation.
const EXPLANATION_WIDTH: f32 = 440.;

/// Shows secondary information.
pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Shows an icon in the color of secondary information.
pub fn quiet_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon)
        .small()
        .text_color(cx.theme().muted_foreground)
}

/// Explains in the middle of a page why the page is empty, or what the user can do.
pub fn empty(
    icon: IconName,
    title: impl Into<SharedString>,
    explanation: Option<SharedString>,
) -> Empty {
    let header = EmptyHeader::new()
        .max_w(scaled(EXPLANATION_WIDTH))
        .media(
            EmptyMedia::new()
                .with_variant(EmptyMediaVariant::Icon)
                .child(Icon::new(icon)),
        )
        .title(EmptyTitle::new().text_size(TITLE).child(title.into()));
    Empty::new().size_full().header(match explanation {
        Some(text) => header.description(empty_description(text)),
        None => header,
    })
}

/// Returns the explanation of an area without content.
pub fn empty_description(text: impl Into<SharedString>) -> EmptyDescription {
    EmptyDescription::new().text_size(BODY).child(text.into())
}

/// Shows that a page reads its content. The component `Spinner` has no text.
pub fn reading(text: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .text_size(BODY)
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().small())
        .child(text.into())
}

/// Shows an important state above the content of a page.
pub fn banner(icon: IconName, color: Hsla, content: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .min_h_10()
        .gap_2()
        .px_4()
        .py_1p5()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(color.opacity(0.08))
        .text_size(BODY)
        .child(Icon::new(icon).small().text_color(color))
        .child(content)
}

/// Returns a button with only an icon. The tooltip and VoiceOver use `label`.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .accessibility_label(label.clone())
        .tooltip(label)
}

/// Lets the user select one of a few options. The function gets the position of the
/// new one.
pub fn choice(
    id: &'static str,
    label: &'static str,
    options: impl IntoIterator<Item = &'static str>,
    selected: Option<usize>,
    is_disabled: bool,
    cx: &App,
    on_change: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> ToggleGroup {
    let options = options.into_iter().enumerate();
    ToggleGroup::new(id)
        .segmented()
        .single()
        .small()
        .outline()
        .disabled(is_disabled)
        .accessibility_label(label)
        .children(options.map(|(index, option)| {
            let is_selected = selected == Some(index);
            Toggle::new((id, index))
                .label(option)
                .checked(is_selected)
                .px_2p5()
                .when(is_selected, |this| {
                    this.bg(cx.theme().primary.opacity(0.18)).font_medium()
                })
        }))
        .on_click(move |states, window, cx| {
            // A click on the selected option leaves no option.
            if let Some(index) = states.iter().position(|is_checked| *is_checked) {
                on_change(index, window, cx);
            }
        })
}

/// Gives all digits the same width, so that numbers in a column are easy to
/// compare and a changing number does not move.
pub fn equal_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}
