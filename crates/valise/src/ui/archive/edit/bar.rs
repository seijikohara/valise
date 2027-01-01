//! The unsaved changes at the end of the window.

use std::ops::Range;

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        scroll::Scrollbar,
        v_flex,
    },
    div, px, text, uniform_list,
};
use valise_core::Changes;

use super::ArchiveView;
use crate::{
    actions::{DiscardChanges, SaveChanges, WINDOW_CONTEXT, dispatch},
    assets::IconName,
    format,
    theme::{BODY, scaled},
    ui::{
        elements::{BAR_PADDING, button_caption, caption, icon_button, quiet_icon, status_bar},
        progress::progress_bar,
    },
};

/// The height of a line in the list of the new files.
pub(super) const ROW_HEIGHT: f32 = 26.;
/// The largest number of lines without a scroll bar.
const VISIBLE_ROWS: usize = 4;

/// Describes the kinds of the changes, such as "1 new item, 2 removed".
fn summary(changes: &Changes) -> String {
    let added = changes.additions().len();
    let parts = [
        (added > 0).then(|| format::count(added, "new item")),
        numbered(changes.renamed().count(), "renamed"),
        numbered(changes.removed().count(), "removed"),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

fn numbered(count: usize, verb: &str) -> Option<String> {
    (count > 0).then(|| format!("{} {verb}", format::digits(count)))
}

impl ArchiveView {
    /// Shows the changes and the buttons for them, or the progress of the saving.
    pub(in crate::ui::archive) fn render_changes(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity();
        if let Some((_, progress)) = &self.edit.saving {
            let bar = progress_bar("Saving", progress, cx, move |_, cx| {
                view.update(cx, |this, _| {
                    if let Some((work, _)) = &this.edit.saving {
                        work.cancel();
                    }
                });
            });
            return Some(bar.into_any_element());
        }
        let changes = self.edit.changes.as_ref()?;
        let title = format::count(self.edit.count(), "unsaved change");
        let status = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(quiet_icon(IconName::Pencil, cx))
            .child(
                div()
                    .flex_none()
                    .font_semibold()
                    .text_color(cx.theme().foreground)
                    .child(text!(title)),
            )
            .child(caption(summary(changes), cx).flex_1().min_w_0().truncate());
        let discard = Button::new("discard-changes")
            .outline()
            .small()
            .label("Discard")
            .on_click(dispatch(DiscardChanges));
        let save = Button::new("save-changes")
            .primary()
            .small()
            .label("Save changes")
            .tooltip_with_action(
                "Write the archive with all changes",
                &SaveChanges,
                Some(WINDOW_CONTEXT),
            )
            .disabled(!self.can_save())
            .on_click(dispatch(SaveChanges));
        // The component `StatusBar` has one line, so the new files are in a list below it.
        let additions = self.render_additions(changes, cx);
        let bar = v_flex()
            // A low window shortens the list of the new files.
            .min_h_0()
            .w_full()
            .bg(cx.theme().status_bar)
            .child(status_bar(BAR_PADDING, status, [discard, save]))
            .children(
                additions.map(|list| v_flex().min_h_0().px(px(BAR_PADDING)).pb_2().child(list)),
            );
        Some(bar.into_any_element())
    }

    /// Lists the new files with a button for each one. The first line tells how many items
    /// stay outside. The user cannot select a line, so the component `List` does not fit.
    fn render_additions(
        &self,
        changes: &Changes,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if changes.additions().is_empty() {
            return None;
        }
        let first = usize::from(self.render_left_out(cx).is_some());
        let count = first + changes.additions().len();
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
            let left_out = this.render_left_out(cx).filter(|_| range.start < first);
            let additions = this.edit.changes.iter();
            let additions = additions.flat_map(|changes| {
                let paths = range.clone().filter_map(|line| {
                    let index = line.checked_sub(first)?;
                    let addition = changes.additions().get(index)?;
                    let folder = addition.folder.map(|id| changes.path(id));
                    Some((index, format::visible(&addition.name), folder))
                });
                paths.collect::<Vec<_>>()
            });
            let additions = additions.map(|(index, name, folder)| {
                let folder = folder.map_or_else(
                    || "to the top of the archive".to_owned(),
                    |folder| format!("to {}", format::visible(&folder)),
                );
                h_flex()
                    .id(("addition", index))
                    .role(Role::ListItem)
                    .aria_label(format!("{name}, {folder}"))
                    .h(scaled(ROW_HEIGHT))
                    .w_full()
                    .pr_3()
                    .gap_2()
                    .text_size(BODY)
                    .child(quiet_icon(IconName::Plus, cx))
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .child(button_caption(folder, cx).flex_1().min_w_0().truncate())
                    .child(
                        icon_button(
                            ("discard-addition", index),
                            IconName::X,
                            format!("Do not add “{name}”"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.change(window, cx, |changes| {
                                    changes.discard_addition(index);
                                });
                            },
                        )),
                    )
            });
            left_out.into_iter().chain(additions).collect::<Vec<_>>()
        });
        #[expect(clippy::cast_precision_loss, reason = "the number is small")]
        let height = count.min(VISIBLE_ROWS) as f32 * ROW_HEIGHT;
        let list = div()
            .id("additions")
            .test_support()
            .role(Role::List)
            .aria_label("New items")
            .relative()
            .min_h_0()
            .w_full()
            .h(scaled(height))
            .child(
                uniform_list("addition-rows", count, rows)
                    .size_full()
                    .track_scroll(&self.edit.scroll),
            )
            .child(Scrollbar::vertical(&self.edit.scroll));
        Some(list)
    }
}
