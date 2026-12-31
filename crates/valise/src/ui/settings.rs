//! The settings.

#[cfg(test)]
mod tests;

use std::{path::Path, rc::Rc};

use futures_channel::oneshot;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _, ToggleGroup},
        checkbox::Checkbox,
        dialog::{DialogEntrance, DialogFooter},
        h_flex,
        switch::Switch,
        tab::{Tab, TabBar},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use valise_core::CreateFormat;

use super::{
    dialogs::{close_button, dialog_width},
    elements::{caption, choice},
};
use crate::{
    desktop, format,
    model::{
        compression::{LEVELS, format_advice, format_label, level_label},
        file_types::{Change, FILE_TYPES, Opener},
    },
    settings::{Destination, OnOpen, Settings, Values},
    theme::{BODY, scaled},
};

const WIDTH: f32 = 500.;
/// All pages have the same height, so that the tabs do not move.
const PAGE_HEIGHT: f32 = 218.;
/// The width of the names of the fields.
const LABEL_WIDTH: f32 = 104.;
const ROW_HEIGHT: f32 = 32.;
/// The height of a line of controls.
const CONTROL_HEIGHT: f32 = 24.;

const OPENINGS: [(OnOpen, &str); 2] = [
    (OnOpen::ShowContent, "Show the content"),
    (OnOpen::Extract, "Extract at once"),
];
const DESTINATIONS: [(Destination, &str); 3] = [
    (Destination::SameFolder, "Same folder"),
    (Destination::Ask, "Ask each time"),
    (Destination::Folder, "One folder"),
];

/// A part of the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Compress,
    FileTypes,
}

impl Page {
    const ALL: [Self; 3] = [Self::General, Self::Compress, Self::FileTypes];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Compress => "Compress",
            Self::FileTypes => "File types",
        }
    }
}

/// The fields of the settings. Every change applies at once.
struct SettingsView {
    page: Page,
    /// The default apps in the order of [`FILE_TYPES`].
    openers: Vec<Opener>,
    /// Why a default app is still the same.
    error: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

/// Shows a page of the settings.
pub fn open(page: Page, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| SettingsView::new(page, window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title("Settings")
            .w(dialog_width(WIDTH, window))
            .entrance(DialogEntrance::FadeSlide)
            .child(view.clone())
            .footer(DialogFooter::new().child(close_button("Done")))
    });
}

impl SettingsView {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            page,
            openers: Vec::new(),
            error: None,
            _subscriptions: [
                cx.observe_global::<Settings>(|_, cx| cx.notify()),
                // The user can change the default apps in the Finder.
                cx.observe_window_activation(window, |this, _, cx| this.read_openers(cx)),
            ],
        };
        view.read_openers(cx);
        view
    }

    fn read_openers(&mut self, cx: &mut Context<Self>) {
        let desktop = desktop::get(cx);
        self.openers = FILE_TYPES
            .iter()
            .map(|file_type| file_type.opener(desktop.as_ref()))
            .collect();
        cx.notify();
    }

    /// Selects one folder for all archives.
    fn select_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select".into()),
        });
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(folders))) = folder.await else {
                return;
            };
            if let Some(folder) = folders.into_iter().next() {
                cx.update(|_, cx| {
                    Settings::update(cx, |values| {
                        values.destination = Destination::Folder;
                        values.folder = Some(folder);
                    });
                })
                .ok();
            }
        })
        .detach();
    }

    /// Makes Valise the default app for types, or returns to the previous apps.
    fn set_openers(
        &mut self,
        positions: impl IntoIterator<Item = usize>,
        is_valise: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let desktop = desktop::get(cx);
        let types = positions.into_iter().map(|position| &FILE_TYPES[position]);
        let mut changes: Vec<Change> = Vec::new();
        if is_valise {
            Settings::update(cx, |values| {
                for file_type in types {
                    changes.extend(file_type.select(desktop.as_ref(), values));
                }
            });
        } else {
            let values = Settings::get(cx);
            for file_type in types {
                changes.extend(file_type.give_back(desktop.as_ref(), values));
            }
        }
        self.error = None;
        cx.spawn_in(window, async move |this, cx| {
            let mut error = None;
            // macOS can show a question for each type, so one follows the other.
            for Change { extension, app } in changes {
                let (sender, result) = oneshot::channel();
                desktop.set_default_app(
                    extension,
                    &app,
                    Box::new(move |result| {
                        // The settings can be closed.
                        let _ = sender.send(result);
                    }),
                );
                if let Ok(Err(reason)) = result.await {
                    error = Some(format!("The app for .{extension} is the same. {reason}"));
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.error = error.map(SharedString::from);
                this.read_openers(cx);
            });
        })
        .detach();
    }

    fn render_general(&self, cx: &mut Context<Self>) -> AnyElement {
        let values = Settings::get(cx).clone();
        let folder = values.destination == Destination::Folder;
        let folder = folder.then_some(values.folder.as_deref()).flatten();
        let opening = select_value(
            "on-open",
            "Archives from the Finder",
            OPENINGS,
            values.on_open,
            cx,
            |on_open, _, cx| Settings::update(cx, |values| values.on_open = on_open),
        );
        let view = cx.entity();
        let destination = select_value(
            "destination",
            "Extract to",
            DESTINATIONS,
            values.destination,
            cx,
            move |destination, window, cx| {
                // This choice needs a folder first.
                if destination == Destination::Folder && Settings::get(cx).folder.is_none() {
                    view.update(cx, |this, cx| this.select_folder(window, cx));
                } else {
                    Settings::update(cx, |values| values.destination = destination);
                }
            },
        );
        v_flex()
            .gap_4()
            .child(field(
                "From the Finder",
                v_flex().gap_1().child(opening).child(caption(
                    match values.on_open {
                        OnOpen::ShowContent => "A window shows the items of the archive first",
                        OnOpen::Extract => "A small window shows the progress",
                    },
                    cx,
                )),
                cx,
            ))
            .child(field(
                "Extract to",
                v_flex()
                    .gap_1()
                    .child(destination)
                    .map(|this| match folder {
                        Some(folder) => this.child(render_folder(folder, cx)),
                        None => this.child(caption(
                            match values.destination {
                                Destination::Ask => "You select a folder for each archive",
                                _ => "The items are next to the archive",
                            },
                            cx,
                        )),
                    }),
                cx,
            ))
            .child(field(
                "Afterwards",
                v_flex()
                    .child(check(
                        "move-to-trash",
                        "Move the archive to the Trash",
                        values.moves_to_trash,
                        |values, is_checked| values.moves_to_trash = is_checked,
                    ))
                    .child(check(
                        "reveal-items",
                        "Show the new items in the Finder",
                        values.reveals_items,
                        |values, is_checked| values.reveals_items = is_checked,
                    )),
                cx,
            ))
            .child(field("Text size", text_size(&values), cx))
            .into_any_element()
    }

    fn render_compress(cx: &mut Context<Self>) -> AnyElement {
        let values = Settings::get(cx).clone();
        let formats = select_value(
            "default-format",
            "Format",
            CreateFormat::ALL.map(|format| (format, format_label(format))),
            values.format,
            cx,
            |format, _, cx| Settings::update(cx, |values| values.format = format),
        );
        let levels = select_value(
            "default-level",
            "Compression",
            LEVELS.map(|level| (level, level_label(level))),
            values.level,
            cx,
            |level, _, cx| Settings::update(cx, |values| values.level = level),
        );
        v_flex()
            .gap_4()
            .child(field(
                "Format",
                v_flex()
                    .gap_1()
                    .child(formats)
                    .child(caption(format_advice(values.format), cx)),
                cx,
            ))
            .child(field("Compression", levels, cx))
            .child(field(
                "Leave out",
                v_flex()
                    .child(check(
                        "default-omit-mac-files",
                        "Files that macOS adds, such as .DS_Store",
                        values.omits_mac_files,
                        |values, is_checked| values.omits_mac_files = is_checked,
                    ))
                    .child(check(
                        "default-omit-developer-files",
                        "Developer folders, such as .git and target",
                        values.omits_developer_files,
                        |values, is_checked| values.omits_developer_files = is_checked,
                    )),
                cx,
            ))
            .child(field(
                "",
                caption("Each new archive starts with these options", cx),
                cx,
            ))
            .into_any_element()
    }

    fn render_file_types(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let rows = FILE_TYPES.iter().zip(&self.openers).enumerate().map(
            |(position, (file_type, opener))| {
                let app = opener.name.clone();
                h_flex()
                    .id(("file-type", position))
                    .role(Role::ListItem)
                    .h(scaled(ROW_HEIGHT))
                    .w_full()
                    .gap_3()
                    .pl_3()
                    .pr_4()
                    .text_size(BODY)
                    .child(div().w_24().flex_none().child(file_type.label))
                    .child(caption(file_type.names(), cx).w_24().flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(app.unwrap_or_else(|| "No app".to_owned())),
                    )
                    .child(
                        Switch::new(("open-with-valise", position))
                            .small()
                            .accessibility_label(format!("Open {} with Valise", file_type.label))
                            .checked(opener.is_valise)
                            .disabled(!opener.can_change)
                            .on_change(cx.listener(move |this, is_on: &bool, window, cx| {
                                this.set_openers([position], *is_on, window, cx);
                            })),
                    )
            },
        );
        let others: Vec<usize> = (0..FILE_TYPES.len())
            .filter(|position| {
                self.openers
                    .get(*position)
                    .is_some_and(|opener| opener.can_change && !opener.is_valise)
            })
            .collect();
        let hint: SharedString = match &self.error {
            Some(error) => error.clone(),
            None if desktop::get(cx).own_app().is_none() => {
                "The Finder can open files only with the app bundle of Valise".into()
            }
            None => "The Finder opens these files with the app in the list".into(),
        };
        let color = if self.error.is_some() {
            theme.red
        } else {
            theme.muted_foreground
        };
        v_flex()
            .size_full()
            .gap_3()
            .child(
                v_flex()
                    .id("file-types")
                    .role(Role::List)
                    .aria_label("Default apps")
                    .flex_1()
                    .min_h_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .flex_none()
                            .w_full()
                            .pl_3()
                            .pr_4()
                            .py_1p5()
                            .gap_3()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(caption("Type", cx).w_24().flex_none())
                            .child(caption("Extension", cx).w_24().flex_none())
                            .child(caption("Opens with", cx).flex_1())
                            .child(caption("Open with Valise", cx).flex_none()),
                    )
                    .child(
                        div()
                            .id("file-type-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(rows),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .gap_3()
                    .child(caption(hint, cx).flex_1().min_w_0().text_color(color))
                    .child(
                        div().flex_none().child(
                            Button::new("use-for-all")
                                .outline()
                                .small()
                                .label("Use Valise for all types")
                                .disabled(others.is_empty())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_openers(others.clone(), true, window, cx);
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.page {
            Page::General => self.render_general(cx),
            Page::Compress => Self::render_compress(cx),
            Page::FileTypes => self.render_file_types(cx),
        };
        v_flex()
            .w_full()
            .gap_4()
            .child(
                TabBar::new("pages")
                    .underline()
                    .small()
                    .selected_index(
                        Page::ALL
                            .iter()
                            .position(|page| *page == self.page)
                            .unwrap_or_default(),
                    )
                    .children(Page::ALL.map(|page| Tab::new().label(page.label())))
                    .on_click(cx.listener(|this, position: &usize, _, cx| {
                        this.page = Page::ALL[*position];
                        cx.notify();
                    })),
            )
            .child(div().w_full().h(scaled(PAGE_HEIGHT)).child(page))
    }
}

/// Lets the user select one of a few values.
fn select_value<T: Copy + PartialEq + 'static, const N: usize>(
    id: &'static str,
    label: &'static str,
    options: [(T, &'static str); N],
    selected: T,
    cx: &App,
    on_change: impl Fn(T, &mut Window, &mut App) + 'static,
) -> ToggleGroup {
    choice(
        id,
        label,
        options.map(|(_, label)| label),
        options.iter().position(|(value, _)| *value == selected),
        false,
        cx,
        move |index, window, cx| on_change(options[index].0, window, cx),
    )
}

/// Shows the text size with the buttons that change it.
fn text_size(values: &Values) -> impl IntoElement + use<> {
    let step = |id: &'static str, sign: &'static str, label: &'static str, is_larger| {
        let mut next = values.clone();
        next.change_text_size(is_larger);
        Button::new(id)
            .outline()
            .small()
            .label(sign)
            .accessibility_label(label)
            .disabled(next == *values)
            .on_click(move |_, _, cx: &mut App| {
                Settings::update(cx, |values| values.change_text_size(is_larger));
            })
    };
    let is_original = values.text_size == Values::default().text_size;
    h_flex()
        .gap_2()
        .child(step("smaller-text", "\u{2212}", "Smaller text", false))
        .child(
            div()
                .w_10()
                .text_center()
                .child(format!("{}%", values.text_percent())),
        )
        .child(step("larger-text", "+", "Larger text", true))
        .child(
            Button::new("reset-text")
                .ghost()
                .small()
                .label("Reset")
                .disabled(is_original)
                .on_click(|_, _, cx| Settings::update(cx, Values::reset_text_size)),
        )
}

/// Shows a checkbox that writes its state to the settings.
fn check(
    id: &'static str,
    label: &'static str,
    is_checked: bool,
    write: impl Fn(&mut Values, bool) + 'static,
) -> Div {
    let write = Rc::new(write);
    h_flex().h(scaled(CONTROL_HEIGHT)).child(
        Checkbox::new(id)
            .label(label)
            .checked(is_checked)
            .on_change(move |is_checked, _, cx| {
                Settings::update(cx, |values| write(values, *is_checked));
            }),
    )
}

/// Shows the folder for all archives.
fn render_folder(folder: &Path, cx: &mut Context<SettingsView>) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(BODY)
                .child(format::path(folder)),
        )
        .child(
            div().flex_none().child(
                Button::new("change-folder")
                    .outline()
                    .xsmall()
                    .label("Change…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_folder(window, cx);
                    })),
            ),
        )
}

/// Shows a control next to its name.
fn field(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .text_size(BODY)
        .child(
            h_flex()
                .flex_none()
                .w(scaled(LABEL_WIDTH))
                .h(scaled(CONTROL_HEIGHT))
                .justify_end()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}
