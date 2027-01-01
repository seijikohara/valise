//! A drag of items to the Finder.
//!
//! The app promises the files, and extracts them after the drop. The Finder tells
//! the path of each one.

use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use futures_channel::mpsc;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Point, Render, SharedString, Styled as _, Window,
    component::{ActiveTheme as _, Icon, Sizable as _, h_flex},
    div, px, text,
};
use valise_core::{EntryId, Error, ExtractOptions, Extraction, Progress};
use valise_macos::PromisedFile;

use super::{ArchiveView, Loaded};
use crate::{
    assets::IconName,
    desktop::{self, OnEnd},
    format,
    model::extraction::extract_to,
    settings::Settings,
    theme::BODY,
    ui::{extraction, progress::progress_bar},
    work::Work,
};

/// The distance between the pointer and the label in pixels.
const LABEL_DISTANCE: f32 = 10.;

/// The value of a drag inside the window. The selection contains the items.
pub(super) struct DraggedItems;

/// The label below the pointer inside the window.
pub(super) struct Label {
    text: SharedString,
    /// The position of the pointer in the row. The library draws the label at the start
    /// of the row.
    pointer: Point<Pixels>,
}

/// The files that the Finder waits for.
#[derive(Default)]
pub(super) struct Drops {
    waiting: VecDeque<Drop>,
    current: Option<(Work, Progress)>,
}

/// A file that the user dropped.
struct Drop {
    /// The list at the start of the drag. The identifier belongs to it.
    content: Arc<Loaded>,
    id: EntryId,
    target: PathBuf,
    on_end: OnEnd,
}

/// The label follows the pointer. The library has no component for a dragged item.
impl Render for Label {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let label = h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(BODY)
            .shadow_md()
            .child(Icon::new(IconName::File).small())
            .child(div().max_w_64().truncate().child(text!(self.text.clone())));
        div()
            .pl(self.pointer.x + px(LABEL_DISTANCE))
            .pt(self.pointer.y + px(LABEL_DISTANCE))
            .child(label)
    }
}

impl ArchiveView {
    /// Selects the item below the pointer unless it is selected, and returns the label
    /// for the selected items.
    pub(super) fn start_drag(
        &mut self,
        id: EntryId,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Entity<Label> {
        self.list.selection.select_for_menu(id);
        cx.notify();
        let text = match (&self.selected_tops()[..], self.listing()) {
            ([id], Some(listing)) => format::visible(&listing.entry(*id).name),
            (ids, _) => format::count(ids.len(), "item"),
        };
        cx.new(|_| Label {
            text: text.into(),
            pointer,
        })
    }

    /// Hands the selected items to macOS after the pointer left the window.
    pub(super) fn drag_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Finder must not get other names than the ones that the user selected.
        if self.decoding.is_some() {
            return;
        }
        let mut ids = self.selected_tops();
        let Some(content) = self.content().cloned() else {
            return;
        };
        let listing = &content.listing;
        ids.retain(|id| listing.entry(*id).refusal.is_none());
        if self.password.is_none() && ids.iter().any(|id| is_encrypted(&content, *id)) {
            // The Finder does not wait for a password. The user drags the items again.
            self.ask_password(false, |_, _, _| {}, window, cx);
            return;
        }
        let files = ids
            .iter()
            .map(|id| {
                let entry = listing.entry(*id);
                PromisedFile {
                    name: entry.name.clone(),
                    is_folder: entry.kind == valise_core::EntryKind::Folder,
                }
            })
            .collect();
        let (sender, mut drops) = mpsc::unbounded();
        let write = move |position: usize, target, on_end| {
            // Without the window, the answer is that the user canceled the drop.
            let _ = sender.unbounded_send((position, target, on_end));
        };
        if !desktop::get(cx).drag_files(window, files, Box::new(write)) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            // The end of the drag drops the sender.
            while let Ok((position, target, on_end)) = drops.recv().await {
                let received = this.update_in(cx, |this, window, cx| {
                    this.drops.waiting.push_back(Drop {
                        content: content.clone(),
                        id: ids[position],
                        target,
                        on_end,
                    });
                    this.write_next_drop(window, cx);
                });
                if received.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn write_next_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drops.current.is_some() {
            return;
        }
        let Some(Drop {
            content,
            id,
            target,
            on_end,
        }) = self.drops.waiting.pop_front()
        else {
            return;
        };
        let archive = content.listing.archive().clone();
        let options = ExtractOptions {
            password: self.password.clone(),
            includes_mac_metadata: Settings::get(cx).shows_mac_metadata,
            // An access control list could prevent the change to the name of the Finder.
            mac_metadata: Some(desktop::MAC_METADATA),
            recovery_folder: desktop::get(cx).recovery_folder(),
            ..ExtractOptions::default()
        };
        let work = Work::start(
            window,
            cx,
            move |control| extract_to(&archive, id, &target, &options, control),
            |this: &mut Self, progress, cx| {
                if let Some((_, current)) = &mut this.drops.current {
                    *current = progress;
                    cx.notify();
                }
            },
            move |this, result, window, cx| {
                this.drops.current = None;
                finish_drop(result, on_end, window, cx);
                this.write_next_drop(window, cx);
                cx.notify();
            },
        );
        self.drops.current = Some((work, Progress::default()));
        cx.notify();
    }

    /// Returns whether the Finder waits for files of the archive.
    pub(super) fn is_dropping(&self) -> bool {
        self.drops.current.is_some()
    }

    pub(super) fn render_drops(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, progress) = self.drops.current.as_ref()?;
        let view = cx.entity();
        let bar = progress_bar("Extracting", progress, cx, move |_, cx| {
            view.update(cx, |this, _| {
                // The answer for each lost file is that the user canceled it.
                this.drops.waiting.clear();
                if let Some((work, _)) = &this.drops.current {
                    work.cancel();
                }
            });
        });
        Some(bar.into_any_element())
    }
}

/// Returns whether an item or its content needs a password.
fn is_encrypted(content: &Loaded, id: EntryId) -> bool {
    let mut rest = vec![id];
    while let Some(id) = rest.pop() {
        let entry = content.listing.entry(id);
        if entry.is_encrypted {
            return true;
        }
        rest.extend(&entry.children);
    }
    false
}

/// Answers the Finder, and tells the user about a problem.
fn finish_drop(
    result: Result<Extraction, Error>,
    on_end: OnEnd,
    window: &mut Window,
    cx: &mut App,
) {
    match result {
        Ok(extraction) => {
            on_end(Ok(()));
            if !extraction.refused.is_empty() {
                extraction::report_refused(&extraction, window, cx);
            }
        }
        Err(Error::Canceled) => drop(on_end),
        Err(error) => {
            let reason = format::visible(&error.to_string());
            on_end(Err(reason.clone()));
            extraction::report_failure(reason, window, cx);
        }
    }
}
