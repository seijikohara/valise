//! The window without an archive.

use std::{collections::HashSet, path::PathBuf};

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ExternalPaths, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, Role, Size, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative, size,
};

use super::{
    chrome,
    elements::{caption, icon_button, quiet_icon},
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
    _subscriptions: [Subscription; 3],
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
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .px_6()
                    .child(render_case(cx))
                    .child(
                        div()
                            .max_w(scaled(TEXT_WIDTH))
                            .text_size(BODY)
                            .line_height(relative(1.5))
                            .text_center()
                            .child("Drop an archive to see its content, or drop files to compress them"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("open")
                                    .primary()
                                    .label("Open…")
                                    .tooltip_with_action(
                                        "Open an archive",
                                        &OpenArchive,
                                        Some(WINDOW_CONTEXT),
                                    )
                                    .on_click(dispatch(OpenArchive)),
                            )
                            .child(
                                Button::new("compress")
                                    .outline()
                                    .label("Compress…")
                                    .tooltip_with_action(
                                        "Create an archive",
                                        &CompressFiles,
                                        Some(WINDOW_CONTEXT),
                                    )
                                    .on_click(dispatch(CompressFiles)),
                            ),
                    ),
            )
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
            .child(chrome::drop_target("Open the archive, or compress the files", cx))
    }
}

/// Draws a case that is full of colored blocks, in the way of the band.
fn render_case(cx: &App) -> impl IntoElement + use<> {
    let line = cx.theme().muted_foreground;
    v_flex()
        .items_center()
        .child(
            div()
                .w(px(56.))
                .h(px(12.))
                .rounded_t(px(6.))
                .border_2()
                .border_b_0()
                .border_color(line),
        )
        .child(
            h_flex()
                .p(px(6.))
                .gap(px(2.))
                .rounded(px(10.))
                .border_2()
                .border_color(line)
                .children(SEGMENTS.map(|(content, width)| {
                    div()
                        .w(px(width))
                        .h(px(36.))
                        .rounded(px(4.))
                        .bg(content_color(content, cx))
                })),
        )
}

fn recent_archive(index: usize, path: PathBuf, cx: &App) -> AnyElement {
    let name = format::name(&path);
    let theme = cx.theme();
    h_flex()
        .id(("recent", index))
        .group("recent")
        .role(Role::ListItem)
        .aria_label(format!("Open {name}"))
        .h_7()
        .px_2()
        .gap_2()
        .rounded(theme.radius)
        .text_size(BODY)
        .hover(|this| this.bg(theme.sidebar_accent))
        .child(quiet_icon(IconName::FileArchive, cx))
        .child(div().flex_none().max_w_64().truncate().child(name))
        .child(
            caption(format::location(&path), cx)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(
            div()
                .invisible()
                .group_hover("recent", |this| this.visible())
                .child(
                    icon_button(("forget", index), IconName::X, "Remove from the list")
                        .xsmall()
                        .icon(Icon::new(IconName::X))
                        .on_click({
                            let path = path.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                Settings::update(cx, |values| values.forget(&path));
                            }
                        }),
                ),
        )
        .on_click(move |_, _, cx| windows::open(path.clone(), cx))
        .into_any_element()
}
