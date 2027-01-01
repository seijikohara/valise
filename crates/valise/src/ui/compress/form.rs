//! The choices for a new archive.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Text,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _,
        alert::AlertVariant,
        button::Button,
        checkbox::Checkbox,
        empty::{Empty, EmptyHeader},
        form::{Field, Form},
        h_flex,
        input::Input,
        select::Select,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, text,
};
use valise_core::{CreateFormat, NameIssue};

use super::{CompressView, PADDING, State};
use crate::{
    assets::IconName,
    format,
    model::compression::{LEVELS, Split, format_label, issue_title, level_label},
    theme::{BODY, CAPTION, scaled, text_scale},
    ui::{
        dialogs::{Report, report},
        elements::{
            alert, button_caption, caption, choice, empty_description, explained, icon_button,
            quiet_icon,
        },
    },
};

/// The width of the names of the fields.
const LABEL_WIDTH: f32 = 92.;
/// The width of the list with the sizes of the parts.
const SPLIT_WIDTH: f32 = 110.;
/// The width of the field for the size of a part.
const SIZE_WIDTH: f32 = 90.;
/// The height of a line of controls.
const CONTROL_HEIGHT: f32 = 24.;
const ROW_HEIGHT: f32 = 28.;
/// The largest number of items without a scroll bar.
const VISIBLE_ITEMS: f32 = 5.;

impl CompressView {
    pub(super) fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_editing = self.is_editing();
        let error = match &self.state {
            State::Editing { error: Some(error) } => Some(error.clone()),
            _ => None,
        };
        let issues = self.survey.as_ref().and_then(|survey| survey.as_ref().ok());
        let issues = issues
            .map(|survey| survey.issues.clone())
            .filter(|issues| !issues.is_empty());
        let fields = Form::horizontal()
            .label_width(px(LABEL_WIDTH * text_scale(cx)))
            .label_text_size(BODY)
            .gap_y_3()
            .text_size(BODY)
            .child(self.render_name(is_editing, cx))
            .child(self.render_folder(is_editing, cx))
            .child(self.render_format(is_editing, cx))
            .child(self.render_level(is_editing, cx))
            .child(self.render_password(is_editing, cx))
            .child(self.render_split(is_editing, cx))
            .child(self.render_metadata(is_editing, cx))
            .child(self.render_exclusions(is_editing, cx));
        v_flex()
            .w_full()
            .px(px(PADDING))
            .pt_4()
            .pb_5()
            .gap_4()
            // The choices belong to the running work.
            .when(!is_editing, |this| this.opacity(0.5))
            .child(self.render_items(is_editing, cx))
            .child(fields)
            .children(issues.map(|issues| {
                let text = issue_title(&issues);
                let button = Button::new("show-issues")
                    .outline()
                    .xsmall()
                    .label("Show the names")
                    .on_click(move |_, window, cx| report(issue_report(&issues), window, cx));
                render_issues(text, button, cx)
            }))
            .children(error.map(|error| {
                alert("error", IconName::CircleAlert, AlertVariant::Error, error)
                    .rounded(cx.theme().radius)
                    .text_size(CAPTION)
            }))
    }

    /// Lists the items for the archive. The user cannot select a row, so the component `List`
    /// does not fit.
    fn render_items(&self, is_editing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let rows = self.form.items.iter().enumerate().map(|(index, path)| {
            let icon = if path.is_dir() {
                IconName::Folder
            } else {
                IconName::File
            };
            h_flex()
                .id(("source", index))
                .role(Role::ListItem)
                .aria_label(format::name(path))
                .aria_description(format::location(path))
                .h(scaled(ROW_HEIGHT))
                .w_full()
                .gap_2()
                .pl_3()
                .pr_1()
                .text_size(BODY)
                .child(quiet_icon(icon, cx))
                .child(
                    div()
                        .flex_none()
                        .max_w_72()
                        .truncate()
                        .child(format::name(path)),
                )
                .child(
                    button_caption(format::location(path), cx)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    icon_button(("remove", index), IconName::X, "Remove from the list")
                        .xsmall()
                        .disabled(!is_editing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change(
                                |form| {
                                    form.items.remove(index);
                                },
                                window,
                                cx,
                            );
                        })),
                )
        });
        v_flex()
            .w_full()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("sources")
                    .role(Role::List)
                    .aria_label("Items for the archive")
                    .max_h(scaled(ROW_HEIGHT * VISIBLE_ITEMS + ROW_HEIGHT / 2.))
                    .overflow_y_scroll()
                    .py_1()
                    .children(rows)
                    .when(self.form.items.is_empty(), |this| {
                        let text = empty_description("Drop files and folders here");
                        let header = EmptyHeader::new().description(text);
                        this.child(Empty::new().py_4().header(header))
                    }),
            )
            .child(
                h_flex()
                    .border_t_1()
                    .border_color(theme.border)
                    .p_1()
                    .child(
                        Button::new("add")
                            .small()
                            .outline()
                            .label("Add…")
                            .disabled(!is_editing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_items(window, cx);
                            })),
                    ),
            )
    }

    fn render_name(&self, is_editing: bool, cx: &App) -> Field {
        let extension = format!(".{}", self.form.format.extension());
        const NAME: &str = "Name";
        named_field(NAME).child(
            Input::new(&self.inputs.name)
                .small()
                .aria_label(NAME)
                .disabled(!is_editing)
                .suffix(caption(extension, cx)),
        )
    }

    fn render_folder(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        let button = Button::new("select-folder")
            .small()
            .outline()
            .label("Change…")
            .disabled(!is_editing)
            .on_click(cx.listener(|this, _, window, cx| this.select_folder(window, cx)));
        let folder = format::path(&self.form.folder);
        field("Folder").child(
            h_flex()
                .w_full()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().child(text!(folder)))
                .child(button),
        )
    }

    fn render_format(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        const FORMAT: &str = "Format";
        let view = cx.entity();
        let formats = CreateFormat::ALL;
        let formats = choice(
            "format",
            FORMAT,
            formats.map(format_label),
            formats
                .iter()
                .position(|format| *format == self.form.format),
            !is_editing,
            move |index, window, cx| {
                view.update(cx, |this, cx| {
                    this.change(|form| form.format = CreateFormat::ALL[index], window, cx);
                });
            },
        );
        let field = named_field(FORMAT).child(line(formats));
        match self.form.advice() {
            Some(text) => explained(field, text),
            None => field,
        }
    }

    fn render_level(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        const COMPRESSION: &str = "Compression";
        let view = cx.entity();
        let levels = choice(
            "level",
            COMPRESSION,
            LEVELS.map(level_label),
            LEVELS.iter().position(|level| *level == self.form.level),
            !is_editing,
            move |index, window, cx| {
                view.update(cx, |this, cx| {
                    this.change(|form| form.level = LEVELS[index], window, cx);
                });
            },
        );
        named_field(COMPRESSION).child(line(levels))
    }

    fn render_password(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        let format = self.form.format;
        let is_supported = format.supports_password();
        let protect = Checkbox::new("protect")
            .label("Protect the content with a password")
            .checked(self.form.has_password())
            .disabled(!is_editing || !is_supported)
            .on_change(cx.listener(|this, is_checked: &bool, window, cx| {
                this.change(|form| form.is_protected = *is_checked, window, cx);
                if *is_checked {
                    this.inputs
                        .password
                        .update(cx, |input, cx| input.focus(window, cx));
                }
            }));
        let content = v_flex().w_full().gap_1p5().child(line(protect));
        let field = field("Password");
        if !is_supported {
            return explained(field.child(content), "Only ZIP and 7z can have a password");
        }
        if !self.form.has_password() {
            return field.child(content);
        }
        let input = |state, label: &'static str| {
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .small()
                    .aria_label(label)
                    .disabled(!is_editing)
                    .mask_toggle(),
            )
        };
        let content = content
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(input(&self.inputs.password, "Password"))
                    .child(input(&self.inputs.repeated, "The same password again")),
            )
            .when(format == CreateFormat::SevenZip, |this| {
                this.child(
                    Checkbox::new("encrypt-names")
                        .label("Hide the names of the files too")
                        .checked(self.form.encrypts_names)
                        .disabled(!is_editing)
                        .on_change(cx.listener(|this, is_checked: &bool, window, cx| {
                            this.change(|form| form.encrypts_names = *is_checked, window, cx);
                        })),
                )
            });
        match self.form.password_advice() {
            Some(text) => explained(field.child(content), text),
            None => field.child(content),
        }
    }

    fn render_split(&self, is_editing: bool, cx: &App) -> Field {
        let sizes = Select::new(&self.inputs.split)
            .id("split")
            .small()
            .w(scaled(SPLIT_WIDTH))
            .accessibility_label("Split into parts")
            .disabled(!is_editing);
        let sizes = h_flex().gap_2().child(div().flex_none().child(sizes)).when(
            self.form.split == Split::Other,
            |this| {
                this.child(
                    div().w(scaled(SIZE_WIDTH)).child(
                        Input::new(&self.inputs.part_size)
                            .small()
                            .aria_label("Size of a part in megabytes")
                            .disabled(!is_editing)
                            .suffix(caption("MB", cx)),
                    ),
                )
            },
        );
        let field = field("Parts").child(sizes);
        match self.form.split_advice() {
            Some(text) => explained(field, text),
            None => field,
        }
    }

    fn render_metadata(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        let keep = Checkbox::new("keep-mac-metadata")
            .label("Keep Mac metadata")
            .checked(self.form.keeps_mac_metadata)
            .disabled(!is_editing)
            .on_change(cx.listener(|this, is_checked: &bool, window, cx| {
                this.change(|form| form.keeps_mac_metadata = *is_checked, window, cx);
            }));
        let advice = if self.form.keeps_mac_metadata {
            "Computers without macOS show the metadata as additional files"
        } else {
            "Finder tags, extended attributes, and access control lists"
        };
        explained(field("Metadata").child(line(keep)), advice)
    }

    fn render_exclusions(&self, is_editing: bool, cx: &mut Context<Self>) -> Field {
        let mac = Checkbox::new("omit-mac-files")
            .label("Files that macOS adds, such as .DS_Store")
            .checked(self.form.omits_mac_files)
            .disabled(!is_editing)
            .on_change(cx.listener(|this, is_checked: &bool, window, cx| {
                this.change(|form| form.omits_mac_files = *is_checked, window, cx);
            }));
        let developer = Checkbox::new("omit-developer-files")
            .label("Developer folders, such as .git, node_modules, and target")
            .checked(self.form.omits_developer_files)
            .disabled(!is_editing)
            .on_change(cx.listener(|this, is_checked: &bool, window, cx| {
                this.change(|form| form.omits_developer_files = *is_checked, window, cx);
            }));
        field("Leave out").child(v_flex().child(line(mac)).child(line(developer)))
    }
}

fn issue_report(issues: &[NameIssue]) -> Report {
    Report {
        title: issue_title(issues).into(),
        text: "You can create the archive. A person with Windows cannot extract these items, or \
               gets other names."
            .into(),
        rows: issues
            .iter()
            .map(|issue| (issue.path.clone().into(), issue.problem.to_string().into()))
            .collect(),
        items: Vec::new(),
    }
}

/// Returns a field whose name is next to the first line of its controls.
fn field(label: &'static str) -> Field {
    field_with(move || text!(label))
}

/// Returns a [`field`] whose control has the same name. VoiceOver reads the name of the
/// control, so the visible text has no node.
fn named_field(label: &'static str) -> Field {
    field_with(move || Text::new_inaccessible(label.into()))
}

fn field_with(label: impl Fn() -> Text + 'static) -> Field {
    Field::new()
        .items_start()
        .label_fn(move |_, _| h_flex().h(scaled(CONTROL_HEIGHT)).child(label()))
}

/// Gives a control without a frame the height of the other controls.
fn line(control: impl IntoElement) -> Div {
    h_flex().min_h(scaled(CONTROL_HEIGHT)).child(control)
}

/// Shows the problems of the names, with the button that lists the names.
///
/// The component `Alert` accepts only a text as its content, so a message with a
/// button cannot use the component.
fn render_issues(text: String, button: Button, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(theme.radius)
        .bg(theme.yellow.opacity(0.1))
        .text_size(CAPTION)
        .child(
            Icon::new(IconName::TriangleAlert)
                .small()
                .text_color(theme.yellow),
        )
        .child(div().flex_1().min_w_0().child(text!(text)))
        .child(button)
}
