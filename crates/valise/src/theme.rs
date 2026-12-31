//! The colors and the text sizes.
//!
//! The file `theme.json` contains the colors of the components. This module adds
//! the colors of the band.

use std::rc::Rc;

use gpui_kit::{
    App, Global, Hsla, Pixels, Rems, WindowAppearance,
    component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeSet},
    px, rems, rgb,
};

use crate::model::Content;

/// The number of pixels in a [`Rems`] at the original text size.
const BASE_SIZE: f32 = 16.;
/// The text size of titles.
pub const TITLE: Rems = rems(1.0625);
/// The text size of lists and controls.
pub const BODY: Rems = rems(0.8125);
/// The text size of secondary information.
pub const CAPTION: Rems = rems(0.71875);

/// The height of the title bar. Its controls need more space than a title.
pub const TITLE_BAR_HEIGHT: Pixels = px(48.);

/// Returns a size that grows with the text. `pixels` applies to the original text size.
pub fn scaled(pixels: f32) -> Rems {
    rems(pixels / BASE_SIZE)
}

/// Returns the text size compared with the original one.
pub fn text_scale(cx: &App) -> f32 {
    f32::from(cx.theme().font_size) / BASE_SIZE
}

const THEMES: &str = include_str!("../assets/theme.json");

/// The colors of the content types: ink, brass, brick, moss, and stone. Every pair
/// has a different lightness, so the segments are distinct without the hue.
const LIGHT_CONTENT: [u32; Content::ALL.len()] = [0x20425B, 0xC18B2D, 0x863D2A, 0x617E4D, 0x6A625C];
const DARK_CONTENT: [u32; Content::ALL.len()] = [0x5E97BA, 0xEBD29C, 0xC35E40, 0xABC397, 0xADA49D];
/// The text colors on the segments.
const DARK_TEXT: u32 = 0x120C08;
const LIGHT_TEXT: u32 = 0xFFFFFF;

/// The themes of the light and the dark appearance.
struct Themes {
    light: Rc<ThemeConfig>,
    dark: Rc<ThemeConfig>,
}

impl Global for Themes {}

/// Installs the colors, and follows the appearance of macOS.
///
/// Call the function once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let (light, dark) = load();
    cx.set_global(Themes {
        light: Rc::new(light),
        dark: Rc::new(dark),
    });
    apply(cx.window_appearance(), cx);
}

/// Changes the colors to an appearance.
pub fn apply(appearance: WindowAppearance, cx: &mut App) {
    let themes = cx.global::<Themes>();
    let (light, dark) = (themes.light.clone(), themes.dark.clone());
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
    Theme::change(appearance, None, cx);
}

fn load() -> (ThemeConfig, ThemeConfig) {
    let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded themes are valid");
    let find = |mode| {
        set.themes
            .iter()
            .find(|theme| theme.mode == mode)
            .expect("the file contains both themes")
            .clone()
    };
    (find(ThemeMode::Light), find(ThemeMode::Dark))
}

/// Returns the color of a type of content in the band.
pub fn content_color(content: Content, cx: &App) -> Hsla {
    let colors = if cx.theme().is_dark() {
        DARK_CONTENT
    } else {
        LIGHT_CONTENT
    };
    rgb(colors[content as usize]).into()
}

/// Returns the color of a text on [`content_color`].
pub fn content_text(content: Content, cx: &App) -> Hsla {
    let is_light = !cx.theme().is_dark() && content != Content::Documents;
    rgb(if is_light { LIGHT_TEXT } else { DARK_TEXT }).into()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Rgba, TestAppContext};

    use super::*;

    /// The contrast that WCAG 2.2 requires for text.
    const TEXT: f32 = 4.5;
    /// The contrast that WCAG 2.2 requires for graphical objects.
    const GRAPHICS: f32 = 3.;
    /// The contrast that separates two segments without their hue.
    const NEIGHBORS: f32 = 1.2;

    fn luminance(color: Hsla) -> f32 {
        let Rgba { r, g, b, .. } = color.into();
        let linear = |value: f32| {
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.212_6 * linear(r) + 0.715_2 * linear(g) + 0.072_2 * linear(b)
    }

    fn contrast(first: Hsla, second: Hsla) -> f32 {
        let (first, second) = (luminance(first), luminance(second));
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }

    #[gpui_kit::test]
    fn every_color_is_readable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
                apply(appearance, cx);
                let theme = cx.theme();
                let surfaces = [
                    theme.background,
                    theme.sidebar,
                    theme.list_hover,
                    // A person sees the mixture of a translucent color and its surface.
                    theme.background.blend(theme.list_active),
                ];
                let texts = [
                    theme.foreground,
                    theme.muted_foreground,
                    theme.link,
                    theme.red,
                    theme.green,
                    theme.yellow,
                ];
                for surface in surfaces {
                    for text in texts {
                        let contrast = contrast(text, surface);
                        assert!(
                            contrast >= TEXT,
                            "{appearance:?}: {text} on {surface} has {contrast:.2}"
                        );
                    }
                }
                assert!(contrast(theme.primary_foreground, theme.primary) >= TEXT);
                assert!(contrast(theme.danger_foreground, theme.danger) >= TEXT);
            }
        });
    }

    #[gpui_kit::test]
    fn the_segments_of_the_band_are_distinct(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
                apply(appearance, cx);
                for (index, content) in Content::ALL.into_iter().enumerate() {
                    let color = content_color(content, cx);
                    assert!(contrast(color, content_text(content, cx)) >= TEXT);
                    assert!(contrast(color, cx.theme().background) >= GRAPHICS);
                    for other in &Content::ALL[index + 1..] {
                        let contrast = contrast(color, content_color(*other, cx));
                        assert!(
                            contrast >= NEIGHBORS,
                            "{appearance:?}: {content:?} and {other:?} have {contrast:.2}"
                        );
                    }
                }
            }
        });
    }
}
