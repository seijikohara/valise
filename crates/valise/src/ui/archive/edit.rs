//! Changes of the content of the archive.
//!
//! The window collects the changes, and the command "Save Changes" writes all of them at
//! once. The archive on the disk stays the same until then.

mod bar;
mod left_out;
mod rename;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashSet, path::PathBuf};

use gpui_kit::{
    App, AsyncWindowContext, Context, ParentElement as _, PathPromptOptions, Styled as _,
    UniformListScrollHandle, Window,
    component::{
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::{DialogEntrance, DialogFooter},
        notification::{Notification, NotificationType},
        v_flex,
    },
};
use valise_core::{Archive, Changes, EditOptions, EntryId, Error, ExistingItem, Progress, Saved};

use self::left_out::{LeftOut, add_to_notice, current_exclusions};
use super::{ArchiveView, Kept, State};
use crate::{
    desktop, format,
    settings::Settings,
    ui::{
        dialogs::{Question, ask, ask_to_delete, dialog_width, fixed, ignore_held_keys, paragraph},
        extraction::{list, names},
    },
    work::{Unsaved, Work, mark_unsaved},
};

const WIDTH: f32 = 460.;
/// The start of the names of the files that keep the metadata of the Mac in an archive.
const METADATA_PREFIX: &str = "._";

/// The identity of the messages. A new message replaces the previous one.
struct EditNotice;

/// The changes that the user did not save.
#[derive(Default)]
pub(super) struct Edit {
    /// No value means that the archive has no unsaved change.
    pub(super) changes: Option<Changes>,
    /// The mark that makes the window ask before it closes.
    mark: Option<Unsaved>,
    /// Whether the user selects files.
    selects_files: bool,
    saving: Option<(Work, Progress)>,
    left_out: LeftOut,
    /// The position in the list of the new files.
    scroll: UniformListScrollHandle,
}

impl Edit {
    /// Returns the number of changes.
    pub(super) fn count(&self) -> usize {
        self.changes.as_ref().map_or(0, |changes| {
            changes.removed().count() + changes.renamed().count() + changes.additions().len()
        })
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Forgets the changes.
    fn clear(&mut self) {
        self.changes = None;
        self.mark = None;
        self.left_out = LeftOut::default();
    }
}

impl ArchiveView {
    /// Changes the content without an effect on the disk. Returns `None` if the user cannot
    /// change the archive now.
    fn change<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Changes) -> T,
    ) -> Option<T> {
        // Another encoding gives the items other identifiers.
        if self.edit.is_saving() || self.decoding.is_some() {
            return None;
        }
        let archive = self.archive()?.clone();
        let changes = self
            .edit
            .changes
            .take()
            .map_or_else(|| Changes::new(archive), Ok);
        let mut changes = match changes {
            Ok(changes) => changes,
            Err(error) => {
                notify("The archive accepts no changes", &error, window, cx);
                return None;
            }
        };
        let result = change(&mut changes);
        if changes.is_empty() {
            self.edit.clear();
        } else {
            let path = changes.archive().path().to_owned();
            self.edit.changes = Some(changes);
            let count = self.edit.count();
            if let Some(mark) = &self.edit.mark {
                mark.set_count(count);
            } else {
                self.edit.mark = Some(mark_unsaved(&path, count, window, cx));
            }
        }
        self.find_left_out(window, cx);
        cx.notify();
        Some(result)
    }

    /// Lets the user select files for the archive.
    pub(super) fn select_additions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The user reads the reason before the selection of the files.
        if self.edit.selects_files || self.change(window, cx, |_| ()).is_none() {
            return;
        }
        self.edit.selects_files = true;
        let files = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let files = files.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.edit.selects_files = false;
                if let Ok(Ok(Some(files))) = files {
                    this.add_paths(files, window, cx);
                }
            });
        })
        .detach();
    }

    /// Returns the folder for new files: the selected folder, or the folder of the selected
    /// file. `None` means the top.
    fn target_folder(&self) -> Option<EntryId> {
        let [id] = self.selected_tops()[..] else {
            return None;
        };
        let entry = self.listing()?.entry(id);
        if entry.kind == valise_core::EntryKind::Folder {
            Some(id)
        } else {
            entry.parent
        }
    }

    /// Adds files and folders. Names that exist in the folder are a question.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.target_folder();
        let result = self.change(window, cx, |changes| {
            let conflicts = changes.conflicts(&paths, folder);
            if conflicts.is_empty() {
                changes.add(&paths, folder, false);
            }
            (conflicts, changes.replaced_content(&paths, folder))
        });
        let Some((conflicts, content)) = result.filter(|(names, _)| !names.is_empty()) else {
            return;
        };
        let conflicts: Vec<PathBuf> = conflicts.into_iter().map(Into::into).collect();
        self.ask_about_names(&conflicts, content, paths, folder, window, cx);
    }

    /// Asks whether new files replace the items with the same names. `content` is the number
    /// of items inside the existing folders.
    fn ask_about_names(
        &self,
        conflicts: &[PathBuf],
        content: usize,
        paths: Vec<PathBuf>,
        folder: Option<EntryId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = match conflicts {
            [path] => format!("The archive contains “{}”", format::name(path)),
            paths => format!(
                "The archive contains {} with the same names",
                format::count(paths.len(), "item")
            ),
        };
        let text = replacement_text(conflicts.len(), content);
        let names = names(conflicts);
        let view = cx.entity();
        let generation = self.generation;
        let add = move |replaces, window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                // The folder belongs to the list at the time of the question.
                if this.generation == generation {
                    this.change(window, cx, |changes| changes.add(&paths, folder, replaces));
                }
            });
        };
        let (safe_choice, has_focus) = (cx.focus_handle(), Cell::new(false));
        window.open_dialog(cx, move |dialog, window, cx| {
            if !has_focus.replace(true) {
                // The key Return keeps all items.
                safe_choice.focus(window, cx);
            }
            let button = |id: &'static str, label: &'static str, replaces| {
                let add = add.clone();
                Button::new(id).label(label).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    add(replaces, window, cx);
                })
            };
            let add = add.clone();
            dialog
                .title(title.clone())
                .w(dialog_width(WIDTH, window))
                .overlay_closable(false)
                .entrance(DialogEntrance::FadeSlide)
                .child(
                    v_flex()
                        .gap_2()
                        .child(paragraph(text.clone()))
                        .children((names.len() > 1).then(|| list(&names))),
                )
                .on_ok(move |_, window, cx| {
                    add(false, window, cx);
                    true
                })
                .footer(
                    DialogFooter::new()
                        .child(fixed(
                            Button::new("cancel")
                                .outline()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ))
                        .child(fixed(button("replace", "Replace", true).outline().danger()))
                        .child(fixed(
                            ignore_held_keys(button("keep-both", "Keep both", false))
                                .primary()
                                .track_focus(&safe_choice),
                        )),
                )
        });
    }

    /// Removes the selected items.
    pub(super) fn remove_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selected_tops();
        self.change(window, cx, |changes| {
            for id in ids {
                changes.remove(id);
            }
        });
    }

    /// Takes back the changes of the selected items.
    pub(super) fn revert_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selected();
        let result = self.change(window, cx, |changes| {
            let mut result = Ok(());
            for id in ids {
                let name = changes.archive().entry(id).name.clone();
                let restored = changes.restore(id).and_then(|()| {
                    // The old name of an archive can break the rules for new names.
                    changes
                        .new_name(id)
                        .map(|_| ())
                        .map_or(Ok(()), |()| changes.rename(id, &name))
                });
                result = result.and(restored);
            }
            result
        });
        if let Some(Err(error)) = result {
            notify("Valise did not take back all changes", &error, window, cx);
        }
    }

    /// Asks whether Valise forgets the changes. `then` runs after the confirmation.
    pub(super) fn ask_to_discard(
        &mut self,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.edit.count();
        if count == 0 || self.edit.is_saving() {
            return;
        }
        let question = Question {
            title: format!("Discard {}?", format::count(count, "change")).into(),
            text: "The archive stays the same. You cannot undo the command.".into(),
            button: "Discard".into(),
        };
        let view = cx.entity();
        let confirm = move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.edit.clear();
                then(this, window, cx);
                cx.notify();
            });
        };
        ask(question, window, cx, confirm, |_, _| {});
    }

    /// Returns whether another operation reads the archive.
    fn can_save(&self) -> bool {
        self.edit.changes.is_some() && !self.is_busy() && !self.is_dropping()
    }

    /// Saves the changes. The loss of items that the list does not show is a question.
    pub(super) fn ask_to_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changes = self.edit.changes.as_ref().filter(|_| self.can_save());
        let dropped = changes.map_or(0, Changes::dropped_items);
        if dropped == 0 {
            self.save(Vec::new(), window, cx);
            return;
        }
        let view = cx.entity();
        let confirm = move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| this.save(Vec::new(), window, cx));
        };
        ask(dropped_question(dropped), window, cx, confirm, |_, _| {});
    }

    /// Writes the archive with all changes. `may_delete` contains the files that the user
    /// lets Valise delete.
    pub(super) fn save(
        &mut self,
        may_delete: Vec<ExistingItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(changes) = self.edit.changes.clone().filter(|_| self.can_save()) else {
            return;
        };
        if changes.archive().is_encrypted() && self.password.is_none() {
            self.ask_password_to_save(false, may_delete, window, cx);
            return;
        }
        let settings = Settings::get(cx);
        let desktop = desktop::get(cx);
        let options = EditOptions {
            password: self.password.clone(),
            level: settings.level,
            exclusions: current_exclusions(cx),
            // New files are like the files of the archive.
            mac_metadata: has_metadata(changes.archive()).then_some(desktop::MAC_METADATA),
            access_lists: Some(desktop::ACCESS_LISTS),
            trash: Some(desktop.trash()),
            may_delete: may_delete.clone(),
            recovery_folder: desktop.recovery_folder(),
        };
        let work = Work::start(
            window,
            cx,
            move |control| changes.save(&options, control),
            |this: &mut Self, progress, cx| {
                if let Some((_, current)) = &mut this.edit.saving {
                    *current = progress;
                    cx.notify();
                }
            },
            move |this, result, window, cx| {
                this.edit.saving = None;
                this.end_saving(result, may_delete, window, cx);
                cx.notify();
            },
        );
        self.edit.saving = Some((work, Progress::default()));
        cx.notify();
    }

    fn end_saving(
        &mut self,
        result: Result<Saved, Error>,
        may_delete: Vec<ExistingItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Saved { left_out }) => {
                let count = self.edit.count();
                self.show_saved(window, cx);
                let notice = Notification::new()
                    .id::<EditNotice>()
                    .with_type(NotificationType::Success)
                    .title(format!("Saved {}", format::count(count, "change")));
                window.push_notification(add_to_notice(notice, left_out), cx);
            }
            Err(Error::Canceled) => {}
            Err(Error::PasswordRequired | Error::WrongPassword) => {
                let is_wrong = self.password.take().is_some();
                self.ask_password_to_save(is_wrong, may_delete, window, cx);
            }
            Err(Error::NotReplaced { items, reason }) => {
                let view = cx.entity();
                let files = items.clone();
                let confirm = move |window: &mut Window, cx: &mut App| {
                    view.update(cx, |this, cx| this.save(files.clone(), window, cx));
                };
                let reason = format::visible(&reason);
                ask_to_delete(&items, &reason, window, cx, confirm, |_, _| {});
            }
            Err(error) => notify("The changes are not saved", &error, window, cx),
        }
    }

    fn ask_password_to_save(
        &mut self,
        is_wrong: bool,
        may_delete: Vec<ExistingItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_password(
            is_wrong,
            move |this, window, cx| this.save(may_delete.clone(), window, cx),
            window,
            cx,
        );
    }

    /// Reads the saved archive. The open folders and the selection keep their new names.
    fn show_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(changes) = self.edit.changes.take() else {
            return;
        };
        self.edit.clear();
        // The unchanged names keep their encoding, but fewer names can lead to another guess.
        self.encoding = changes.archive().encoding().or(self.encoding);
        let paths = |ids: Vec<EntryId>| -> HashSet<String> {
            let ids = ids.into_iter().filter(|id| !changes.is_removed(*id));
            ids.map(|id| changes.path(id)).collect()
        };
        let kept = Kept {
            open: paths(self.list.open.iter().copied().collect()),
            selected: paths(self.selected()),
            has_focus: self.list.focus.is_focused(window),
        };
        let work = self.start_reading(self.password.clone(), Some(kept), window, cx);
        self.state = State::Reading {
            fraction: None,
            _work: work,
        };
    }
}

/// Describes the choices for existing names, and what a replacement removes. `content` is the
/// number of items inside the existing folders.
fn replacement_text(count: usize, content: usize) -> String {
    let choices = match count {
        1 => "Valise can add a number to the new item, or replace the existing one.",
        _ => "Valise can add a number to the new items, or replace the existing ones.",
    };
    let effect = match content {
        0 => String::new(),
        content => format!(
            " A replaced folder leaves the archive with everything in it ({}), including files \
             that the new folder does not contain.",
            format::count(content, "item")
        ),
    };
    format!("{choices}{effect} The archive stays the same until you save the changes.")
}

/// Asks about earlier items with the path of a later one.
fn dropped_question(count: usize) -> Question {
    let items = format::count(count, "hidden item");
    let (text, button) = match count {
        1 => (
            "The archive contains an earlier item with the same path as a later item. The list \
             shows only the later item, and the saved archive contains only the later item."
                .to_owned(),
            "Save without it",
        ),
        count => (
            format!(
                "The archive contains {} with the same paths as later items. The list shows only \
                 the later items, and the saved archive contains only the later items.",
                format::count(count, "earlier item")
            ),
            "Save without them",
        ),
    };
    Question {
        title: format!("Save without {items}?").into(),
        text: text.into(),
        button: button.into(),
    }
}

/// Returns whether the archive keeps the metadata of the Mac.
fn has_metadata(archive: &Archive) -> bool {
    let mut entries = archive.entries().iter();
    entries.any(|entry| entry.name.starts_with(METADATA_PREFIX) && entry.is_mac_metadata())
}

/// Tells the user why a change had no effect.
fn notify(title: &'static str, error: &Error, window: &mut Window, cx: &mut App) {
    let notice = Notification::new()
        .id::<EditNotice>()
        .with_type(NotificationType::Error)
        .title(title)
        .message(format::visible(&error.to_string()))
        .autohide(false);
    window.push_notification(notice, cx);
}
