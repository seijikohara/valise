//! The selection of the encoding of the names.
//!
//! The menu shows the same names in each encoding, so that the user finds the
//! right one without its technical name.

use std::sync::Arc;

use gpui_kit::{
    Anchor, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        notification::{Notification, NotificationType},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use valise_core::{Error, NameEncoding};

use super::{ArchiveView, Loaded};
use crate::{
    actions::{SelectEncoding, WINDOW_CONTEXT},
    assets::IconName,
    format,
    model::{Band, Listing},
    theme::{BODY, scaled},
    ui::{dialogs::dialog_width, elements::caption},
    work::Work,
};

const WIDTH: f32 = 560.;
/// The largest height of the menu. A smaller window shows a scroll bar.
const MAX_HEIGHT: f32 = 500.;
/// The space for the title bar and the head of the menu.
const MARGIN: f32 = 144.;
/// The number of names in each encoding.
const SAMPLES: usize = 3;

/// The identity of the messages. A new message replaces the previous one.
struct EncodingNotice;

/// Returns the technical part of the label, such as "Shift_JIS".
fn short_name(encoding: NameEncoding) -> &'static str {
    let label = encoding.label();
    let name = label.rsplit(['(', ',']).next().unwrap_or(label);
    name.trim_end_matches(')').trim()
}

impl ArchiveView {
    pub(super) fn show_encodings(
        &mut self,
        _: &SelectEncoding,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shows_encodings = true;
        cx.notify();
    }

    /// Decodes the names again. The open folders and the selection stay.
    pub(super) fn set_encoding(
        &mut self,
        encoding: NameEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shows_encodings = false;
        cx.notify();
        let Some(content) = self.content().cloned() else {
            return;
        };
        if content.listing.archive().encoding() == Some(encoding) {
            return;
        }
        if self.edit.changes.is_some() {
            // The changes belong to the items of the current list.
            let notice = Notification::new()
                .id::<EncodingNotice>()
                .with_type(NotificationType::Warning)
                .title("The names keep their encoding")
                .message(
                    "The archive has unsaved changes. Save or discard the changes, and select the \
                     encoding again.",
                );
            window.push_notification(notice, cx);
            return;
        }
        self.encoding = Some(encoding);
        let generation = self.next_generation();
        let count = content.listing.archive().entries().len();
        let work = Work::read(
            window,
            cx,
            move |_| {
                let archive = content.listing.archive().with_encoding(encoding)?;
                let listing = Listing::new(archive);
                let band = Band::new(&listing);
                Ok::<_, Error>(Arc::new(Loaded { listing, band }))
            },
            |_, _, _| {},
            move |this, result, window, cx| {
                this.decoding = None;
                match result {
                    _ if this.generation != generation => {}
                    Ok(content) => {
                        // Another encoding can merge or divide folders in rare cases. The
                        // identifiers then belong to other items.
                        let is_same = content.listing.archive().entries().len() == count;
                        let kept = is_same.then(|| (this.list.open.clone(), this.selected()));
                        this.show(content, kept, window, cx);
                    }
                    Err(error) => this.show_error(&error, window, cx),
                }
            },
        );
        self.decoding = Some(work);
    }

    pub(super) fn render_encodings(
        &self,
        is_wide: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let archive = self.listing()?.archive().clone();
        let current = archive.encoding()?;
        let name = short_name(current);
        let label = format!("Names: {name}");
        let trigger = Button::new("encoding").ghost().small().map(|this| {
            if is_wide {
                this.label(label).dropdown_caret(true)
            } else {
                this.icon(IconName::Languages).accessibility_label(label)
            }
        });
        let trigger = trigger.tooltip_with_action(
            "Select the encoding of the names",
            &SelectEncoding,
            Some(WINDOW_CONTEXT),
        );
        let width = dialog_width(WIDTH, window);
        let height = f32::from(window.viewport_size().height) - MARGIN;
        let view = cx.entity();
        let menu = Popover::new("encodings")
            .anchor(Anchor::TopRight)
            .trigger(trigger)
            .open(self.shows_encodings)
            .on_open_change(cx.listener(|this, is_open: &bool, _, cx| {
                this.shows_encodings = *is_open;
                cx.notify();
            }))
            .content(move |_, window, cx| {
                let rows = NameEncoding::ALL.into_iter().enumerate();
                v_flex()
                    .w(width)
                    .gap_1()
                    .child(
                        v_flex()
                            .px_2()
                            .pb_1()
                            .child(
                                div()
                                    .text_size(BODY)
                                    .font_semibold()
                                    .child("Which names are correct?"),
                            )
                            .child(caption(
                                "The archive does not tell the encoding of its names",
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("encoding-rows")
                            .role(Role::RadioGroup)
                            .aria_label("Encodings")
                            .max_h(px(height).min(scaled(MAX_HEIGHT).to_pixels(window.rem_size())))
                            .overflow_y_scroll()
                            .children(rows.map(|(index, encoding)| {
                                let names = archive.sample_names(encoding, SAMPLES);
                                row(index, encoding, encoding == current, names, &view, cx)
                            })),
                    )
            });
        Some(menu.into_any_element())
    }
}

/// Shows the names in one encoding.
fn row(
    index: usize,
    encoding: NameEncoding,
    is_current: bool,
    names: Vec<String>,
    view: &Entity<ArchiveView>,
    cx: &gpui_kit::App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let is_broken = names
        .iter()
        .any(|name| name.contains(char::REPLACEMENT_CHARACTER));
    let names: Vec<String> = names.iter().map(|name| format::visible(name)).collect();
    let color = if is_broken {
        theme.muted_foreground
    } else {
        theme.foreground
    };
    let label = format!("{}: {}", encoding.label(), names.join(", "));
    let view = view.clone();
    h_flex()
        .id(("encoding", index))
        .test_support()
        .role(Role::RadioButton)
        .aria_label(label)
        .aria_selected(is_current)
        .tab_index(0)
        .items_start()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded(px(6.))
        .hover(|this| this.bg(theme.list_hover))
        .focus_visible(|this| this.bg(theme.list_hover))
        .when(is_current, |this| this.bg(theme.list_active))
        .child(
            div()
                .flex_none()
                .size_4()
                .pt_0p5()
                .when(is_current, |this| {
                    this.child(Icon::new(IconName::Check).xsmall())
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(caption(encoding.label(), cx))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .text_size(BODY)
                        .text_color(color)
                        .children(
                            names
                                .into_iter()
                                .map(|name| div().flex_1().min_w_0().truncate().child(name)),
                        ),
                ),
        )
        .on_click(move |_, window, cx| {
            view.update(cx, |this, cx| this.set_encoding(encoding, window, cx));
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_has_a_short_name() {
        let names = NameEncoding::ALL.map(short_name);
        assert_eq!(
            names,
            [
                "UTF-8",
                "Shift_JIS",
                "EUC-JP",
                "GB 18030",
                "Big5",
                "EUC-KR",
                "CP437",
                "CP850",
                "Windows-1252",
                "Mac OS Roman"
            ]
        );
    }
}
