//! Tests of the changes with the whole window of an archive.

use std::{fs, path::PathBuf};

use gpui_kit::{TestAppContext, px, test::TestWindowExt as _};
use valise_core::{Archive, CreateFormat, CreateOptions, NameEncoding};

use super::{dropped_question, replacement_text};
use crate::{
    settings::{Settings, Values},
    testing::{TestWindow, archive_file, archive_file_with, fixture, folder, open, write},
    ui::archive::{
        ArchiveView, MIN_WINDOW_SIZE,
        tests::{ITEMS, open_encrypted, open_file, open_items},
    },
    work::QuitQuestion,
};

/// Returns the paths of the files in an archive.
fn paths(archive: &Archive) -> Vec<String> {
    let mut paths: Vec<String> = archive
        .ids()
        .filter(|id| archive.entry(*id).children.is_empty())
        .map(|id| archive.entry_path(id))
        .collect();
    paths.sort();
    paths
}

impl TestWindow<ArchiveView> {
    /// Adds files to the folder of the selection, as the panel of macOS does.
    fn add(&mut self, files: Vec<PathBuf>) {
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            view.update(cx, |view, cx| view.add_paths(files, window, cx));
        });
        self.settle();
    }

    fn change_count(&self) -> usize {
        self.read(|view, _| view.edit.count())
    }

    fn additions(&self) -> Vec<String> {
        self.read(|view, _| {
            let changes = view.edit.changes.iter();
            let additions = changes.flat_map(|changes| changes.additions());
            additions.map(|addition| addition.name.clone()).collect()
        })
    }

    /// Waits until a closed dialog has returned the focus.
    fn wait_for_dialog(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        self.settle();
    }

    /// Checks that the keys of the window work, and that Return has no effect.
    fn assert_only_window_keys(&mut self) {
        self.press("enter");
        assert!(!self.read(|view, _| view.is_busy()));
        assert_eq!(self.notices(), 0);
        self.press("cmd-,");
        assert!(self.has_dialog());
        self.press("escape");
        self.wait_for_dialog();
        assert!(!self.has_dialog());
    }

    fn label(&mut self, position: usize) -> String {
        let row = self.read(|view, _| ("item", view.list.order[position].index()));
        let label = self
            .cx
            .update(|window, _| window.find(row).label().map(ToString::to_string));
        label.unwrap()
    }

    fn is_removed(&mut self, position: usize) -> bool {
        let row = self.read(|view, _| ("item", view.list.order[position].index()));
        let description = self
            .cx
            .update(|window, _| window.find(row).description().map(ToString::to_string));
        description.unwrap().starts_with("removed, ")
    }
}

#[gpui_kit::test]
fn the_changes_wait_for_the_command_save(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let path = folder.path().join("trip.zip");
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    let old = fs::read(&path).unwrap();
    // The new file goes to the folder of the selected file.
    window.press("end");
    window.add(vec![map]);
    window.press("f2");
    window.input("schedule.txt");
    window.press("enter");
    assert!(!window.has_dialog());
    assert_eq!(window.label(2), "schedule.txt");
    window.press("up right down cmd-backspace");
    assert!(window.is_removed(2));
    assert_eq!(window.change_count(), 3);
    assert_eq!(fs::read(&path).unwrap(), old, "nothing is saved yet");

    window.press("cmd-s");
    assert_eq!(
        paths(&open(&path)),
        [
            "trip/.DS_Store",
            "trip/map.pdf",
            "trip/photos/b.jpg",
            "trip/schedule.txt"
        ]
    );
    // The window shows the new content, and the folder stays open.
    assert_eq!(
        window.rows(),
        ["trip", "map.pdf", "photos", "b.jpg", "schedule.txt"]
    );
    assert_eq!(window.change_count(), 0);
    assert!(!window.has("save-changes"));
    assert_eq!(window.notices(), 1);
    let replaced = window.desktop.replaced.lock().unwrap().clone();
    assert_eq!(replaced, [PathBuf::from("trip.zip")]);
}

#[gpui_kit::test]
fn the_user_takes_changes_back(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("end cmd-backspace up cmd-backspace");
    assert_eq!(window.change_count(), 2);
    window.press("alt-cmd-backspace");
    assert_eq!(window.change_count(), 1);
    assert!(!window.is_removed(1));
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    window.add(vec![map]);
    window.click(("discard-addition", 0_usize));
    assert_eq!(window.change_count(), 1);
    // The question protects the changes, and the old name is no change.
    window.click("discard-changes");
    window.click("cancel");
    assert_eq!(window.change_count(), 1);
    window.click("discard-changes");
    window.click("confirm");
    assert_eq!(window.change_count(), 0);
    window.press("end f2 enter");
    assert_eq!(window.change_count(), 0);
}

#[gpui_kit::test]
fn a_used_name_is_a_question(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let plan = folder.path().join("plan.txt");
    write(&plan, b"Tuesday");
    window.press("end");
    window.add(vec![plan.clone()]);
    window.press("escape");
    assert_eq!(window.change_count(), 0);
    window.add(vec![plan.clone()]);
    window.click("keep-both");
    assert_eq!(window.additions(), ["plan 2.txt"]);
    window.add(vec![plan]);
    window.click("replace");
    assert_eq!(window.additions(), ["plan 2.txt", "plan.txt"]);
    assert!(window.is_removed(2));
    window.press("cmd-s");
    let archive = open(&folder.path().join("trip.zip"));
    let names = paths(&archive);
    assert!(names.contains(&"trip/plan 2.txt".to_owned()), "{names:?}");
    assert_eq!(names.len(), ITEMS.len() + 1);
}

#[gpui_kit::test]
fn the_loss_of_a_hidden_item_is_a_question(cx: &mut TestAppContext) {
    let folder = folder();
    let items: &[(&str, &[u8])] = &[("a.txt", b"first"), ("b.txt", b"second"), ("c.txt", b"c")];
    let path = archive_file(folder.path(), "a.zip", items);
    let mut data = fs::read(&path).unwrap();
    // The archive contains two items with the same path.
    for start in 0..data.len() {
        if data[start..].starts_with(b"b.txt") {
            data[start] = b'a';
        }
    }
    fs::write(&path, &data).unwrap();
    let mut window = open_file(path.clone(), cx);
    assert_eq!(window.rows(), ["a.txt", "c.txt"]);
    window.press("end cmd-backspace cmd-s");
    window.click("cancel");
    assert_eq!(window.change_count(), 1);
    assert_eq!(fs::read(&path).unwrap(), data);
    window.press("cmd-s");
    window.click("confirm");
    assert_eq!(window.change_count(), 0);
    assert_eq!(window.rows(), ["a.txt"]);
    // The saved archive has no hidden item.
    window.press("home f2");
    window.input("b.txt");
    window.press("enter cmd-s");
    assert!(!window.has_dialog());
    assert_eq!(window.rows(), ["b.txt*"]);
}

#[gpui_kit::test]
fn the_window_gets_the_focus_of_a_button_that_disappears(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    window.add(vec![map]);
    window.tab_to("Do not add “map.pdf”");
    window.press("enter");
    assert_eq!(window.change_count(), 0);
    window.assert_only_window_keys();
    // A dialog gives the focus back to the button that opened it. The button is gone too.
    window.click(("item", 0_usize));
    window.press("cmd-backspace");
    window.tab_to("Discard");
    window.press("enter");
    window.click("confirm");
    assert_eq!(window.change_count(), 0);
    window.wait_for_dialog();
    window.assert_only_window_keys();
    assert!(!folder.path().join("trip").exists());
}

#[gpui_kit::test]
fn a_second_return_after_the_last_new_file_keeps_the_archive(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "trip.zip", ITEMS);
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    let values = Values {
        moves_to_trash: true,
        ..Values::default()
    };
    let mut window = TestWindow::open(values, cx, |window, cx| {
        ArchiveView::new(archive, window, cx)
    });
    window.add(vec![map]);
    window.tab_to("Do not add “map.pdf”");
    window.press("enter enter");
    assert_eq!(window.change_count(), 0);
    assert!(!folder.path().join("trip").exists());
    assert!(window.desktop.trash.borrow().is_empty());
}

#[gpui_kit::test]
fn the_items_outside_of_a_new_folder_have_an_explanation(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let photos = folder.path().join("new photos");
    write(&photos.join("c.jpg"), b"c");
    write(&photos.join(".DS_Store"), b"x");
    write(&photos.join("raw/._c.jpg"), b"x");
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    window.add(vec![map]);
    assert!(!window.has("show-left-out"));
    window.add(vec![photos]);
    window.click("show-left-out");
    assert!(window.has_dialog());
    let names = window.accessible_names("ListItem");
    let reason = "The settings exclude the name";
    for name in ["new photos/.DS_Store", "new photos/raw/._c.jpg"] {
        assert!(names.contains(&format!("{name}. {reason}")), "{names:?}");
    }
    window.click("done");
    // The list follows the changes and the settings.
    window.click(("discard-addition", 1_usize));
    assert!(!window.has("show-left-out"));
    window.click(("discard-addition", 0_usize));
    window.add(vec![folder.path().join("new photos")]);
    window.cx.update(|_, cx| {
        Settings::update(cx, |values| values.omits_mac_files = false);
    });
    window.settle();
    assert!(!window.has("show-left-out"));
    window.cx.update(|_, cx| {
        Settings::update(cx, |values| values.omits_mac_files = true);
    });
    window.settle();
    assert!(window.has("show-left-out"));
    // The message after the end names the items again.
    window.press("cmd-s");
    assert_eq!(window.notices(), 1);
    let names = paths(&open(&folder.path().join("trip.zip")));
    assert!(names.contains(&"new photos/c.jpg".to_owned()), "{names:?}");
    assert!(!names.iter().any(|name| name.starts_with("new photos/.")));
    window.click("show-saved-left-out");
    assert!(window.has_dialog());
}

#[test]
fn the_question_counts_the_content_of_a_replaced_folder() {
    for count in [1, 2] {
        assert!(!replacement_text(count, 0).contains("folder"));
        let text = replacement_text(count, 3);
        assert!(text.contains("everything in it (3 items)"), "{text}");
    }
    let question = dropped_question(2);
    assert_eq!(question.title, "Save without 2 hidden items?");
}

#[gpui_kit::test]
fn a_replaced_folder_loses_its_content(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let photos = folder.path().join("photos");
    write(&photos.join("c.jpg"), b"c");
    window.press("end");
    window.add(vec![photos]);
    window.click("replace");
    window.press("cmd-s");
    let names = paths(&open(&folder.path().join("trip.zip")));
    assert_eq!(
        names,
        ["trip/.DS_Store", "trip/photos/c.jpg", "trip/plan.txt"]
    );
}

#[gpui_kit::test]
fn a_wrong_name_has_an_explanation(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("end f2");
    for name in ["PHOTOS", "a/b", ".."] {
        window.press("cmd-a");
        window.input(name);
        window.press("enter");
        assert!(window.has_dialog(), "{name}");
    }
    window.press("escape");
    assert!(!window.has_dialog());
    assert_eq!(window.change_count(), 0);
}

#[gpui_kit::test]
fn the_panel_selects_new_files(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let map = folder.path().join("map.pdf");
    write(&map, b"map");
    window.press("shift-cmd-a");
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![map.clone()]));
    window.settle();
    assert_eq!(window.additions(), ["map.pdf"]);
    window.press("cmd-s");
    assert!(paths(&open(&folder.path().join("trip.zip"))).contains(&"map.pdf".to_owned()));
}

#[gpui_kit::test]
fn an_encrypted_archive_needs_its_password(cx: &mut TestAppContext) {
    let (folder, mut window) = open_encrypted(cx);
    window.press("end cmd-backspace cmd-s");
    assert!(window.has_dialog());
    window.input("right");
    window.press("enter");
    assert_eq!(window.change_count(), 0);
    let archive = open(&folder.path().join("trip.zip"));
    assert!(archive.is_encrypted());
    assert_eq!(paths(&archive).len(), ITEMS.len() - 1);
}

#[gpui_kit::test]
fn a_read_only_archive_has_an_explanation(cx: &mut TestAppContext) {
    for path in [fixture("rar4.rar"), fixture("volumes.part1.rar")] {
        let mut window = open_file(path, cx);
        window.press("home cmd-backspace");
        assert_eq!(window.change_count(), 0);
        assert_eq!(window.notices(), 1);
        window.press("shift-cmd-a");
        assert!(!window.cx.did_prompt_for_paths());
    }
}

#[gpui_kit::test]
fn a_failure_keeps_the_changes_and_the_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let path = folder.path().join("trip.zip");
    let old = fs::read(&path).unwrap();
    window.add(vec![folder.path().join("missing.txt")]);
    window.press("cmd-s");
    assert_eq!(window.notices(), 1);
    assert_eq!(window.change_count(), 1);
    assert_eq!(fs::read(&path).unwrap(), old);
    assert!(window.has("save-changes"));
}

#[gpui_kit::test]
fn a_volume_without_a_trash_is_a_question(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let path = folder.path().join("trip.zip");
    let old = fs::read(&path).unwrap();
    *window.desktop.replace_error.lock().unwrap() = Some("No Trash.".to_owned());
    window.press("end cmd-backspace cmd-s");
    window.click("cancel");
    assert_eq!(fs::read(&path).unwrap(), old);
    assert_eq!(window.change_count(), 1);
    window.press("cmd-s");
    window.click("confirm");
    assert_eq!(window.change_count(), 0);
    assert_eq!(paths(&open(&path)).len(), ITEMS.len() - 1);
}

#[gpui_kit::test]
fn nothing_loses_the_changes_without_a_question(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("end cmd-backspace");
    for keys in ["cmd-w", "cmd-r"] {
        window.press(keys);
        assert!(window.has_dialog(), "{keys}");
        window.click("cancel");
        assert_eq!(window.change_count(), 1, "{keys}");
    }
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.set_encoding(NameEncoding::Cp437, window, cx);
        });
    });
    window.settle();
    assert_eq!(window.change_count(), 1);
    window.press("cmd-r");
    window.click("confirm");
    assert_eq!(window.change_count(), 0);
    assert_eq!(window.rows().len(), 3);
    window.press("end cmd-backspace cmd-w");
    // The window does not exist after the answer.
    window.cx.update(|window, cx| window.click("confirm", cx));
    window.cx.run_until_parked();
    assert!(window.cx.windows().is_empty());
}

#[gpui_kit::test]
fn an_archive_with_unsaved_changes_stays_after_an_extraction(cx: &mut TestAppContext) {
    let folder = folder();
    let path = archive_file(folder.path(), "trip.zip", ITEMS);
    let values = Values {
        moves_to_trash: true,
        ..Values::default()
    };
    let mut window = TestWindow::open(values, cx, |window, cx| {
        ArchiveView::new(path.clone(), window, cx)
    });
    window.press("end cmd-backspace escape cmd-e");
    assert!(folder.path().join("trip/plan.txt").exists());
    assert!(window.desktop.trash.borrow().is_empty());
    assert_eq!(window.notices(), 1);
    window.press("cmd-s");
    assert_eq!(window.change_count(), 0);
    assert_eq!(paths(&open(&path)).len(), ITEMS.len() - 1);
    // The next complete extraction moves the saved archive.
    window.press("cmd-e");
    window.click("keep-both");
    assert_eq!(*window.desktop.trash.borrow(), [path]);
}

#[gpui_kit::test]
fn changes_after_the_question_are_another_question(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let quit = QuitQuestion::default();
    window.cx.update(|_, cx| quit.follow(cx));
    window.press("end cmd-backspace");
    assert!(!quit.can_quit());
    window.settle();
    // Another window can still change its archive during the question.
    window.add(vec![folder.path().join("map.pdf")]);
    window.click("confirm");
    assert!(window.has_dialog(), "the user knows only one change");
    window.click("cancel");
    assert_eq!(window.change_count(), 2);

    assert!(!quit.can_quit());
    window.settle();
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.change(window, cx, |changes| changes.discard_addition(0));
        });
    });
    window.settle();
    window.click("confirm");
    assert!(!window.has_dialog());
    assert!(quit.can_quit(), "the user already answered");
}

#[gpui_kit::test]
fn the_changes_leave_space_for_the_list(cx: &mut TestAppContext) {
    let folder = folder();
    let path = archive_file(folder.path(), "trip.zip", ITEMS);
    let photos = folder.path().join("new photos");
    write(&photos.join(".DS_Store"), b"x");
    let mut files: Vec<PathBuf> = ["a", "b", "c", "d", "e"]
        .map(|name| folder.path().join(name))
        .into();
    for file in &files {
        write(file, b"x");
    }
    files.push(photos);
    for text_size in [16_u8, 22] {
        let values = Values {
            text_size,
            ..Values::default()
        };
        let mut window = TestWindow::open(values, cx, |window, cx| {
            ArchiveView::new(path.clone(), window, cx)
        });
        window.cx.simulate_resize(MIN_WINDOW_SIZE);
        window.add(files.clone());
        assert!(window.has("show-left-out"));
        let (list, additions, save) = window.cx.update(|window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            (bounds("items"), bounds("additions"), bounds("save-changes"))
        });
        let row = 28. * f32::from(text_size) / 16.;
        assert!(
            f32::from(list.size.height) >= 3. * row,
            "{text_size}: {list:?}"
        );
        assert!(additions.size.height > px(0.) && additions.bottom() <= MIN_WINDOW_SIZE.height);
        assert!(save.bottom() <= additions.top());
    }
}

#[gpui_kit::test]
fn all_formats_of_the_window_accept_changes(cx: &mut TestAppContext) {
    for (name, format) in [
        ("trip.7z", CreateFormat::SevenZip),
        ("trip.tar.gz", CreateFormat::TarGz),
    ] {
        let folder = folder();
        let options = CreateOptions {
            format,
            ..CreateOptions::default()
        };
        let path = archive_file_with(folder.path(), name, ITEMS, options);
        let mut window = open_file(path.clone(), cx);
        window.press("end cmd-backspace cmd-s");
        assert_eq!(paths(&open(&path)).len(), ITEMS.len() - 1, "{name}");
    }
}

#[gpui_kit::test]
fn a_second_return_after_saving_keeps_the_archive(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "trip.zip", ITEMS);
    let values = Values {
        moves_to_trash: true,
        ..Values::default()
    };
    let mut window = TestWindow::open(values, cx, |window, cx| {
        ArchiveView::new(archive.clone(), window, cx)
    });
    window.press("end cmd-backspace");
    window.tab_to("Save changes");
    window.press("enter enter");
    assert_eq!(window.change_count(), 0);
    assert!(!folder.path().join("trip").exists());
    assert!(window.desktop.trash.borrow().is_empty());
    assert_eq!(
        paths(&open(&archive)),
        ["trip/.DS_Store", "trip/photos/a.jpg", "trip/photos/b.jpg"]
    );
}
