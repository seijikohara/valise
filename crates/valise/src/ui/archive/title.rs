//! The title bar with the name, the search field, and the main commands.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window,
    component::{
        Disableable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative, text,
};

use super::ArchiveView;
use crate::{
    actions::{Extract, ExtractTo, ToggleDetails, WINDOW_CONTEXT, dispatch},
    assets::IconName,
    format,
    model::Listing,
    settings::Settings,
    theme::{BODY, scaled},
    ui::{
        chrome,
        elements::{caption, icon_button, quiet_icon},
    },
};

const SEARCH_WIDTH: f32 = 150.;
/// Two lines of the largest text fit in the title bar.
const LINE_HEIGHT: f32 = 1.35;
/// A narrower window shows only the icons of the secondary commands.
const WIDE: f32 = 820.;

impl ArchiveView {
    pub(super) fn render_title_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_wide = window.viewport_size().width / window.rem_size() >= scaled(WIDE).0;
        let name = format::name(&self.path);
        let title = v_flex()
            .flex_1()
            .min_w_0()
            .line_height(relative(LINE_HEIGHT))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(BODY)
                    .font_semibold()
                    .child(text!(name)),
            )
            .children(
                self.listing()
                    .map(|listing| caption(summary(listing), cx).w_full().truncate()),
            );
        chrome::title_bar(cx).child(
            h_flex()
                .id("title-bar")
                .size_full()
                .min_w_0()
                .gap_2()
                .pr_3()
                .child(title)
                .children(
                    self.listing()
                        .is_some()
                        .then(|| self.render_commands(is_wide, window, cx))
                        .into_iter()
                        .flatten(),
                ),
        )
    }

    fn render_commands(
        &self,
        is_wide: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let is_busy = self.is_busy();
        let count = self.selected_tops().len();
        let label = match count {
            0 => "Extract".to_owned(),
            count => format!("Extract {}", format::count(count, "item")),
        };
        let search = Input::new(&self.search)
            .small()
            .cleanable(true)
            .aria_label("Search")
            .prefix(quiet_icon(IconName::Search, cx));
        let extract_to = Button::new("extract-to")
            .outline()
            .small()
            .map(|this| {
                if is_wide {
                    this.label("Extract to…")
                } else {
                    this.icon(IconName::FolderOutput)
                        .accessibility_label("Extract to…")
                }
            })
            .tooltip_with_action(
                "Select a folder for the items",
                &ExtractTo,
                Some(WINDOW_CONTEXT),
            )
            .disabled(is_busy)
            .on_click(dispatch(ExtractTo));
        let extract = Button::new("extract")
            .primary()
            .small()
            .label(label)
            .tooltip_with_action("Extract the items", &Extract, Some(WINDOW_CONTEXT))
            .disabled(is_busy)
            .on_click(dispatch(Extract));
        let label = if Settings::get(cx).hides_details {
            "Show the details"
        } else {
            "Hide the details"
        };
        let details = icon_button("toggle-details", IconName::PanelRight, label)
            .tooltip_with_action(label, &ToggleDetails, Some(WINDOW_CONTEXT))
            .on_click(dispatch(ToggleDetails));
        let commands = vec![
            div()
                .flex_none()
                .w(px(SEARCH_WIDTH))
                .child(search)
                .into_any_element(),
            extract_to.into_any_element(),
            extract.into_any_element(),
            details.into_any_element(),
        ];
        let encodings = self.render_encodings(is_wide, window, cx);
        encodings.into_iter().chain(commands).collect()
    }
}

/// Describes the archive, such as "ZIP, 48 files, 12.4 MB, 3.1 MB compressed".
fn summary(listing: &Listing) -> String {
    let archive = listing.archive();
    let mut parts = vec![archive.format().to_owned()];
    if archive.is_encrypted() {
        parts.push("encrypted".to_owned());
    }
    parts.push(format::count(listing.files(), "file"));
    parts.extend(listing.bytes().map(format::size));
    parts.push(format!("{} compressed", format::size(archive.file_size())));
    parts.join(", ")
}
