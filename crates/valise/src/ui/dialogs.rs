//! Questions in front of a window.

use std::{cell::Cell, path::PathBuf, rc::Rc};

use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::{DialogEntrance, DialogFooter},
        scroll::Scrollbar,
        v_flex,
    },
    div, px, relative, uniform_list,
};
use valise_core::ExistingItem;

use crate::{
    desktop, format,
    theme::{BODY, CAPTION, scaled},
    ui::elements::readable,
};

const WIDTH: f32 = 440.;
const REPORT_WIDTH: f32 = 520.;
/// The height of an item in a report.
const ROW_HEIGHT: f32 = 40.;
/// The largest number of items without a scroll bar.
const VISIBLE_ROWS: usize = 7;
/// The distance between a dialog and the sides of a narrow window.
const MARGIN: f32 = 24.;

/// Returns the width of a dialog. `pixels` applies to the original text size.
pub fn dialog_width(pixels: f32, window: &Window) -> Pixels {
    let available = window.viewport_size().width - px(MARGIN) * 2.;
    scaled(pixels).to_pixels(window.rem_size()).min(available)
}

/// A question before an operation that Valise cannot undo. The user answers with one
/// button or with "Cancel".
#[derive(Clone, Debug)]
pub struct Question {
    pub title: SharedString,
    pub text: SharedString,
    /// The verb of the button.
    pub button: SharedString,
}

/// Shows a question. One of the functions gets the answer. The key Return cancels
/// until the user moves the focus to the other button.
pub fn ask(
    question: Question,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
    cancel: impl Fn(&mut Window, &mut App) + 'static,
) {
    let (confirm, cancel) = (Rc::new(confirm), Rc::new(cancel));
    let (cancel_focus, has_focus) = (cx.focus_handle(), Cell::new(false));
    window.open_dialog(cx, move |dialog, window, cx| {
        if !has_focus.replace(true) {
            cancel_focus.focus(window, cx);
        }
        let (confirm, cancel, on_cancel) = (confirm.clone(), cancel.clone(), cancel.clone());
        dialog
            .title(question.title.clone())
            .w(dialog_width(WIDTH, window))
            .overlay_closable(false)
            .entrance(DialogEntrance::FadeSlide)
            .child(paragraph(question.text.clone()))
            // The library calls this for the key Return while no button has the focus.
            // The operation needs its button.
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, window, cx| {
                on_cancel(window, cx);
                true
            })
            // The buttons have their own handlers. The wrappers of the library ignore
            // the keyboard, so Return on "Cancel" would confirm.
            .footer(
                DialogFooter::new()
                    .child(fixed(
                        ignore_held_keys(Button::new("cancel"))
                            .outline()
                            .label("Cancel")
                            .track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                cancel(window, cx);
                            }),
                    ))
                    .child(fixed(
                        Button::new("confirm")
                            .danger()
                            .label(question.button.clone())
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                confirm(window, cx);
                            }),
                    )),
            )
    });
}

/// Asks whether Valise deletes existing items on a volume without a Trash. `reason` is the
/// explanation of macOS.
pub fn ask_to_delete(
    items: &[ExistingItem],
    reason: &str,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
    cancel: impl Fn(&mut Window, &mut App) + 'static,
) {
    let question = Question {
        title: match items {
            [item] => format!("Delete “{}” permanently?", format::name(item.path())),
            items => format!(
                "Delete {} permanently?",
                format::count(items.len(), "existing item")
            ),
        }
        .into(),
        text: format!(
            "{} cannot move to the Trash: {reason} Valise can delete {} after the new version is \
             complete. You cannot undo the deletion.",
            if items.len() == 1 {
                "The existing item"
            } else {
                "The existing items"
            },
            if items.len() == 1 { "it" } else { "them" },
        )
        .into(),
        button: "Delete and replace".into(),
    };
    ask(question, window, cx, confirm, cancel);
}

/// Returns the button that closes a dialog without another effect.
pub fn close_button(label: &'static str) -> impl IntoElement {
    fixed(
        Button::new("done")
            .primary()
            .label(label)
            .on_click(|_, window, cx| window.close_dialog(cx)),
    )
}

/// The library stretches the buttons to the width of their parents.
pub fn fixed(button: Button) -> impl IntoElement {
    div().flex_none().child(button)
}

/// Prevents that the key that opened a dialog also clicks its first button. The
/// user can still hold the key.
pub fn ignore_held_keys(button: Button) -> Button {
    button.capture_key_down(|event, window, _| {
        if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
            window.prevent_default();
        }
    })
}

/// A list of items with an explanation for each one.
#[derive(Clone, Debug)]
pub struct Report {
    pub title: SharedString,
    pub text: SharedString,
    /// The path of an item, and what is wrong with it.
    pub rows: Vec<(SharedString, SharedString)>,
    /// The new files for the button "Show in Finder".
    pub items: Vec<PathBuf>,
}

/// Shows a report until the user closes it.
///
/// The user cannot select a row, so the component `List` does not fit.
pub fn report(report: Report, window: &mut Window, cx: &mut App) {
    let Report {
        title,
        text,
        rows,
        items,
    } = report;
    let visible = |text: SharedString| SharedString::from(format::visible(&text));
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(path, reason)| (visible(path), visible(reason)))
        .collect();
    let rows = Rc::new(rows);
    let scroll = UniformListScrollHandle::new();
    window.open_dialog(cx, move |dialog, window, cx| {
        let visible = rows.len().min(VISIBLE_ROWS);
        #[expect(clippy::cast_precision_loss, reason = "the number is small")]
        let height = visible as f32 * ROW_HEIGHT;
        let muted = cx.theme().muted_foreground;
        let list = uniform_list("report", rows.len(), {
            let rows = rows.clone();
            move |range, _, _| {
                range
                    .map(|index| {
                        let (path, reason) = &rows[index];
                        v_flex()
                            .id(("report-row", index))
                            .role(Role::ListItem)
                            .aria_label(format!("{path}. {reason}"))
                            .h(scaled(ROW_HEIGHT))
                            .w_full()
                            .pr_3()
                            .text_size(BODY)
                            .child(div().w_full().truncate().child(path.clone()))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(CAPTION)
                                    .text_color(muted)
                                    .child(reason.clone()),
                            )
                    })
                    .collect::<Vec<_>>()
            }
        });
        dialog
            .title(title.clone())
            .w(dialog_width(REPORT_WIDTH, window))
            .entrance(DialogEntrance::FadeSlide)
            .child(
                v_flex().gap_3().child(paragraph(text.clone())).child(
                    div()
                        .id("report-rows")
                        .role(Role::List)
                        .aria_label(title.clone())
                        .relative()
                        .h(scaled(height))
                        .child(list.size_full().track_scroll(&scroll))
                        .child(Scrollbar::vertical(&scroll)),
                ),
            )
            .footer(
                DialogFooter::new()
                    .children((!items.is_empty()).then(|| {
                        let items = items.clone();
                        fixed(
                            Button::new("show-in-finder")
                                .outline()
                                .label("Show in Finder")
                                .on_click(move |_, _, cx| desktop::get(cx).reveal(&items)),
                        )
                    }))
                    .child(close_button("Close")),
            )
    });
}

/// Shows a text in a dialog.
#[track_caller]
pub fn paragraph(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_size(BODY)
        .line_height(relative(1.5))
        .child(readable(text))
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Empty, TestAppContext};

    use super::*;
    use crate::{settings::Values, testing::TestWindow};

    #[gpui_kit::test]
    fn return_presses_the_button_with_the_focus(cx: &mut TestAppContext) {
        let answers: Rc<Cell<(usize, usize)>> = Rc::default();
        let mut window = TestWindow::open(Values::default(), cx, |_, _| Empty);
        // The focus starts at "Cancel". Two steps lead back to it.
        for (keys, expected) in [
            ("enter", (0, 1)),
            ("tab enter", (1, 1)),
            ("tab shift-tab enter", (1, 2)),
            ("tab shift-tab space", (1, 3)),
            ("tab space", (2, 3)),
            ("escape", (2, 4)),
        ] {
            let (confirmed, canceled) = (answers.clone(), answers.clone());
            window.cx.update(|window, cx| {
                let question = Question {
                    title: "Delete?".into(),
                    text: "The file is gone.".into(),
                    button: "Delete".into(),
                };
                ask(
                    question,
                    window,
                    cx,
                    move |_, _| confirmed.set((confirmed.get().0 + 1, confirmed.get().1)),
                    move |_, _| canceled.set((canceled.get().0, canceled.get().1 + 1)),
                );
            });
            window.settle();
            window.press(keys);
            assert_eq!(answers.get(), expected, "{keys}");
            assert!(!window.has_dialog(), "{keys}");
        }
    }
}
