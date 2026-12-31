//! The choices for a new archive.

use gpui_kit::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _,
        button::Button,
        checkbox::Checkbox,
        empty::{Empty, EmptyHeader},
        h_flex,
        input::Input,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use valise_core::{CreateFormat, NameIssue};

use super::{CompressView, PADDING, State};
use crate::{
    assets::IconName,
    format,
    model::compression::{LEVELS, Split, format_label, issue_title, level_label},
    theme::{BODY, CAPTION, scaled},
    ui::{
        dialogs::{Report, report},
        elements::{caption, choice, empty_description, icon_button, quiet_icon},
    },
};

/// The width of the names of the fields.
const LABEL_WIDTH: f32 = 92.;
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
        v_flex()
            .w_full()
            .px(px(PADDING))
            .pt_4()
            .pb_5()
            .gap_4()
            // The choices belong to the running work.
            .when(!is_editing, |this| this.opacity(0.5))
            .child(self.render_items(is_editing, cx))
            .child(self.render_place(is_editing, cx))
            .child(self.render_format(is_editing, cx))
            .child(self.render_password(is_editing, cx))
            .child(self.render_split(is_editing, cx))
            .child(self.render_metadata(is_editing, cx))
            .child(self.render_exclusions(is_editing, cx))
            .children(issues.map(|issues| {
                notice(
                    IconName::TriangleAlert,
                    cx.theme().yellow,
                    issue_title(&issues).into(),
                    Some(
                        Button::new("show-issues")
                            .outline()
                            .xsmall()
                            .label("Show the names")
                            .on_click(move |_, window, cx| {
                                report(issue_report(&issues), window, cx);
                            }),
                    ),
                    cx,
                )
            }))
            .children(
                error.map(|error| notice(IconName::CircleAlert, cx.theme().red, error, None, cx)),
            )
    }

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
                    caption(format::location(path), cx)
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
            .rounded(px(10.))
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

    fn render_place(&self, is_editing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let extension = format!(".{}", self.form.format.extension());
        v_flex()
            .w_full()
            .gap_2()
            .child(field(
                "Name",
                Input::new(&self.inputs.name)
                    .small()
                    .aria_label("Name")
                    .disabled(!is_editing)
                    .suffix(caption(extension, cx)),
                cx,
            ))
            .child(field(
                "Folder",
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format::path(&self.form.folder)),
                    )
                    .child(
                        Button::new("select-folder")
                            .small()
                            .outline()
                            .label("Change…")
                            .disabled(!is_editing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_folder(window, cx);
                            })),
                    ),
                cx,
            ))
    }

    fn render_format(&self, is_editing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let formats = choice(
            "format",
            "Format",
            CreateFormat::ALL.map(format_label),
            CreateFormat::ALL
                .iter()
                .position(|format| *format == self.form.format),
            !is_editing,
            cx,
            {
                let view = view.clone();
                move |index, window, cx| {
                    view.update(cx, |this, cx| {
                        this.change(|form| form.format = CreateFormat::ALL[index], window, cx);
                    });
                }
            },
        );
        let levels = choice(
            "level",
            "Compression",
            LEVELS.map(level_label),
            LEVELS.iter().position(|level| *level == self.form.level),
            !is_editing,
            cx,
            move |index, window, cx| {
                view.update(cx, |this, cx| {
                    this.change(|form| form.level = LEVELS[index], window, cx);
                });
            },
        );
        v_flex()
            .w_full()
            .gap_2()
            .child(field(
                "Format",
                v_flex()
                    .gap_1()
                    .child(formats)
                    .children(self.form.advice().map(|text| caption(text, cx))),
                cx,
            ))
            .child(field("Compression", levels, cx))
    }

    fn render_password(
        &self,
        is_editing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
        let content = if self.form.has_password() {
            let input = |state, label: &'static str| {
                div().flex_1().min_w_0().child(
                    Input::new(state)
                        .small()
                        .aria_label(label)
                        .disabled(!is_editing)
                        .mask_toggle(),
                )
            };
            content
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
                })
                .children(self.form.password_advice().map(|text| caption(text, cx)))
        } else if is_supported {
            content
        } else {
            content.child(caption("Only ZIP and 7z can have a password", cx))
        };
        field("Password", content, cx)
    }

    fn render_split(&self, is_editing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let sizes = choice(
            "split",
            "Split into parts",
            Split::ALL.map(Split::label),
            Split::ALL
                .iter()
                .position(|split| *split == self.form.split),
            !is_editing,
            cx,
            move |index, window, cx| {
                view.update(cx, |this, cx| {
                    this.change(|form| form.split = Split::ALL[index], window, cx);
                    if this.form.split == Split::Other {
                        this.inputs
                            .part_size
                            .update(cx, |input, cx| input.focus(window, cx));
                    }
                });
            },
        );
        field(
            "Parts",
            v_flex()
                .gap_2()
                .child(sizes)
                .when(self.form.split == Split::Other, |this| {
                    this.child(
                        div().w(scaled(SIZE_WIDTH)).child(
                            Input::new(&self.inputs.part_size)
                                .small()
                                .aria_label("Size of a part in megabytes")
                                .disabled(!is_editing)
                                .suffix(caption("MB", cx)),
                        ),
                    )
                })
                .children(self.form.split_advice().map(|text| caption(text, cx))),
            cx,
        )
    }

    fn render_metadata(
        &self,
        is_editing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
        field(
            "Metadata",
            v_flex()
                .gap_1()
                .child(line(keep))
                .child(caption(advice, cx)),
            cx,
        )
    }

    fn render_exclusions(
        &self,
        is_editing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
        field(
            "Leave out",
            v_flex().child(line(mac)).child(line(developer)),
            cx,
        )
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

/// Shows a control next to its name.
fn field(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .text_size(BODY)
        .child(
            div()
                .flex_none()
                .flex()
                .w(scaled(LABEL_WIDTH))
                .h(scaled(CONTROL_HEIGHT))
                .items_center()
                .justify_end()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// Gives a checkbox the height of the other controls.
fn line(checkbox: Checkbox) -> Div {
    h_flex().h(scaled(CONTROL_HEIGHT)).child(checkbox)
}

/// Shows a problem at the end of the form.
fn notice(
    icon: IconName,
    color: gpui_kit::Hsla,
    text: SharedString,
    action: Option<Button>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(6.))
        .bg(color.opacity(0.1))
        .text_size(CAPTION)
        .text_color(cx.theme().foreground)
        .child(Icon::new(icon).small().text_color(color))
        .child(div().flex_1().min_w_0().child(text))
        .children(action)
        .into_any_element()
}
