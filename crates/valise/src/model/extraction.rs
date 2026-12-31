//! An extraction with all its questions to the user.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use gpui_kit::{Context, EventEmitter, SharedString, Window};
use valise_core::{
    Archive, ConflictPolicy, Control, EntryId, EntryKind, Error, ExistingItem, ExtractOptions,
    Extraction, Progress, Selection, available_space, rename_new,
};

use crate::{
    desktop, format,
    settings::{Destination, Settings},
    work::{Work, has_unsaved},
};

/// The reason if the archive is not the archive of the extraction any more.
const CHANGED: &str =
    "The archive changed during the extraction, so Valise did not move the archive to the Trash.";

/// An extraction. Each change of its [`Step`] is an event.
pub struct ExtractJob {
    archive: Archive,
    selection: Selection,
    destination: PathBuf,
    options: ExtractOptions,
    /// Whether the user answered the question about the existing names.
    has_policy: bool,
    step: Step,
    progress: Progress,
    /// Why the archive is not in the trash although the settings demand it.
    trash_problem: Option<SharedString>,
    work: Option<Work>,
}

/// The state of an extraction.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Running,
    /// The items are encrypted.
    NeedsPassword {
        is_wrong: bool,
    },
    /// These items exist in the destination.
    HasConflicts {
        paths: Vec<PathBuf>,
        /// Whether at least one of them is a folder.
        has_folder: bool,
    },
    /// The volume of these items has no trash, so the extraction has to delete them.
    NeedsDeletion {
        items: Vec<ExistingItem>,
        /// The explanation of macOS.
        reason: SharedString,
    },
    /// The content is much larger than the archive.
    IsSuspicious {
        size: Option<u64>,
        available: Option<u64>,
    },
    Done(Extraction),
    Failed(SharedString),
    Canceled,
}

impl EventEmitter<Step> for ExtractJob {}

/// The end of a try in the background thread.
enum Outcome {
    Conflicts {
        paths: Vec<PathBuf>,
        has_folder: bool,
    },
    Suspicious(Option<u64>),
    End(Result<Extraction, Error>),
}

impl Step {
    /// Returns whether the extraction neither runs nor waits for the user.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Done(_) | Self::Failed(_) | Self::Canceled)
    }
}

impl ExtractJob {
    /// Starts the extraction.
    pub fn new(
        archive: Archive,
        selection: Selection,
        destination: PathBuf,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let desktop = desktop::get(cx);
        let options = ExtractOptions {
            password,
            includes_mac_metadata: Settings::get(cx).shows_mac_metadata,
            mac_metadata: Some(desktop::MAC_METADATA),
            restores_access_lists: true,
            trash: Some(desktop.trash()),
            recovery_folder: desktop.recovery_folder(),
            ..ExtractOptions::default()
        };
        let mut job = Self {
            archive,
            selection,
            destination,
            options,
            has_policy: false,
            step: Step::Running,
            progress: Progress::default(),
            trash_problem: None,
            work: None,
        };
        job.run(window, cx);
        job
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn step(&self) -> &Step {
        &self.step
    }

    /// Returns the password that the last try used.
    pub fn password(&self) -> Option<&str> {
        self.options.password.as_deref()
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Returns why the archive stays in its folder after a complete extraction.
    pub fn trash_problem(&self) -> Option<&SharedString> {
        self.trash_problem.as_ref()
    }

    /// Tries again with a password.
    pub fn set_password(&mut self, password: String, window: &mut Window, cx: &mut Context<Self>) {
        self.options.password = Some(password);
        self.run(window, cx);
    }

    /// Continues with a rule for the existing names.
    pub fn set_policy(
        &mut self,
        policy: ConflictPolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.options.conflict = policy;
        self.has_policy = true;
        self.run(window, cx);
    }

    /// Tries again, and deletes the items of [`Step::NeedsDeletion`] permanently.
    pub fn allow_deletion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::NeedsDeletion { items, .. } = &self.step {
            self.options.may_delete = items.clone();
            self.run(window, cx);
        }
    }

    /// Continues although the content is much larger than the archive.
    pub fn allow_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.options.allows_suspicious_size = true;
        self.run(window, cx);
    }

    /// Ends the extraction. No new file remains.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.step == Step::Running
            && let Some(work) = &self.work
        {
            work.cancel();
        } else if !self.step.is_final() {
            self.set_step(Step::Canceled, cx);
        }
    }

    fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step.clone();
        cx.emit(step);
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step = Step::Running;
        cx.notify();
        let (archive, selection) = (self.archive.clone(), self.selection.clone());
        let (destination, options) = (self.destination.clone(), self.options.clone());
        let has_policy = self.has_policy;
        let perform = move |control: &Control| {
            if !has_policy {
                let conflicts = archive.conflicts(&selection, &destination, &options);
                if !conflicts.is_empty() {
                    return Outcome::Conflicts {
                        has_folder: conflicts.iter().any(|path| is_folder(path)),
                        paths: conflicts,
                    };
                }
            }
            match archive.extract(&selection, &destination, &options, control) {
                Err(Error::SuspiciousSize) => {
                    Outcome::Suspicious(available_space(&destination).ok())
                }
                result => Outcome::End(result),
            }
        };
        self.work = Some(Work::start(
            window,
            cx,
            perform,
            |this, progress, cx| {
                this.progress = progress;
                cx.notify();
            },
            |this, outcome, _, cx| this.finish(outcome, cx),
        ));
    }

    fn finish(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.work = None;
        let step = match outcome {
            Outcome::Conflicts { paths, has_folder } => Step::HasConflicts { paths, has_folder },
            Outcome::Suspicious(available) => Step::IsSuspicious {
                size: self.size(),
                available,
            },
            Outcome::End(Err(Error::PasswordRequired)) => Step::NeedsPassword { is_wrong: false },
            Outcome::End(Err(Error::WrongPassword)) => Step::NeedsPassword { is_wrong: true },
            Outcome::End(Err(Error::NotReplaced { items, reason })) => Step::NeedsDeletion {
                items,
                reason: format::visible(&reason).into(),
            },
            Outcome::End(Err(Error::Canceled)) => Step::Canceled,
            Outcome::End(Err(error)) => Step::Failed(format::visible(&error.to_string()).into()),
            Outcome::End(Ok(extraction)) => {
                self.clean_up(&extraction, cx);
                Step::Done(extraction)
            }
        };
        self.set_step(step, cx);
    }

    /// Returns the size of the selected items.
    fn size(&self) -> Option<u64> {
        let ids = match &self.selection {
            Selection::All => self.archive.roots(),
            Selection::Items(ids) => ids,
        };
        ids.iter().map(|id| self.archive.entry(*id).size).sum()
    }

    /// Performs what the settings demand after an extraction.
    fn clean_up(&mut self, extraction: &Extraction, cx: &mut Context<Self>) {
        let settings = Settings::get(cx);
        let desktop = desktop::get(cx);
        let is_complete = self.selection == Selection::All
            && extraction.refused.is_empty()
            && extraction.skipped.is_empty()
            && self.archive.damage().is_none();
        let (moves_to_trash, reveals_items) = (settings.moves_to_trash, settings.reveals_items);
        let files = self.archive.files();
        if moves_to_trash && is_complete && has_unsaved(&files, cx) {
            self.trash_problem =
                Some("The archive has unsaved changes and did not move to the Trash.".into());
        } else if moves_to_trash && is_complete {
            // The new content of a changed archive can be the only copy.
            match self.archive.check_unchanged() {
                Ok(()) => {
                    for file in files {
                        if let Err(error) = desktop.move_to_trash(&file) {
                            log::warn!("{} stays: {error}", file.display());
                            let error = format::visible(&error);
                            self.trash_problem.get_or_insert_with(|| {
                                format!(
                                    "The archive did not move to the Trash. Remove it in the \
                                     Finder. {error}"
                                )
                                .into()
                            });
                        }
                    }
                }
                Err(Error::Changed(_)) => self.trash_problem = Some(CHANGED.into()),
                Err(error) => {
                    let error = format::visible(&error.to_string());
                    let text = format!("The archive did not move to the Trash. {error}.");
                    self.trash_problem = Some(text.into());
                }
            }
        }
        if reveals_items && !extraction.items.is_empty() {
            desktop.reveal(&extraction.items);
        }
    }
}

/// Returns the folder for the button Extract. `None` means that the user must
/// select it.
pub fn destination(archive: &Path, settings: &crate::settings::Values) -> Option<PathBuf> {
    let parent = || archive.parent().unwrap_or(Path::new("/")).to_owned();
    match settings.destination {
        Destination::SameFolder => Some(parent()),
        Destination::Ask => None,
        Destination::Folder => settings.folder.clone().or_else(|| Some(parent())),
    }
}

/// Extracts one item to a path. Another app selected the path, so its name can be
/// different.
///
/// # Errors
///
/// Returns the error of the extraction, or [`Error::AlreadyExists`] if the path exists.
/// No new file remains.
pub fn extract_to(
    archive: &Archive,
    id: EntryId,
    target: &Path,
    options: &ExtractOptions,
    control: &Control,
) -> Result<Extraction, Error> {
    let folder = target.parent().unwrap_or(Path::new("/"));
    let selection = Selection::Items(vec![id]);
    let mut extraction = archive.extract(&selection, folder, options, control)?;
    for item in &mut extraction.items {
        if item == target {
            continue;
        }
        if let Err(source) = rename_new(item, target) {
            remove(item);
            return Err(match source.kind() {
                io::ErrorKind::AlreadyExists => Error::AlreadyExists(target.to_owned()),
                _ => Error::File {
                    path: target.to_owned(),
                    source,
                },
            });
        }
        target.clone_into(item);
    }
    Ok(extraction)
}

/// Returns whether a path is a folder. A link to a folder is only a link.
fn is_folder(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
}

/// Removes a new item that did not get its name.
fn remove(item: &Path) {
    let result = if is_folder(item) {
        fs::remove_dir_all(item)
    } else {
        fs::remove_file(item)
    };
    if let Err(error) = result {
        log::error!("cannot remove {}: {error}", item.display());
    }
}

/// Checks a password with the smallest encrypted file.
///
/// # Errors
///
/// Returns [`Error::WrongPassword`], or the error of the archive.
pub fn check_password(archive: &Archive, password: &str, control: &Control) -> Result<(), Error> {
    let smallest = archive
        .ids()
        .filter(|id| {
            let entry = archive.entry(*id);
            entry.is_encrypted && entry.kind == EntryKind::File
        })
        .min_by_key(|id| archive.entry(*id).size.unwrap_or(u64::MAX));
    match smallest {
        Some(id) => archive.read(id, 0, Some(password), control).map(|_| ()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write as _, rc::Rc};

    use gpui_kit::{AppContext as _, Empty, Entity, TestAppContext, VisualTestContext};
    use valise_core::{CreateFormat, CreateOptions, create};

    use super::*;
    use crate::{
        settings::Values,
        testing::{archive_file, archive_file_with, folder, open, write},
    };

    fn start(
        archive: &Path,
        values: Values,
        cx: &mut TestAppContext,
    ) -> (Entity<ExtractJob>, VisualTestContext, Rc<desktop::Pretend>) {
        cx.executor().allow_parking();
        let desktop = Rc::new(desktop::Pretend::default());
        cx.update(|cx| {
            Settings::temporary(values, cx);
            desktop::install(desktop.clone(), cx);
        });
        let window = cx.add_window(|_, _| Empty);
        let archive = open(archive);
        let destination = archive.path().parent().unwrap().to_owned();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let job = cx.update(|window, cx| {
            cx.new(|cx| ExtractJob::new(archive, Selection::All, destination, None, window, cx))
        });
        cx.run_until_parked();
        (job, cx, desktop)
    }

    #[gpui_kit::test]
    fn an_existing_name_is_a_question(cx: &mut TestAppContext) {
        let folder = folder();
        let file = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
        let existing = folder.path().join("b.txt");
        fs::write(&existing, "old").unwrap();
        let (job, mut cx, desktop) = start(&file, Values::default(), cx);
        job.read_with(&cx, |job, _| {
            assert_eq!(
                *job.step(),
                Step::HasConflicts {
                    paths: vec![existing.clone()],
                    has_folder: false,
                }
            );
        });
        cx.update(|window, cx| {
            job.update(cx, |job, cx| {
                job.set_policy(ConflictPolicy::Replace, window, cx);
            });
        });
        cx.run_until_parked();
        assert!(job.read_with(&cx, |job, _| matches!(job.step(), Step::Done(_))));
        assert_eq!(fs::read(existing).unwrap(), b"new");
        assert_eq!(*desktop.replaced.lock().unwrap(), [Path::new("b.txt")]);
        assert!(desktop.trash.borrow().is_empty());
        assert!(desktop.revealed.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn a_deletion_is_a_question(cx: &mut TestAppContext) {
        let folder = folder();
        let file = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
        let existing = folder.path().join("b.txt");
        fs::write(&existing, "old").unwrap();
        let (job, mut cx, desktop) = start(&file, Values::default(), cx);
        *desktop.replace_error.lock().unwrap() = Some("The volume has no trash".to_owned());
        cx.update(|window, cx| {
            job.update(cx, |job, cx| {
                job.set_policy(ConflictPolicy::Replace, window, cx);
            });
        });
        cx.run_until_parked();
        job.read_with(&cx, |job, _| {
            let Step::NeedsDeletion { items, reason } = job.step() else {
                panic!("{:?}", job.step());
            };
            assert!(items.iter().map(ExistingItem::path).eq([&existing]));
            assert_eq!(*reason, "The volume has no trash.");
        });
        assert_eq!(fs::read(&existing).unwrap(), b"old");
        cx.update(|window, cx| {
            job.update(cx, |job, cx| job.allow_deletion(window, cx));
        });
        cx.run_until_parked();
        assert!(job.read_with(&cx, |job, _| matches!(job.step(), Step::Done(_))));
        assert_eq!(fs::read(&existing).unwrap(), b"new");
    }

    #[gpui_kit::test]
    fn an_existing_folder_is_known(cx: &mut TestAppContext) {
        let folder = folder();
        let file = archive_file(folder.path(), "a.zip", &[("b/c.txt", b"new")]);
        let existing = folder.path().join("b");
        fs::create_dir(&existing).unwrap();
        let (job, cx, _) = start(&file, Values::default(), cx);
        job.read_with(&cx, |job, _| {
            let paths = vec![existing.clone()];
            let expected = Step::HasConflicts {
                paths,
                has_folder: true,
            };
            assert_eq!(*job.step(), expected);
        });
    }

    #[gpui_kit::test]
    fn a_wrong_password_is_a_new_question(cx: &mut TestAppContext) {
        let folder = folder();
        let options = CreateOptions {
            password: Some("right".to_owned()),
            ..CreateOptions::default()
        };
        let file = archive_file_with(folder.path(), "a.zip", &[("b.txt", b"new")], options);
        let values = Values {
            moves_to_trash: true,
            reveals_items: true,
            ..Values::default()
        };
        let (job, mut cx, desktop) = start(&file, values, cx);
        let step = |cx: &VisualTestContext| job.read_with(cx, |job, _| job.step().clone());
        assert_eq!(step(&cx), Step::NeedsPassword { is_wrong: false });
        for (password, is_done) in [("wrong", false), ("right", true)] {
            cx.update(|window, cx| {
                job.update(cx, |job, cx| {
                    job.set_password(password.to_owned(), window, cx);
                });
            });
            cx.run_until_parked();
            assert_eq!(matches!(step(&cx), Step::Done(_)), is_done);
        }
        assert_eq!(*desktop.trash.borrow(), [file]);
        assert_eq!(*desktop.revealed.borrow(), [folder.path().join("b.txt")]);
    }

    #[gpui_kit::test]
    fn an_ordinary_file_with_the_name_of_metadata_does_not_keep_the_archive(
        cx: &mut TestAppContext,
    ) {
        let folder = folder();
        let options = CreateOptions {
            format: CreateFormat::SevenZip,
            ..CreateOptions::default()
        };
        let items: [(&str, &[u8]); 2] = [("b.txt", b"new"), ("._b.txt", b"notes")];
        let file = archive_file_with(folder.path(), "a.7z", &items, options);
        let values = Values {
            moves_to_trash: true,
            ..Values::default()
        };
        let (job, cx, desktop) = start(&file, values, cx);
        let hidden = folder.path().join("._b.txt");
        job.read_with(&cx, |job, _| {
            let Step::Done(extraction) = job.step() else {
                panic!("{:?}", job.step());
            };
            assert_eq!(extraction.hidden_files, std::slice::from_ref(&hidden));
        });
        assert_eq!(fs::read(hidden).unwrap(), b"notes");
        assert_eq!(*desktop.trash.borrow(), [file]);
    }

    #[gpui_kit::test]
    fn an_archive_with_a_refused_item_stays(cx: &mut TestAppContext) {
        let folder = folder();
        let items = folder.path().join("items");
        write(&items.join("a.txt"), b"text");
        std::os::unix::fs::symlink("/etc", items.join("outside")).unwrap();
        let file = folder.path().join("a.tar.gz");
        let options = CreateOptions {
            format: CreateFormat::TarGz,
            ..CreateOptions::default()
        };
        create(&[items], &file, &options, &Control::default()).unwrap();
        let values = Values {
            moves_to_trash: true,
            ..Values::default()
        };
        let (job, mut cx, desktop) = start(&file, values, cx);
        // The folder with the files exists.
        cx.update(|window, cx| {
            job.update(cx, |job, cx| {
                job.set_policy(ConflictPolicy::KeepBoth, window, cx);
            });
        });
        cx.run_until_parked();
        job.read_with(&cx, |job, _| {
            let Step::Done(extraction) = job.step() else {
                panic!("{:?}", job.step());
            };
            assert_eq!(extraction.refused.len(), 1);
        });
        assert!(desktop.trash.borrow().is_empty());
        assert!(file.exists());
    }

    #[gpui_kit::test]
    fn an_archive_that_changed_during_the_extraction_stays(cx: &mut TestAppContext) {
        type Change = fn(&Path);
        let changes: [(Option<Change>, &str); 4] = [
            (None, ""),
            // The new content of the archive is the only copy.
            (
                Some(|file| {
                    fs::remove_file(file).unwrap();
                    fs::write(file, "another archive").unwrap();
                }),
                CHANGED,
            ),
            (
                Some(|file| {
                    let file = fs::File::options().append(true).open(file).unwrap();
                    (&file).write_all(b"more").unwrap();
                }),
                CHANGED,
            ),
            (
                Some(|file| fs::remove_file(file).unwrap()),
                "The archive did not move to the Trash.",
            ),
        ];
        for (change, expected) in changes {
            let folder = folder();
            let file = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
            fs::write(folder.path().join("b.txt"), "old").unwrap();
            let values = Values {
                moves_to_trash: true,
                ..Values::default()
            };
            let (job, mut cx, desktop) = start(&file, values, cx);
            if let Some(change) = change {
                let file = file.clone();
                *desktop.on_replace.lock().unwrap() = Some(Box::new(move || change(&file)));
            }
            cx.update(|window, cx| {
                job.update(cx, |job, cx| {
                    job.set_policy(ConflictPolicy::Replace, window, cx);
                });
            });
            cx.run_until_parked();
            assert_eq!(fs::read(folder.path().join("b.txt")).unwrap(), b"new");
            job.read_with(&cx, |job, _| {
                assert!(matches!(job.step(), Step::Done(_)), "{:?}", job.step());
                let problem = job.trash_problem().map_or("", |problem| problem);
                assert!(problem.starts_with(expected), "{problem}");
                assert_eq!(problem.is_empty(), change.is_none(), "{problem}");
            });
            let expected = if change.is_none() {
                vec![file]
            } else {
                Vec::new()
            };
            assert_eq!(*desktop.trash.borrow(), expected);
        }
    }

    #[gpui_kit::test]
    fn an_archive_outside_the_trash_has_an_explanation(cx: &mut TestAppContext) {
        let folder = folder();
        let file = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
        fs::write(folder.path().join("b.txt"), "old").unwrap();
        let values = Values {
            moves_to_trash: true,
            ..Values::default()
        };
        let (job, mut cx, desktop) = start(&file, values, cx);
        *desktop.trash_error.borrow_mut() = Some("The volume has no trash.".to_owned());
        cx.update(|window, cx| {
            job.update(cx, |job, cx| {
                job.set_policy(ConflictPolicy::KeepBoth, window, cx);
            });
        });
        cx.run_until_parked();
        job.read_with(&cx, |job, _| {
            assert!(matches!(job.step(), Step::Done(_)));
            let problem = job.trash_problem().unwrap();
            assert!(problem.ends_with("The volume has no trash."), "{problem}");
        });
    }

    #[test]
    fn a_dragged_item_replaces_no_file() {
        let folder = folder();
        let items: [(&str, &[u8]); 2] = [("b.txt", b"new"), ("trip/c.txt", b"new")];
        let archive = open(&archive_file(folder.path(), "a.zip", &items));
        let target = folder.path().join("target");
        fs::create_dir_all(target.join("old")).unwrap();
        fs::write(target.join("old.txt"), "old").unwrap();
        for id in archive.roots() {
            for name in ["old.txt", "old"] {
                let path = target.join(name);
                let result = extract_to(
                    &archive,
                    *id,
                    &path,
                    &ExtractOptions::default(),
                    &Control::default(),
                );
                assert!(matches!(result, Err(Error::AlreadyExists(existing)) if existing == path));
                // The new item does not stay with another name.
                assert_eq!(fs::read_dir(&target).unwrap().count(), 2);
                assert_eq!(fs::read(target.join("old.txt")).unwrap(), b"old");
            }
        }
    }

    #[test]
    fn a_password_check_reads_one_file() {
        let folder = folder();
        let options = CreateOptions {
            password: Some("right".to_owned()),
            ..CreateOptions::default()
        };
        let file = archive_file_with(folder.path(), "a.zip", &[("b.txt", b"new")], options);
        let archive = open(&file);
        let check = |password| check_password(&archive, password, &Control::default());
        assert!(check("right").is_ok());
        assert!(matches!(check("wrong"), Err(Error::WrongPassword)));
    }

    #[test]
    fn the_settings_select_the_folder() {
        let mut values = Values::default();
        let archive = Path::new("/a/b.zip");
        assert_eq!(destination(archive, &values), Some("/a".into()));
        values.destination = Destination::Folder;
        assert_eq!(destination(archive, &values), Some("/a".into()));
        values.folder = Some("/c".into());
        assert_eq!(destination(archive, &values), Some("/c".into()));
        values.destination = Destination::Ask;
        assert_eq!(destination(archive, &values), None);
    }
}
