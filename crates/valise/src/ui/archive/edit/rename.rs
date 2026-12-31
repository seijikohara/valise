//! The question for the new name of an item.

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
};
use valise_core::EntryId;

use super::ArchiveView;
use crate::{
    assets::IconName,
    format,
    theme::CAPTION,
    ui::{dialogs::dialog_width, elements::caption},
};

const WIDTH: f32 = 440.;

/// A field with the name of an item, and a button.
struct NameForm {
    input: Entity<InputState>,
    error: Option<SharedString>,
    view: Entity<ArchiveView>,
    id: EntryId,
    /// The number of the list that contains the item.
    generation: usize,
    _subscription: Subscription,
}

impl NameForm {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value();
        let result = self.view.update(cx, |view, cx| {
            if view.generation != self.generation {
                return None;
            }
            view.change(window, cx, |changes| changes.rename(self.id, &name))
        });
        match result {
            Some(Err(error)) => {
                self.error = Some(format::visible(&error.to_string()).into());
                self.input.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }
            Some(Ok(())) | None => window.close_dialog(cx),
        }
    }
}

impl Render for NameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.input.read(cx).value().is_empty();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.input).aria_label("Name")),
                    )
                    .child(
                        Button::new("rename")
                            .primary()
                            .label("Rename")
                            .disabled(is_empty)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
            .map(|this| match &self.error {
                Some(error) => this.child(
                    h_flex()
                        .items_start()
                        .gap_1()
                        .text_size(CAPTION)
                        .text_color(cx.theme().red)
                        .child(Icon::new(IconName::CircleAlert).xsmall())
                        .child(div().flex_1().min_w_0().child(error.clone())),
                ),
                None => this.child(caption(
                    "The archive stays the same until you save the changes",
                    cx,
                )),
            })
    }
}

impl ArchiveView {
    /// Returns the only selected item if it can get another name.
    pub(in crate::ui::archive) fn renamed_item(&self) -> Option<EntryId> {
        let [id] = self.selected()[..] else {
            return None;
        };
        let changes = self.edit.changes.as_ref();
        (!changes.is_some_and(|changes| changes.is_removed(id))).then_some(id)
    }

    /// Asks for the new name of the selected item.
    pub(in crate::ui::archive) fn ask_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.renamed_item() else {
            return;
        };
        let Some(name) = self.change(window, cx, |changes| changes.name(id).to_owned()) else {
            return;
        };
        let (view, generation) = (cx.entity(), self.generation);
        let title = format!("Rename “{}”", format::visible(&name));
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let form = cx.new(|cx| {
            let input = input.clone();
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this: &mut NameForm, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change => {
                        this.error = None;
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
            NameForm {
                input,
                error: None,
                view,
                id,
                generation,
                _subscription: subscription,
            }
        });
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .title(title.clone())
                .w(dialog_width(WIDTH, window))
                .overlay_closable(false)
                .entrance(DialogEntrance::FadeSlide)
                .child(form.clone())
                // The key Return belongs to the field, which checks the name.
                .on_ok(|_, _, _| false)
        });
        // The end of the dialog gives the focus back to the element that has it now.
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }
}
