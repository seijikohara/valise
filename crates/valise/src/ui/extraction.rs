//! The questions and the messages of an extraction.

use std::{cell::Cell, path::PathBuf};

use gpui_kit::{
    App, Div, Entity, ParentElement as _, SharedString, Styled as _, Window,
    component::{
        Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::{DialogEntrance, DialogFooter},
        notification::NotificationType,
        v_flex,
    },
    div, text,
};
use valise_core::{ConflictPolicy, Extraction};

use super::{
    dialogs::{
        Question, Report, ask, ask_to_delete, dialog_width, fixed, ignore_held_keys, paragraph,
        report,
    },
    elements::notification,
    password,
};
use crate::{
    desktop, format,
    model::{ExtractJob, Step, extraction::check_password},
};

const WIDTH: f32 = 460.;
/// The number of names in a question.
const VISIBLE_NAMES: usize = 5;

/// The identity of the messages. A new message replaces the previous one.
struct ExtractionNotice;

/// Asks the user, or informs the user about the end of an extraction.
pub fn react(job: &Entity<ExtractJob>, step: &Step, window: &mut Window, cx: &mut App) {
    match step {
        Step::Running | Step::Canceled => {}
        Step::NeedsPassword { is_wrong } => ask_password(job, *is_wrong, window, cx),
        Step::HasConflicts { paths, has_folder } => {
            ask_policy(job, paths, *has_folder, window, cx);
        }
        Step::NeedsDeletion { items, reason } => {
            let (accepted, canceled) = (job.clone(), job.clone());
            ask_to_delete(
                items,
                reason,
                window,
                cx,
                move |window, cx| accepted.update(cx, |job, cx| job.allow_deletion(window, cx)),
                move |_, cx| canceled.update(cx, |job, cx| job.cancel(cx)),
            );
        }
        Step::IsSuspicious { size, available } => {
            ask_size(job, *size, *available, window, cx);
        }
        Step::Done(extraction) => {
            let problem = job.read(cx).trash_problem().cloned();
            inform(extraction, problem, window, cx);
        }
        Step::Failed(error) => report_failure(error.clone(), window, cx),
    }
}

/// Shows why an extraction failed.
pub fn report_failure(reason: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(
        notification("The extraction failed", Some(reason.into()))
            .id::<ExtractionNotice>()
            .with_type(NotificationType::Error)
            .autohide(false),
        cx,
    );
}

fn ask_password(job: &Entity<ExtractJob>, is_wrong: bool, window: &mut Window, cx: &mut App) {
    let archive = job.read(cx).archive().clone();
    let (accepted, canceled) = (job.clone(), job.clone());
    password::ask(
        move |password, control| check_password(&archive, password, control),
        is_wrong,
        window,
        cx,
        move |password, window, cx| {
            accepted.update(cx, |job, cx| job.set_password(password, window, cx));
        },
        move |_, cx| canceled.update(cx, |job, cx| job.cancel(cx)),
    );
}

fn ask_policy(
    job: &Entity<ExtractJob>,
    paths: &[PathBuf],
    has_folder: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let title = match paths {
        [path] => format!("“{}” already exists", format::name(path)),
        paths => format!("{} already exist", format::count(paths.len(), "item")),
    };
    let folder = format::path(job.read(cx).destination());
    let text = policy_text(&folder, paths.len(), has_folder);
    let names = names(paths);
    let job = job.clone();
    let (safe_choice, has_focus) = (cx.focus_handle(), Cell::new(false));
    window.open_dialog(cx, move |dialog, window, cx| {
        if !has_focus.replace(true) {
            // The key Return keeps all files.
            safe_choice.focus(window, cx);
        }
        let button = |id: &'static str, label: &'static str, policy: ConflictPolicy| {
            let job = job.clone();
            Button::new(id).label(label).on_click(move |_, window, cx| {
                window.close_dialog(cx);
                job.update(cx, |job, cx| job.set_policy(policy, window, cx));
            })
        };
        let (kept, canceled) = (job.clone(), job.clone());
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
                kept.update(cx, |job, cx| {
                    job.set_policy(ConflictPolicy::KeepBoth, window, cx);
                });
                true
            })
            .on_cancel(move |_, _, cx| {
                canceled.update(cx, |job, cx| job.cancel(cx));
                true
            })
            .footer(
                DialogFooter::new()
                    .child(fixed(
                        button("skip", "Skip", ConflictPolicy::Skip).outline(),
                    ))
                    .child(fixed(
                        button("replace", "Replace", ConflictPolicy::Replace)
                            .outline()
                            .danger(),
                    ))
                    .child(fixed(
                        ignore_held_keys(button(
                            "keep-both",
                            "Keep both",
                            ConflictPolicy::KeepBoth,
                        ))
                        .primary()
                        .track_focus(&safe_choice),
                    )),
            )
    });
}

/// Describes the choices for existing items, and what a replacement removes.
fn policy_text(folder: &str, count: usize, has_folder: bool) -> String {
    let (choices, effect) = match count {
        1 => (
            "contains an item with this name. Valise can add a number to the new item, or replace \
             the existing one.",
            "A replaced item moves to the Trash.",
        ),
        _ => (
            "contains items with these names. Valise can add a number to the new items, or replace \
             the existing ones.",
            "Replaced items move to the Trash.",
        ),
    };
    let effect = if has_folder {
        "A replaced folder moves to the Trash with everything in it, including files that the \
         archive does not contain."
    } else {
        effect
    };
    format!("The folder {folder} {choices} {effect}")
}

pub(super) fn names(paths: &[PathBuf]) -> Vec<SharedString> {
    let mut names: Vec<SharedString> = paths
        .iter()
        .take(VISIBLE_NAMES)
        .map(|path| format::name(path).into())
        .collect();
    if paths.len() > VISIBLE_NAMES {
        names.push(format!("and {} more", format::digits(paths.len() - VISIBLE_NAMES)).into());
    }
    names
}

pub(super) fn list(names: &[SharedString]) -> Div {
    v_flex()
        .gap_0p5()
        .children(names.iter().enumerate().map(|(index, name)| {
            let name = text!(id = ("name", index), name.clone());
            div().w_full().truncate().child(name)
        }))
}

fn ask_size(
    job: &Entity<ExtractJob>,
    size: Option<u64>,
    available: Option<u64>,
    window: &mut Window,
    cx: &mut App,
) {
    let size = size.map_or_else(
        || "The archive does not tell the size of its content.".to_owned(),
        |size| format!("The content needs {}.", format::size(size)),
    );
    let available = available.map_or_else(String::new, |available| {
        format!(" The disk has {} of free space.", format::size(available))
    });
    let (accepted, canceled) = (job.clone(), job.clone());
    let question = Question {
        title: "The content is much larger than the archive".into(),
        text: format!(
            "{size}{available} The archive could be a trap that fills the disk. Extract it only \
             if you trust its source."
        )
        .into(),
        button: "Extract anyway".into(),
    };
    ask(
        question,
        window,
        cx,
        move |window, cx| accepted.update(cx, |job, cx| job.allow_size(window, cx)),
        move |_, cx| canceled.update(cx, |job, cx| job.cancel(cx)),
    );
}

/// Shows the items that Valise did not extract.
pub fn report_refused(extraction: &Extraction, window: &mut Window, cx: &mut App) {
    let refused = extraction.refused.iter();
    report(
        Report {
            title: refused_title(extraction.refused.len()).into(),
            text: format!(
                "{}. The other items could change files outside the folder, macOS cannot create \
                 them, or Valise cannot read them.",
                files_title(extraction)
            )
            .into(),
            rows: refused
                .map(|item| (item.path.clone().into(), item.reason.to_string().into()))
                .collect(),
            items: extraction.items.clone(),
        },
        window,
        cx,
    );
}

fn files_title(extraction: &Extraction) -> String {
    format!("Extracted {}", format::count(extraction.files, "file"))
}

/// Shows the number of new files, or the items that Valise did not extract.
/// `trash_problem` tells why the archive stays in its folder.
fn inform(
    extraction: &Extraction,
    trash_problem: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    if !extraction.refused.is_empty() {
        report_refused(extraction, window, cx);
        return;
    }
    let has_problem = trash_problem.is_some();
    let message = trash_problem.or_else(|| exceptions(extraction).map(SharedString::from));
    let mut notice = notification(files_title(extraction), message)
        .id::<ExtractionNotice>()
        .with_type(NotificationType::Success);
    if has_problem {
        notice = notice.with_type(NotificationType::Warning).autohide(false);
    }
    if !extraction.items.is_empty() {
        let items = extraction.items.clone();
        notice = notice.action(move |_, _, cx| {
            let items = items.clone();
            Button::new("show-in-finder")
                .outline()
                .small()
                .label("Show in Finder")
                .on_click(cx.listener(move |notice, _, window, cx| {
                    desktop::get(cx).reveal(&items);
                    notice.dismiss(window, cx);
                }))
        });
    }
    window.push_notification(notice, cx);
}

/// Describes the items whose result is different from the archive.
fn exceptions(extraction: &Extraction) -> Option<String> {
    let mut texts = Vec::new();
    let skipped = extraction.skipped.len();
    if skipped > 0 {
        let items = format::count(skipped, "existing item");
        texts.push(format!("Skipped {items}."));
    }
    let renamed = extraction.renamed.len();
    if renamed > 0 {
        let items = format::count(renamed, "item");
        texts.push(format!(
            "{items} got a number, because the archive contains several items with the same name."
        ));
    }
    let without_metadata = extraction.without_metadata.len();
    if without_metadata > 0 {
        texts.push(metadata_title(without_metadata) + ".");
    }
    let hidden = extraction.hidden_files.len();
    if hidden > 0 {
        texts.push(hidden_title(hidden) + ".");
    }
    let left_out = extraction.left_out_files.len();
    if left_out > 0 {
        texts.push(format!(
            "The selection does not include {} with a name such as “._a.txt”. To select hidden \
             files, show the Mac metadata in the list.",
            format::count(left_out, "hidden file")
        ));
    }
    (!texts.is_empty()).then(|| texts.join(" "))
}

/// Returns the number of items without the metadata of the Mac.
pub fn metadata_title(count: usize) -> String {
    format!(
        "{} did not get the Mac metadata from the archive",
        format::count(count, "item")
    )
}

/// Returns the number of new files that the list of the archive does not show.
pub fn hidden_title(count: usize) -> String {
    format!(
        "The list of the archive hides {} with a name such as “._a.txt”",
        format::count(count, "extracted file")
    )
}

/// Returns the number of items that Valise did not extract.
pub fn refused_title(count: usize) -> String {
    match count {
        1 => "1 item was not extracted".to_owned(),
        count => format!("{} were not extracted", format::count(count, "item")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_names_the_items_with_a_number() {
        let mut extraction = Extraction::default();
        assert_eq!(exceptions(&extraction), None);
        extraction.renamed = vec!["a 2.txt".into()];
        let text = exceptions(&extraction).unwrap();
        assert!(text.starts_with("1 item got a number"), "{text}");
        extraction.skipped = vec!["b".into(), "c".into()];
        let text = exceptions(&extraction).unwrap();
        assert!(text.starts_with("Skipped 2 existing items. 1 item got"));
        extraction.without_metadata = vec!["b".into()];
        let text = exceptions(&extraction).unwrap();
        assert!(text.ends_with("1 item did not get the Mac metadata from the archive."));
        extraction.hidden_files = vec!["._c".into()];
        let text = exceptions(&extraction).unwrap();
        assert!(
            text.contains("hides 1 extracted file with a name"),
            "{text}"
        );
        extraction.left_out_files = vec!["._d".into(), "._e".into()];
        let text = exceptions(&extraction).unwrap();
        assert!(text.contains("not include 2 hidden files"), "{text}");
    }

    #[test]
    fn the_question_names_the_loss_of_a_folder() {
        let text = |count, has_folder| policy_text("~/Trips", count, has_folder);
        for count in [1, 2] {
            assert!(text(count, true).contains("everything in it"));
            assert!(!text(count, false).contains("everything in it"));
            assert!(text(count, false).ends_with("to the Trash."));
        }
    }
}
