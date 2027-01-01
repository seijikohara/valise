//! The window without an archive.

use std::{collections::HashSet, path::PathBuf};

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ExternalPaths, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, Role, Size, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyContent, EmptyHeader, EmptyMedia},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, size,
};

use super::{
    chrome,
    elements::{
        Described as _, button_caption, caption, empty_description, icon_button, quiet_icon,
    },
};
use crate::{
    actions::{CompressFiles, OpenArchive, WINDOW_CONTEXT, dispatch},
    assets::IconName,
    format,
    model::Content,
    settings::Settings,
    theme::{BODY, content_color, scaled},
    windows,
};

pub const WINDOW_SIZE: Size<Pixels> = size(px(560.), px(420.));

/// Returns the size of the window. `scale` is the result of [`crate::theme::text_scale`].
pub fn window_size(scale: f32) -> Size<Pixels> {
    WINDOW_SIZE.map(|side| side * scale)
}

/// The width breaks the text between its two parts.
const TEXT_WIDTH: f32 = 250.;
/// The number of visible archives.
const LIST_LENGTH: usize = 4;
/// The widths of the segments in the drawing. The drawing shows a full case.
const SEGMENTS: [(Content, f32); 5] = [
    (Content::Media, 84.),
    (Content::Documents, 44.),
    (Content::Programs, 28.),
    (Content::Data, 20.),
    (Content::Other, 12.),
];

/// The content of the first window.
pub struct StartView {
    focus: FocusHandle,
    /// The archives that do not exist any more.
    missing: HashSet<PathBuf>,
    _subscriptions: [Subscription; 4],
}

impl StartView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // An archive can be on a slow volume, so the list appears first.
        let recent = Settings::get(cx).recent.clone();
        let missing = cx.background_spawn(async move {
            recent
                .into_iter()
                .filter(|path| !path.exists())
                .collect::<HashSet<PathBuf>>()
        });
        cx.spawn(async move |this, cx| {
            let missing = missing.await;
            let _ = this.update(cx, |this, cx| {
                this.missing = missing;
                cx.notify();
            });
        })
        .detach();
        Self {
            focus,
            missing: HashSet::new(),
            _subscriptions: [
                windows::follow_appearance(window, cx),
                cx.observe_global::<Settings>(|_, cx| cx.notify()),
                windows::follow_text_size(window, cx, |_, scale| window_size(scale)),
                chrome::keep_focus(window, cx, |this| &this.focus),
            ],
        }
    }

    fn render_recent(&self, cx: &App) -> Vec<AnyElement> {
        Settings::get(cx)
            .recent
            .iter()
            .filter(|path| !self.missing.contains(*path))
            .take(LIST_LENGTH)
            .enumerate()
            .map(|(index, path)| recent_archive(index, path.clone(), cx))
            .collect()
    }
}

impl Render for StartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.render_recent(cx);
        chrome::frame(&self.focus, cx)
            .on_drop(|paths: &ExternalPaths, _, cx| windows::receive(paths.paths(), cx))
            .child(chrome::title_bar(cx).child(div()))
            .child(render_invitation(cx))
            .when(!rows.is_empty(), |this| {
                this.child(
                    v_flex()
                        .flex_none()
                        .px_3()
                        .pt_3()
                        .pb_3()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().sidebar)
                        .child(caption("Recent", cx).font_semibold().px_2().pb_1())
                        .child(v_flex().id("recent").role(Role::List).children(rows)),
                )
            })
            .child(chrome::drop_target(
                "Open the archive, or compress the files",
                cx,
            ))
    }
}

/// Explains the two uses of the app.
fn render_invitation(cx: &App) -> Empty {
    let text = "Drop an archive to see its content, or drop files to compress them";
    let open = Button::new("open")
        .primary()
        .label("Open…")
        .tooltip_with_action("Open an archive", &OpenArchive, Some(WINDOW_CONTEXT))
        .on_click(dispatch(OpenArchive));
    let compress = Button::new("compress")
        .outline()
        .label("Compress…")
        .tooltip_with_action("Create an archive", &CompressFiles, Some(WINDOW_CONTEXT))
        .on_click(dispatch(CompressFiles));
    Empty::new()
        .min_h_0()
        .py_0()
        .header(
            EmptyHeader::new()
                .max_w(scaled(TEXT_WIDTH))
                .media(EmptyMedia::new().child(render_case(cx)))
                .description(empty_description(text)),
        )
        .content(EmptyContent::new().child(h_flex().gap_2().child(open).child(compress)))
}

/// Draws a case that is full of colored blocks, in the way of the band.
fn render_case(cx: &App) -> impl IntoElement + use<> {
    let line = cx.theme().muted_foreground;
    let radius = cx.theme().radius_tokens();
    v_flex()
        .items_center()
        .child(
            div()
                .w(px(56.))
                .h(px(12.))
                .rounded_t(radius.md)
                .border_2()
                .border_b_0()
                .border_color(line),
        )
        .child(
            h_flex()
                .p(px(6.))
                .gap(px(2.))
                .rounded(radius.lg)
                .border_2()
                .border_color(line)
                .children(SEGMENTS.map(|(content, width)| {
                    div()
                        .w(px(width))
                        .h(px(36.))
                        .rounded(radius.sm)
                        .bg(content_color(content, cx))
                })),
        )
}

/// Shows an archive in the list. The row has two buttons, so the component `List` with one
/// action for each row does not fit.
fn recent_archive(index: usize, path: PathBuf, cx: &App) -> AnyElement {
    let name = format::name(&path);
    let location = format::location(&path);
    let forget = icon_button(
        ("forget", index),
        IconName::X,
        format!("Remove “{name}” from the list"),
    )
    .on_click({
        let path = path.clone();
        move |_, _, cx| Settings::update(cx, |values| values.forget(&path))
    });
    let content = h_flex()
        .size_full()
        .gap_2()
        .text_size(BODY)
        .child(quiet_icon(IconName::FileArchive, cx))
        .child(div().flex_none().max_w_64().truncate().child(name.clone()))
        .child(
            button_caption(location.clone(), cx)
                .flex_1()
                .min_w_0()
                .truncate(),
        );
    let open = Button::new(("recent", index))
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .accessibility_label(format!("Open {name}"))
        .accessibility_description(location)
        .child(content)
        .on_click(move |_, _, cx| windows::open(path.clone(), cx));
    h_flex()
        .id(("recent-row", index))
        .role(Role::ListItem)
        .aria_label(name)
        .h_7()
        .gap_1()
        .child(open)
        .child(forget)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::{
        settings::Values,
        testing::{TestWindow, archive_file, folder},
    };

    #[gpui_kit::test]
    fn the_keys_open_and_remove_a_recent_archive(cx: &mut TestAppContext) {
        let folder = folder();
        let recent =
            ["a.zip", "b.zip"].map(|name| archive_file(folder.path(), name, &[("x", b"x")]));
        let values = Values {
            recent: recent.to_vec(),
            ..Values::default()
        };
        let mut window = TestWindow::open(values, cx, StartView::new);
        assert_eq!(window.accessible_names("ListItem"), ["a.zip", "b.zip"]);
        window.tab_to("Open a.zip");
        window.press("enter");
        assert_eq!(window.cx.update(|_, cx| cx.windows().len()), 2);
        window.tab_to("Remove “a.zip” from the list");
        // The next row gets the focus.
        for rest in [1, 0] {
            window.press("enter");
            let recent = window.read(|_, cx| Settings::get(cx).recent.clone());
            assert_eq!(recent.len(), rest);
        }
        // No row has the focus any more, but the keys of the window still work.
        window.press("cmd-,");
        assert!(window.has_dialog());
    }
}
