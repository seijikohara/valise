//! The settings.

#[cfg(test)]
mod tests;

use futures_channel::oneshot;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
        alert::AlertVariant,
        button::{Button, ButtonVariants as _},
        dialog::DialogEntrance,
        h_flex,
        setting::{
            SettingField, SettingGroup, SettingItem, SettingPage, Settings as Pages, SettingsState,
        },
        switch::Switch,
        v_flex,
    },
    div, px,
};
use valise_core::CreateFormat;

use super::{
    dialogs::dialog_width,
    elements::{alert, choice},
    repeats::ignore_foreign_repeats,
};
use crate::{
    assets::IconName,
    desktop, format,
    model::{
        compression::{LEVELS, format_advice, format_label, level_label},
        file_types::{Change, FILE_TYPES, Opener},
    },
    settings::{Destination, OnOpen, Settings, Values},
    theme::{BODY, scaled},
};

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 460.;
/// The height of the title, the margins of the dialog, and the margins of the window.
const HEIGHT_AROUND_PAGES: f32 = 112.;
/// The width of the list with the pages.
const PAGE_LIST_WIDTH: f32 = 170.;

const OPENINGS: [(OnOpen, &str); 2] = [
    (OnOpen::ShowContent, "Show the content"),
    (OnOpen::Extract, "Extract at once"),
];
const DESTINATIONS: [(Destination, &str); 3] = [
    (Destination::SameFolder, "Same folder"),
    (Destination::Ask, "Ask each time"),
    (Destination::Folder, "One folder"),
];

/// The pages of the settings. Every change applies at once.
struct SettingsView {
    pages: Entity<SettingsState>,
    /// The default apps in the order of [`FILE_TYPES`].
    openers: Vec<Opener>,
    /// Why a default app is still the same.
    error: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

/// Shows the settings.
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| SettingsView::new(window, cx));
    let pages = view.read(cx).pages.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title("Settings")
            .w(dialog_width(WIDTH, window))
            .entrance(DialogEntrance::FadeSlide)
            // The key Return belongs to the search, and must not close the dialog.
            .on_ok(|_, _, _| false)
            .child(view.clone())
    });
    // The dialog takes the focus when it appears for the first time.
    window.defer(cx, move |window, cx| {
        pages.focus_handle(cx).focus(window, cx);
    });
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            pages: cx.new(|cx| SettingsState::new(window, cx)),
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

    /// Makes Valise the default app for types, or returns to the previous apps.
    fn set_openers(
        &mut self,
        positions: impl IntoIterator<Item = usize>,
        is_valise: bool,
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
        cx.spawn(async move |this, cx| {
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

    /// Returns the page with the default app for each type of archive.
    fn file_types_page(&self, cx: &Context<Self>) -> SettingPage {
        let view = cx.entity();
        let others: Vec<usize> = (0..FILE_TYPES.len())
            .filter(|position| {
                self.openers
                    .get(*position)
                    .is_some_and(|opener| opener.can_change && !opener.is_valise)
            })
            .collect();
        let use_for_all = SettingField::render({
            let view = view.clone();
            move |_, _, _| {
                let (view, others) = (view.clone(), others.clone());
                let button = Button::new("use-for-all")
                    .outline()
                    .small()
                    .label("Use Valise for all types")
                    .disabled(others.is_empty())
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.set_openers(others.iter().copied(), true, cx);
                        });
                    });
                // A narrow page stretches the field.
                h_flex().child(button)
            }
        });
        let hint = if desktop::get(cx).own_app().is_none() {
            "The Finder can open files only with the app bundle of Valise"
        } else {
            "A switch makes Valise the default app of the Finder"
        };
        let types = FILE_TYPES.iter().zip(&self.openers).enumerate();
        let types = types.map(|(position, (file_type, opener))| {
            let view = view.clone();
            let (is_valise, can_change) = (opener.is_valise, opener.can_change);
            let field = SettingField::render(move |_, _, _| {
                let view = view.clone();
                Switch::new(("open-with-valise", position))
                    .small()
                    .accessibility_label(format!("Open {} with Valise", file_type.label))
                    .checked(is_valise)
                    .disabled(!can_change)
                    .on_change(move |is_on, _, cx| {
                        view.update(cx, |this, cx| this.set_openers([position], *is_on, cx));
                    })
            });
            let app = opener.name.as_deref().unwrap_or("no app");
            SettingItem::new(file_type.label, field)
                .id(file_type.label)
                .description(format!("{} opens with {app}", file_type.names()))
        });
        page("File types", IconName::FileArchive)
            .group(
                SettingGroup::new()
                    .item(SettingItem::new("All types", use_for_all).description(hint)),
            )
            .group(SettingGroup::new().title("Default app").items(types))
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = window.viewport_size().height - px(HEIGHT_AROUND_PAGES);
        let height = scaled(HEIGHT).to_pixels(window.rem_size()).min(space);
        let theme = cx.theme();
        let (radius, border) = (theme.radius, theme.border);
        let error = self.error.clone().map(|error| {
            alert("error", IconName::CircleAlert, AlertVariant::Error, error)
                .rounded(radius)
                .text_size(BODY)
        });
        ignore_foreign_repeats(v_flex())
            .h(height)
            .gap_2()
            .children(error)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(radius)
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .child(
                        Pages::new("settings")
                            .state(&self.pages)
                            .sidebar_width(scaled(PAGE_LIST_WIDTH).to_pixels(window.rem_size()))
                            .page(extraction_page(Settings::get(cx)))
                            .page(compression_page(Settings::get(cx)))
                            .page(self.file_types_page(cx))
                            .page(appearance_page()),
                    ),
            )
    }
}

fn extraction_page(values: &Values) -> SettingPage {
    let destination = SettingField::render(|_, _, cx| {
        let selected = Settings::get(cx).destination;
        choice(
            "destination",
            "Extract to",
            DESTINATIONS.map(|(_, label)| label),
            DESTINATIONS
                .iter()
                .position(|(value, _)| *value == selected),
            false,
            |index, _, cx| {
                let destination = DESTINATIONS[index].0;
                // This choice needs a folder first.
                if destination == Destination::Folder && Settings::get(cx).folder.is_none() {
                    select_folder(cx);
                } else {
                    Settings::update(cx, |values| values.destination = destination);
                }
            },
        )
    });
    let destination = SettingItem::new("Extract to", destination)
        .id("Extract to")
        .description(match values.destination {
            Destination::SameFolder => "The items are next to the archive",
            Destination::Ask => "You select a folder for each archive",
            Destination::Folder => "All archives use the same folder",
        });
    let folder = values.folder.as_deref();
    let folder = folder.filter(|_| values.destination == Destination::Folder);
    let folder = folder.map(|folder| {
        let button = SettingField::render(|_, _, _| {
            let button = Button::new("change-folder")
                .outline()
                .small()
                .label("Change…")
                .on_click(|_, _, cx| select_folder(cx));
            h_flex().child(button)
        });
        SettingItem::new("Folder", button).description(format::path(folder))
    });
    let extraction = SettingGroup::new()
        .item(select_value(
            "on-open",
            "Archives from the Finder",
            match values.on_open {
                OnOpen::ShowContent => "A window shows the items first",
                OnOpen::Extract => "A small window shows the progress",
            },
            OPENINGS,
            |values| values.on_open,
            |values, on_open| values.on_open = on_open,
        ))
        .item(destination)
        .items(folder);
    let afterwards = SettingGroup::new()
        .title("Afterwards")
        .item(switch(
            "Move the archive to the Trash",
            "Valise moves the archive only after a complete extraction",
            |values| values.moves_to_trash,
            |values, is_on| values.moves_to_trash = is_on,
        ))
        .item(switch(
            "Show the new items in the Finder",
            "The Finder selects the items in their folder",
            |values| values.reveals_items,
            |values, is_on| values.reveals_items = is_on,
        ));
    page("Extraction", IconName::PackageOpen)
        .group(extraction)
        .group(afterwards)
}

fn compression_page(values: &Values) -> SettingPage {
    let archive = SettingGroup::new()
        .item(select_value(
            "default-format",
            "Format",
            format_advice(values.format),
            CreateFormat::ALL.map(|format| (format, format_label(format))),
            |values| values.format,
            |values, format| values.format = format,
        ))
        .item(select_value(
            "default-level",
            "Compression",
            "A smaller archive needs more time",
            LEVELS.map(|level| (level, level_label(level))),
            |values| values.level,
            |values, level| values.level = level,
        ));
    let exclusions = SettingGroup::new()
        .item(switch(
            "Leave out the files of macOS",
            "Files that macOS adds, such as .DS_Store",
            |values| values.omits_mac_files,
            |values, is_on| values.omits_mac_files = is_on,
        ))
        .item(switch(
            "Leave out developer folders",
            "Folders such as .git, node_modules, and target",
            |values| values.omits_developer_files,
            |values, is_on| values.omits_developer_files = is_on,
        ));
    page("Compression", IconName::Package)
        .description("Each new archive starts with these options")
        .group(archive)
        .group(exclusions)
}

fn appearance_page() -> SettingPage {
    let field = SettingField::render(|_, _, cx| text_size(Settings::get(cx)));
    page("Appearance", IconName::ALargeSmall).group(SettingGroup::new().item(
        SettingItem::new("Text size", field).description("The size of the text in all windows"),
    ))
}

/// Returns a page without the button that resets its settings.
fn page(title: &'static str, icon: IconName) -> SettingPage {
    SettingPage::new(title)
        .icon(Icon::new(icon))
        .resettable(false)
}

/// Returns a setting that is on or off. The title also identifies the setting.
fn switch(
    title: &'static str,
    explanation: &'static str,
    get: fn(&Values) -> bool,
    set: fn(&mut Values, bool),
) -> SettingItem {
    let field = SettingField::switch(
        move |cx| get(Settings::get(cx)),
        move |is_on, cx| Settings::update(cx, |values| set(values, is_on)),
    );
    SettingItem::new(title, field)
        .id(title)
        .description(explanation)
}

/// Returns a setting with a few values.
fn select_value<T: Copy + PartialEq + 'static, const N: usize>(
    id: &'static str,
    title: &'static str,
    explanation: &'static str,
    options: [(T, &'static str); N],
    get: fn(&Values) -> T,
    set: fn(&mut Values, T),
) -> SettingItem {
    let field = SettingField::render(move |_, _, cx| {
        let selected = get(Settings::get(cx));
        choice(
            id,
            title,
            options.map(|(_, label)| label),
            options.iter().position(|(value, _)| *value == selected),
            false,
            move |index, _, cx| Settings::update(cx, |values| set(values, options[index].0)),
        )
    });
    SettingItem::new(title, field)
        .id(title)
        .description(explanation)
}

/// Selects one folder for all archives.
fn select_folder(cx: &mut App) {
    let folder = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Select".into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(folders))) = folder.await else {
            return;
        };
        if let Some(folder) = folders.into_iter().next() {
            cx.update(|cx| {
                Settings::update(cx, |values| {
                    values.destination = Destination::Folder;
                    values.folder = Some(folder);
                });
            });
        }
    })
    .detach();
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
        .text_size(BODY)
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
