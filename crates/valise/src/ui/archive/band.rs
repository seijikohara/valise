//! The band above the list. It shows how the items fill the archive.

use std::sync::Arc;

use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{ActiveTheme as _, StyledExt as _, h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};

use super::{ArchiveView, Loaded};
use crate::{
    format,
    model::{Content, band::Segment},
    theme::{CAPTION, content_color, content_text, scaled, text_scale},
    ui::elements::caption,
};

const HEIGHT: f32 = 32.;
/// The space on both sides of the band.
const MARGIN: f32 = 16.;
/// The space between two segments.
const GAP: f32 = 2.;
/// The narrowest segment that shows a name.
const LABEL_WIDTH: f32 = 56.;

impl ArchiveView {
    /// Draws one segment for each large item.
    ///
    /// The charts of the components have no click on a bar, and a `Progress` has only one
    /// value. The band selects the items of a segment.
    pub(super) fn render_band(
        &self,
        content: &Arc<Loaded>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let band = content.band.as_ref()?;
        let width = f32::from(window.viewport_size().width) - 2. * MARGIN;
        // Larger text needs wider segments for the names.
        let segments = band.segments(width / text_scale(cx));
        let last = segments.len().saturating_sub(1);
        let segments: Vec<_> = segments
            .into_iter()
            .enumerate()
            .map(|(index, segment)| {
                let gap = if index == last { 0. } else { GAP };
                self.render_segment(index, segment, gap, content, cx)
            })
            .collect();
        let shares: Vec<_> = band
            .shares()
            .map(|(content, share)| legend(content, share, cx))
            .collect();
        Some(
            v_flex()
                .flex_none()
                .gap_2()
                .px(px(MARGIN))
                .pt_3()
                .pb_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .child(
                    h_flex()
                        .id("band")
                        .role(Role::Group)
                        .aria_label("The items by size")
                        .h(scaled(HEIGHT))
                        .w_full()
                        .children(segments),
                )
                .child(h_flex().w_full().flex_wrap().gap_x_4().children(shares)),
        )
    }

    fn render_segment(
        &self,
        index: usize,
        segment: Segment,
        gap: f32,
        content: &Arc<Loaded>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let Segment {
            ids,
            content: kind,
            size,
            width,
        } = segment;
        let selection = &self.list.selection;
        let is_selected = !ids.is_empty() && ids.iter().all(|id| selection.contains(id));
        let size = format::size(size);
        let (name, description, tooltip) = match &*ids {
            [id] => {
                let name = format::visible(&content.listing.entry(*id).name);
                let tooltip = format!("{name}, {size}");
                (name, size, tooltip)
            }
            ids => {
                let count = format::digits(ids.len());
                let description = format!("{count} small items, {size}");
                (format!("{count} more"), description.clone(), description)
            }
        };
        let color = content_color(kind, cx);
        let theme = cx.theme();
        div()
            .id(("segment", index))
            .test_support()
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_description(description)
            .flex_none()
            .w(scaled(width))
            .h_full()
            .pr(px(gap))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .px_2()
                    .overflow_hidden()
                    .rounded(theme.radius_tokens().sm)
                    .bg(color)
                    .hover(|this| this.bg(color.opacity(0.85)))
                    .when(is_selected, |this| {
                        this.border_2().border_color(theme.foreground).px(px(6.))
                    })
                    .text_size(CAPTION)
                    .font_medium()
                    .text_color(content_text(kind, cx))
                    .when(width >= LABEL_WIDTH, |this| {
                        this.child(div().min_w_0().truncate().child(name))
                    }),
            )
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.reveal(&ids, window, cx)))
    }
}

/// Explains a color of the band.
fn legend(content: Content, share: f64, cx: &App) -> impl IntoElement + use<> {
    h_flex()
        .id(content.label())
        .flex_none()
        .gap_1p5()
        .child(
            div()
                .size_2()
                .rounded(cx.theme().radius_tokens().sm)
                .bg(content_color(content, cx)),
        )
        .child(caption(
            format!("{} {}", content.label(), format::percent(share)),
            cx,
        ))
}
