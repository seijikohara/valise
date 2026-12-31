//! The field for the password of an archive.

use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Subscription, Window,
    component::{
        Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogEntrance,
        input::{Input, InputEvent, InputState},
    },
};
use valise_core::{Control, Error};

use super::{dialogs::dialog_width, elements::field_with_button};
use crate::work::Work;

const WIDTH: f32 = 440.;

/// A field and a button. The owner checks the password.
pub struct PasswordForm {
    input: Entity<InputState>,
    /// The label of the button.
    button: SharedString,
    error: Option<SharedString>,
    is_checking: bool,
    /// The check for a question of [`ask`].
    work: Option<Work>,
    _subscription: Subscription,
}

/// The user entered this password.
#[derive(Clone, Debug)]
pub struct Submit(pub String);

impl EventEmitter<Submit> for PasswordForm {}

impl PasswordForm {
    pub fn new(
        button: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let subscription = cx.subscribe(&input, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.submit(cx),
            InputEvent::Change => {
                this.error = None;
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur => {}
        });
        Self {
            input,
            button: button.into(),
            error: None,
            is_checking: false,
            work: None,
            _subscription: subscription,
        }
    }

    /// Moves the focus to the field.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Tells the user why the password does not fit.
    pub fn show_error(
        &mut self,
        error: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = Some(error.into());
        self.is_checking = false;
        self.focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let password = self.input.read(cx).value().to_string();
        if password.is_empty() || self.is_checking {
            return;
        }
        self.is_checking = true;
        self.error = None;
        cx.emit(Submit(password));
        cx.notify();
    }
}

impl Render for PasswordForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.input.read(cx).value().is_empty();
        let input = Input::new(&self.input).aria_label("Password").mask_toggle();
        let submit = Button::new("submit-password")
            .primary()
            .label(self.button.clone())
            .loading(self.is_checking)
            .disabled(is_empty)
            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)));
        field_with_button(
            input,
            submit,
            "Valise forgets the password when you close the window",
            self.error.clone(),
        )
    }
}

/// Asks for a password in front of the window. `check` runs in a background thread.
/// `accept` gets the password unless the check returned [`Error::WrongPassword`].
pub fn ask(
    check: impl Fn(&str, &Control) -> Result<(), Error> + Clone + Send + 'static,
    is_wrong: bool,
    window: &mut Window,
    cx: &mut App,
    accept: impl Fn(String, &mut Window, &mut App) + 'static,
    cancel: impl Fn(&mut Window, &mut App) + 'static,
) {
    let form = cx.new(|cx| PasswordForm::new("Unlock", window, cx));
    let accept = Rc::new(accept);
    window
        .subscribe(&form, cx, move |form, Submit(password), window, cx| {
            let (check, accept) = (check.clone(), accept.clone());
            form.update(cx, |form, cx| {
                let entered = password.clone();
                let password = password.clone();
                let work = Work::read(
                    window,
                    cx,
                    move |control| check(&entered, control),
                    |_, _, _| {},
                    move |this: &mut PasswordForm, result, window, cx| match result {
                        Err(error @ Error::WrongPassword) => {
                            this.show_error(error.to_string(), window, cx);
                        }
                        // The operation reports all other errors.
                        _ => {
                            window.close_dialog(cx);
                            window.defer(cx, move |window, cx| accept(password, window, cx));
                        }
                    },
                );
                form.work = Some(work);
            });
        })
        .detach();
    let cancel = Rc::new(cancel);
    let content = form.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        let cancel = cancel.clone();
        dialog
            .title("The archive has a password")
            .w(dialog_width(WIDTH, window))
            .centered()
            .overlay_closable(false)
            .entrance(DialogEntrance::FadeSlide)
            .child(content.clone())
            // The key Return belongs to the field, which checks the password.
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, window, cx| {
                cancel(window, cx);
                true
            })
    });
    // The end of the dialog gives the focus back to the element that had it before.
    form.update(cx, |form, cx| {
        if is_wrong {
            form.show_error(Error::WrongPassword.to_string(), window, cx);
        } else {
            form.focus(window, cx);
        }
    });
}
