//! Small elements that several parts of the window share.

use std::{panic::Location, sync::Arc};

use gpui_kit::{
    Action, App, Div, ElementId, FontFeatures, InteractiveElement, Interactivity, IntoElement,
    KeyContext, Keystroke, ParentElement as _, Rems, Role, SharedString,
    StatefulInteractiveElement, Styled as _, Text, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        alert::{Alert, AlertVariant},
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        form::{Field, Form},
        h_flex,
        input::Input,
        notification::Notification,
        radio::{Radio, RadioGroup},
        spinner::Spinner,
        status_bar::StatusBar,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative, rems, text,
};

use crate::{
    assets::IconName,
    theme::{BODY, CAPTION, TITLE, scaled},
};

/// The widest line of an explanation.
const EXPLANATION_WIDTH: f32 = 440.;
/// The space for the focus ring of a control. A scrolling element and the component
/// `StatusBar` cut their content.
pub const FOCUS_RING: f32 = 3.;
/// The distance between the content of a bar and the sides of the window.
pub const BAR_PADDING: f32 = 16.;

/// The height of a line in a [`notification`]. The library uses the same height.
const NOTIFICATION_LINE: Rems = rems(1.25);

/// Creates a text that VoiceOver reads.
///
/// The place of the call identifies the text. A call that runs several times needs a parent
/// with a different ID each time.
#[track_caller]
pub fn readable(text: impl Into<SharedString>) -> Text {
    let text = text.into();
    if text.is_empty() {
        Text::new_inaccessible(text)
    } else {
        Text::new(ElementId::CodeLocation(*Location::caller()), text)
    }
}

/// Shows secondary information as a [`readable`] text.
#[track_caller]
pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    caption_style(cx).child(readable(text))
}

/// Creates a [`caption`] inside an element with a name, such as a button or a row.
///
/// VoiceOver reads only the name and the description of such an element. The caller adds the
/// text to one of them.
pub fn button_caption(text: impl Into<SharedString>, cx: &App) -> Div {
    caption_style(cx).child(text.into())
}

fn caption_style(cx: &App) -> Div {
    div()
        .text_size(CAPTION)
        .text_color(cx.theme().muted_foreground)
}

/// Gives a button a description for VoiceOver.
pub trait Described {
    /// Sets the text that VoiceOver reads after the name.
    fn accessibility_description(self, description: impl Into<SharedString>) -> Self;
}

impl Described for Button {
    fn accessibility_description(mut self, description: impl Into<SharedString>) -> Self {
        // The button of the library has no such method. Its tooltip also sets the
        // description, but the tooltip is visible.
        struct Node<'a>(&'a mut Button);

        impl InteractiveElement for Node<'_> {
            fn interactivity(&mut self) -> &mut Interactivity {
                self.0.interactivity()
            }
        }

        impl StatefulInteractiveElement for Node<'_> {}

        Node(&mut self).aria_description(description);
        self
    }
}

/// Returns the key that performs an action in a key context. No command of the app needs
/// several keys in sequence.
pub fn shortcut(action: &dyn Action, context: &str, window: &Window) -> Option<Keystroke> {
    let context = KeyContext::parse(context).ok()?;
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    let key = binding.keystrokes().first()?;
    Some(Keystroke {
        modifiers: *key.modifiers(),
        key: key.key().into(),
        key_char: None,
    })
}

/// Shows an icon in the color of secondary information.
pub fn quiet_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon)
        .small()
        .text_color(cx.theme().muted_foreground)
}

/// Explains in the middle of a page why the page is empty, or what the user can do.
#[track_caller]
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
        .title(EmptyTitle::new().text_size(TITLE).child(readable(title)));
    Empty::new().size_full().header(match explanation {
        Some(text) => header.description(empty_description(text)),
        None => header,
    })
}

/// Returns the explanation of an area without content.
pub fn empty_description(text: impl Into<SharedString>) -> EmptyDescription {
    EmptyDescription::new().text_size(BODY).child(text!(text))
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
        .child(text!(text))
}

/// Shows an important state. The text must also name the state.
pub fn alert(
    id: impl Into<ElementId>,
    icon: IconName,
    variant: AlertVariant,
    text: impl Into<SharedString>,
) -> Alert {
    Alert::new(id, text.into())
        .with_variant(variant)
        .icon(Icon::new(icon))
        .banner()
        .small()
        .flex_none()
        .line_height(relative(1.45))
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
/// new one. An arrow key selects the next option at once.
pub fn choice(
    id: &'static str,
    label: &'static str,
    options: impl IntoIterator<Item = &'static str>,
    selected: Option<usize>,
    is_disabled: bool,
    on_change: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let options = options.into_iter().enumerate();
    let group = RadioGroup::horizontal(id)
        .gap_x_4()
        .gap_y_1p5()
        .children(options.map(|(index, option)| {
            Radio::new((id, index))
                .small()
                .text_size(BODY)
                .label(option)
        }))
        .selected_index(selected)
        .disabled(is_disabled)
        .on_change(move |index, window, cx| on_change(*index, window, cx));
    // The component `RadioGroup` has no name for VoiceOver.
    div()
        .id(SharedString::from(format!("{id}-options")))
        .role(Role::Group)
        .aria_label(label)
        .child(group)
}

/// Shows a text field with the button that uses its text. The line below has an
/// explanation, or tells what is wrong.
pub fn field_with_button(
    input: Input,
    button: Button,
    explanation: &'static str,
    error: Option<SharedString>,
) -> Form {
    let line = h_flex()
        .w_full()
        .gap_2()
        .child(div().flex_1().min_w_0().child(input))
        .child(button);
    let field = Field::new().child(line);
    Form::vertical().child(match error {
        // The method `error` of the field shows a text without a node for VoiceOver.
        Some(error) => field.description_fn(move |_, cx| {
            h_flex()
                .min_w_0()
                .gap_1()
                .text_color(cx.theme().danger)
                .child(Icon::new(gpui_kit::component::IconName::CircleX).xsmall())
                .child(div().min_w_0().child(text!(error.clone())))
        }),
        None => explained(field, explanation),
    })
}

/// Adds an explanation to a field.
///
/// The method `description` of the field shows a text without a node for VoiceOver.
#[track_caller]
pub fn explained(field: Field, explanation: impl Into<SharedString>) -> Field {
    let id = ElementId::CodeLocation(*Location::caller());
    let explanation = explanation.into();
    field.description_fn(move |_, _| text!(id = id.clone(), explanation.clone()))
}

/// Creates a message in the corner of the window.
///
/// The methods `title` and `message` of the library show texts without a node for VoiceOver.
pub fn notification(title: impl Into<SharedString>, message: Option<SharedString>) -> Notification {
    let title = title.into();
    Notification::new().content(move |_, _, _| {
        let line = || div().text_sm().line_height(NOTIFICATION_LINE);
        v_flex()
            .child(line().font_semibold().child(text!(title.clone())))
            .when_some(message.clone(), |this, message| {
                this.child(line().child(text!(message)))
            })
            .into_any_element()
    })
}

/// Shows a status and its buttons at the end of a window. The status fills the line
/// if it can grow. `padding` is the distance between the content and the sides.
pub fn status_bar(
    padding: f32,
    status: impl IntoElement,
    buttons: impl IntoIterator<Item = Button>,
) -> StatusBar {
    let buttons = h_flex().gap_2().p(px(FOCUS_RING)).children(buttons);
    StatusBar::new()
        .flex_none()
        .w_full()
        .gap_3()
        .pl(px(padding))
        // The buttons end at the same distance from the side as the content above.
        .pr(px(padding - FOCUS_RING))
        .text_size(BODY)
        .child(status)
        .right(buttons)
}

/// Gives all digits the same width, so that numbers in a column are easy to
/// compare and a changing number does not move.
pub fn equal_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}
