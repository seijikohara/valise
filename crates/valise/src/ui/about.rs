//! The information about the app.

use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};

use gpui_kit::{
    App, Image, ImageFormat, ParentElement as _, Styled as _, Window,
    component::{
        Sizable as _, StyledExt as _, WindowExt as _, button::Button, dialog::DialogEntrance,
        h_flex, v_flex,
    },
    div, img, px, text,
};

use super::{dialogs::dialog_width, elements::caption};
use crate::{actions::WEBSITE, theme::TITLE};

/// The version of the app. `script/bundle` passes the version of a published
/// build to the compiler.
const VERSION: &str = match option_env!("VALISE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
/// Identifies the build. `script/bundle` passes the value to the compiler.
const BUILD: Option<&str> = option_env!("VALISE_BUILD");
/// The file that `script/bundle` adds to the app, relative to the executable.
const THIRD_PARTY_LICENSES: &str = "../Resources/ThirdPartyLicenses.txt";

const WIDTH: f32 = 360.;
const ICON_SIZE: f32 = 80.;

static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    let image = include_bytes!("../../../../docs/images/icon.png");
    Arc::new(Image::from_bytes(ImageFormat::Png, image.to_vec()))
});

/// Shows the version of the app, its website, and the licenses.
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let licenses = third_party_licenses();
    window.open_dialog(cx, move |dialog, window, cx| {
        let licenses = licenses.clone();
        let link = |id, label, url: String| {
            Button::new(id)
                .outline()
                .small()
                .label(label)
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        dialog
            .w(dialog_width(WIDTH, window))
            .entrance(DialogEntrance::FadeSlide)
            .child(
                v_flex()
                    .items_center()
                    .gap_4()
                    .child(img(ICON.clone()).size(px(ICON_SIZE)))
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(TITLE)
                                    .font_semibold()
                                    .child(text!("Valise")),
                            )
                            .child(caption(version(), cx))
                            .child(caption("Free software under the MIT License", cx)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(link("website", "Website", WEBSITE.to_owned()))
                            .child(link(
                                "license",
                                "License",
                                format!("{WEBSITE}/blob/main/LICENSE"),
                            ))
                            .children(licenses.map(|file| {
                                Button::new("third-party-licenses")
                                    .outline()
                                    .small()
                                    .label("Libraries")
                                    .on_click(move |_, _, cx| cx.open_with_system(&file))
                            })),
                    ),
            )
    });
}

fn version() -> String {
    match BUILD {
        Some(build) => format!("Version {VERSION} ({build})"),
        None => format!("Version {VERSION}"),
    }
}

/// Returns the file with the licenses of the libraries. An executable outside a
/// bundle has no such file.
fn third_party_licenses() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let file = executable.parent()?.join(THIRD_PARTY_LICENSES);
    file.is_file().then_some(file)
}
