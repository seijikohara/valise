//! Tests with the whole window of an archive.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{Modifiers, TestAppContext, test::TestWindowExt as _};
use tempfile::TempDir;
use valise_core::CreateOptions;

use super::*;
use crate::{
    actions::SelectEncoding,
    settings::Values,
    testing::{TestWindow, archive_file, archive_file_with, fixture, folder},
};

pub(super) const ITEMS: &[(&str, &[u8])] = &[
    ("trip/photos/a.jpg", &[1; 600]),
    ("trip/photos/b.jpg", &[2; 300]),
    ("trip/plan.txt", b"Monday"),
    ("trip/.DS_Store", b"x"),
];

pub(super) fn open_file(path: PathBuf, cx: &mut TestAppContext) -> TestWindow<ArchiveView> {
    TestWindow::open(Values::default(), cx, |window, cx| {
        ArchiveView::new(path, window, cx)
    })
}

pub(super) fn open_items(cx: &mut TestAppContext) -> (TempDir, TestWindow<ArchiveView>) {
    let folder = folder();
    let archive = archive_file(folder.path(), "trip.zip", ITEMS);
    (folder, open_file(archive, cx))
}

/// Opens an archive with the password "right".
pub(super) fn open_encrypted(cx: &mut TestAppContext) -> (TempDir, TestWindow<ArchiveView>) {
    let folder = folder();
    let options = CreateOptions {
        password: Some("right".to_owned()),
        ..CreateOptions::default()
    };
    let archive = archive_file_with(folder.path(), "trip.zip", ITEMS, options);
    (folder, open_file(archive, cx))
}

impl TestWindow<ArchiveView> {
    /// Returns the visible names. A star marks the selected ones.
    pub(super) fn rows(&self) -> Vec<String> {
        self.read(|view, _| {
            let listing = view.listing().unwrap();
            let row = |row: &Row| {
                let is_selected = view.list.selection.contains(&row.id);
                let mark = if is_selected { "*" } else { "" };
                format!("{}{mark}", listing.entry(row.id).name)
            };
            view.list.rows.iter().map(row).collect()
        })
    }
}

#[gpui_kit::test]
fn the_keyboard_moves_in_the_tree(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    assert_eq!(window.rows(), ["trip", "photos", "plan.txt"]);
    window.press("down down right");
    assert_eq!(
        window.rows(),
        ["trip", "photos*", "a.jpg", "b.jpg", "plan.txt"]
    );
    window.press("right shift-down");
    assert_eq!(
        window.rows(),
        ["trip", "photos", "a.jpg*", "b.jpg*", "plan.txt"]
    );
    window.press("left left");
    assert_eq!(window.rows(), ["trip", "photos*", "plan.txt"]);
    window.press("cmd-a");
    assert_eq!(window.rows(), ["trip*", "photos*", "plan.txt*"]);
    // The folder contains the other items.
    assert_eq!(window.read(|view, _| view.selected_tops().len()), 1);
    window.press("escape shift-cmd-.");
    assert_eq!(window.rows(), ["trip", ".DS_Store", "photos", "plan.txt"]);
}

#[gpui_kit::test]
fn a_search_shows_a_list(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("cmd-f");
    window.input("JPG");
    assert_eq!(window.rows(), ["a.jpg", "b.jpg"]);
    window.press("enter");
    assert_eq!(window.rows(), ["a.jpg*", "b.jpg"]);
}

#[gpui_kit::test]
fn the_band_selects_items(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.click(("segment", 0_usize));
    assert_eq!(window.rows(), ["trip", "photos*", "plan.txt"]);
}

#[gpui_kit::test]
fn the_mouse_selects_and_opens(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    let id = |window: &TestWindow<ArchiveView>, row: usize| {
        window.read(|view, _| ("item", view.list.rows[row].id.index()))
    };
    let (photos, plan) = (id(&window, 1), id(&window, 2));
    window.click(photos);
    window.cx.update(|window, cx| {
        window.click_with_modifiers(plan, Modifiers::command(), cx);
    });
    assert_eq!(window.rows(), ["trip", "photos*", "plan.txt*"]);
    window
        .cx
        .update(|window, cx| window.double_click(photos, cx));
    assert_eq!(window.rows().len(), 5);
}

#[gpui_kit::test]
fn return_extracts_everything(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("enter");
    let plan = folder.path().join("trip/plan.txt");
    assert_eq!(fs::read(plan).unwrap(), b"Monday");
    assert!(!folder.path().join("trip/.DS_Store").exists());
    assert!(!window.read(|view, _| view.is_busy()));
    window.click("show-in-finder");
    assert_eq!(
        *window.desktop.revealed.borrow(),
        [folder.path().join("trip")]
    );
}

#[gpui_kit::test]
fn the_button_extracts_the_selection(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("end");
    window.click("extract");
    assert!(folder.path().join("plan.txt").exists());
    assert!(!folder.path().join("trip").exists());
    // The second extraction finds the first one.
    window.click("extract");
    window.click("keep-both");
    assert!(folder.path().join("plan 2.txt").exists());
}

#[gpui_kit::test]
fn the_selected_folder_gets_the_items_of_the_earlier_list(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("end shift-cmd-e");
    // The panel for the folder does not block the window.
    let items = [&[("trip/a map.txt", &b"map"[..])], ITEMS].concat();
    let options = CreateOptions {
        replaces: true,
        ..CreateOptions::default()
    };
    archive_file_with(folder.path(), "trip.zip", &items, options);
    window.press("cmd-r");
    let target = folder.path().join("target");
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![target.clone()]));
    window.settle();
    // Another item now has the identifier of the selected one.
    let names = |folder: &Path| fs::read_dir(folder).map_or(0, |entries| entries.count());
    assert_eq!(names(&target), 0);
    // The user gets an explanation.
    assert_eq!(window.notices(), 1);
}

#[gpui_kit::test]
fn a_selected_folder_ends_the_question(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("end shift-cmd-e");
    // A second extraction would end the first one.
    assert!(window.read(|view, _| view.is_busy()));
    window.cx.simulate_path_prompt_response(|_| None);
    window.settle();
    assert!(!window.read(|view, _| view.is_busy()));
    window.press("shift-cmd-e");
    let target = folder.path().join("target");
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![target.clone()]));
    window.settle();
    assert_eq!(fs::read(target.join("plan.txt")).unwrap(), b"Monday");
}

#[gpui_kit::test]
fn a_password_opens_the_content(cx: &mut TestAppContext) {
    let (folder, mut window) = open_encrypted(cx);
    window.press("cmd-e");
    window.input("wrong");
    window.press("enter");
    assert!(!folder.path().join("trip").exists());
    window.press("cmd-a");
    window.input("right");
    window.press("enter");
    assert!(folder.path().join("trip").exists());
    assert_eq!(
        window.read(|view, _| view.password.clone()).as_deref(),
        Some("right")
    );
}

#[gpui_kit::test]
fn encrypted_names_need_a_password(cx: &mut TestAppContext) {
    let mut window = open_file(fixture("encrypted-names.7z"), cx);
    assert!(window.read(|view, _| matches!(view.state, State::Locked { .. })));
    window.input("wrong");
    window.click("submit-password");
    assert!(window.read(|view, _| view.listing().is_none()));
    window.press("cmd-a");
    window.input("12345678");
    window.press("enter");
    assert!(window.read(|view, _| view.listing().is_some()));
}

#[gpui_kit::test]
fn a_reload_keeps_the_view(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("down down right down");
    archive_file_with(
        folder.path(),
        "trip.zip",
        &[ITEMS, &[("trip/map.pdf", b"map")]].concat(),
        CreateOptions {
            replaces: true,
            ..CreateOptions::default()
        },
    );
    window.press("cmd-r");
    assert_eq!(
        window.rows(),
        ["trip", "map.pdf", "photos", "a.jpg*", "b.jpg", "plan.txt"]
    );
}

#[gpui_kit::test]
fn an_unknown_file_has_an_explanation(cx: &mut TestAppContext) {
    let folder = folder();
    let path = folder.path().join("a.zip");
    fs::write(&path, "no archive").unwrap();
    let window = open_file(path, cx);
    window.read(|view, _| {
        assert!(matches!(&view.state, State::Failed(error) if error.contains("a.zip")));
    });
}

#[gpui_kit::test]
fn the_details_show_the_selected_file(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("end");
    window.read(|view, cx| {
        assert!(view.details.text(cx).is_some_and(|text| text == "Monday"));
    });
    window.press("home");
    window.read(|view, cx| assert!(view.details.text(cx).is_none()));
    window.press("end alt-cmd-p");
    window.read(|view, cx| {
        assert!(view.details.text(cx).is_none());
        assert!(Settings::get(cx).hides_details);
    });
    assert!(!window.has("details"));
}

#[gpui_kit::test]
fn a_password_shows_the_preview(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_encrypted(cx);
    window.press("end");
    window.click("enter-password");
    window.input("right");
    window.press("enter");
    window.read(|view, cx| {
        assert!(view.details.text(cx).is_some_and(|text| text == "Monday"));
    });
}

#[gpui_kit::test]
fn a_test_finds_a_damaged_file(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("cmd-t");
    assert_eq!(window.notices(), 1);
    let path = folder.path().join("trip.zip");
    let mut data = fs::read(&path).unwrap();
    let name = b"trip/photos/a.jpg";
    let start = data.windows(name.len()).position(|part| part == name);
    // The first bytes after the name and the extra data belong to the content.
    let start = start.unwrap();
    let extra = u16::from_le_bytes([data[start - 2], data[start - 1]]);
    let content = start + name.len() + usize::from(extra);
    data[content + 1] ^= 0xFF;
    fs::write(&path, data).unwrap();
    // The test never mixes two versions of the file.
    window.press("cmd-t");
    assert!(!window.has_dialog());
    window.press("cmd-r cmd-t");
    assert!(window.has_dialog());
    assert!(!window.read(|view, _| view.is_busy()));
}

#[gpui_kit::test]
fn a_test_asks_for_the_password(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_encrypted(cx);
    window.press("cmd-t");
    window.input("right");
    window.press("enter");
    assert_eq!(window.notices(), 1);
}

#[gpui_kit::test]
fn the_list_has_the_focus_after_the_password(cx: &mut TestAppContext) {
    /// The library gives the focus back after the movement of a canceled dialog.
    const MOVEMENT: Duration = Duration::from_millis(250);
    let (_folder, mut window) = open_encrypted(cx);
    window.press("cmd-t escape");
    window.cx.executor().advance_clock(MOVEMENT);
    window.settle();
    window.press("home");
    assert_eq!(window.rows(), ["trip*", "photos", "plan.txt"]);
    window.press("cmd-t");
    // A wrong password moves the focus to the field again.
    for password in ["wrong", "right"] {
        window.input(password);
        window.press("enter cmd-a");
    }
    window.press("end");
    assert!(!window.has_dialog());
    assert_eq!(window.rows(), ["trip", "photos", "plan.txt*"]);
}

#[gpui_kit::test]
fn the_names_change_with_the_encoding(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    assert_eq!(window.rows(), ["京都旅行の写真の一覧.txt"]);
    window.press("down");
    window.show_encodings();
    window.click(("encoding", 6_usize));
    let rows = window.rows();
    assert!(
        rows[0].ends_with(".txt*") && !rows[0].contains('京'),
        "{rows:?}"
    );
    // The selection of the user survives a new reading.
    window.press("cmd-r");
    assert_eq!(window.rows(), rows);
}

/// Opens an archive whose names are in Shift_JIS.
fn open_japanese(folder: &Path, cx: &mut TestAppContext) -> TestWindow<ArchiveView> {
    let path = folder.join("a.zip");
    let (name, _, _) = encoding_rs::SHIFT_JIS.encode("京都旅行の写真の一覧.txt");
    fs::write(&path, raw_zip(&name)).unwrap();
    open_file(path, cx)
}

impl TestWindow<ArchiveView> {
    fn show_encodings(&mut self) {
        self.cx
            .update(|window, cx| window.dispatch_action(Box::new(SelectEncoding), cx));
        self.settle();
    }

    fn encoding(&self) -> NameEncoding {
        self.read(|view, _| view.listing().unwrap().archive().encoding().unwrap())
    }
}

#[gpui_kit::test]
fn the_arrows_compare_the_encodings(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    window.show_encodings();
    let names = window.accessible_names("RadioButton");
    assert_eq!(names.len(), NameEncoding::ALL.len());
    assert!(
        names[1].ends_with("(Shift_JIS): 京都旅行の写真の一覧.txt"),
        "{names:?}"
    );
    // One step leads to the current encoding. The list stays open while the names change.
    window.press("tab");
    assert_eq!(window.focused_role().as_deref(), Some("RadioButton"));
    for (key, encoding) in [
        ("down", NameEncoding::ALL[2]),
        ("up", NameEncoding::ALL[1]),
        ("up", NameEncoding::ALL[0]),
    ] {
        window.press(key);
        assert_eq!(window.encoding(), encoding, "{key}");
        assert!(window.has(("encoding", 0_usize)), "{key}");
    }
    window.press("escape");
    assert!(!window.has(("encoding", 0_usize)));
}

#[gpui_kit::test]
fn a_click_on_an_encoding_closes_the_list(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    // The second encoding is the current one.
    for index in [1_usize, 6] {
        window.show_encodings();
        window.click(("encoding", index));
        assert!(!window.has(("encoding", index)), "{index}");
    }
}

#[gpui_kit::test]
fn the_last_selection_of_an_encoding_wins(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // The second selection arrives before the names have the first encoding.
            view.set_encoding(NameEncoding::Cp437, window, cx);
            view.set_encoding(NameEncoding::ShiftJis, window, cx);
        });
    });
    window.settle();
    assert_eq!(window.encoding(), NameEncoding::ShiftJis);
}

#[gpui_kit::test]
fn the_unsaved_changes_keep_the_encoding(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    window.press("down cmd-backspace");
    window.show_encodings();
    window.press("tab down");
    assert_eq!(window.encoding(), NameEncoding::ALL[1]);
    assert_eq!(window.notices(), 1);
    assert!(!window.has(("encoding", 0_usize)));
}

#[gpui_kit::test]
fn a_name_cannot_hide_its_extension(cx: &mut TestAppContext) {
    let folder = folder();
    let name = "photo\u{202E}gpj.exe\n";
    let archive = archive_file(folder.path(), "a.zip", &[(name, b"x")]);
    let mut window = open_file(archive, cx);
    let label = |window: &mut TestWindow<ArchiveView>| {
        let row = window.read(|view, _| ("item", view.list.rows[0].id.index()));
        let label = window
            .cx
            .update(|window, _| window.find(row).label().map(ToString::to_string));
        label.unwrap()
    };
    assert_eq!(label(&mut window), "photo⇄gpj.exe␊");
    // The disk gets the exact name.
    window.press("cmd-e");
    assert!(folder.path().join(name).exists());
}

// The background threads end in another order each time.
#[gpui_kit::test(iterations = 20)]
fn a_new_reading_replaces_the_work_of_an_encoding(cx: &mut TestAppContext) {
    let folder = folder();
    let path = folder.path().join("a.zip");
    let write = |name: &str| {
        let (name, _, _) = encoding_rs::SHIFT_JIS.encode(name);
        fs::write(&path, raw_zip(&name)).unwrap();
    };
    write("a 京都.txt");
    let mut window = open_file(path.clone(), cx);
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.set_encoding(NameEncoding::Cp437, window, cx);
            write("b 京都.txt");
            view.reload(window, cx);
        });
    });
    window.settle();
    let rows = window.rows();
    assert!(
        rows[0].starts_with("b ") && !rows[0].contains('京'),
        "{rows:?}"
    );
}

impl TestWindow<ArchiveView> {
    /// Drags a visible item out of the window.
    fn drag_out(&mut self, name: &str) {
        let id = self.read(|view, _| {
            let listing = view.listing().unwrap();
            let named = |id: &&EntryId| listing.entry(**id).name == name;
            *view.list.order.iter().find(named).unwrap()
        });
        let row = ("item", id.index());
        let start = self
            .cx
            .update(|window, _| window.find(row).bounds().center());
        let (left, none) = (gpui_kit::MouseButton::Left, Modifiers::default());
        self.cx.simulate_mouse_down(start, left, none);
        for position in [
            start + gpui_kit::point(px(20.), px(0.)),
            gpui_kit::point(px(-20.), px(-20.)),
        ] {
            self.cx.simulate_mouse_move(position, left, none);
        }
        self.settle();
    }

    /// Answers the latest drag, as the Finder does after a drop. Returns the result, or
    /// `None` if the user canceled the drop.
    fn drop_file(&mut self, position: usize, target: &Path) -> Option<Result<(), String>> {
        let (sender, mut result) = futures_channel::oneshot::channel();
        let on_end = Box::new(move |result| drop(sender.send(result)));
        let drag = self.desktop.drag.borrow();
        let (_, on_drop) = drag.as_ref().unwrap();
        on_drop(position, target.to_owned(), on_end);
        drop(drag);
        self.settle();
        result.try_recv().ok().flatten()
    }

    fn dragged(&self) -> Vec<(String, bool)> {
        let drag = self.desktop.drag.borrow();
        let files = drag.iter().flat_map(|(files, _)| files);
        files
            .map(|file| (file.name.clone(), file.is_folder))
            .collect()
    }
}

#[gpui_kit::test]
fn the_finder_gets_the_dragged_items(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    // The item below the pointer is outside the selection, so the drag replaces it.
    window.press("down down");
    window.drag_out("plan.txt");
    assert_eq!(window.rows(), ["trip", "photos", "plan.txt*"]);
    assert_eq!(window.dragged(), [("plan.txt".to_owned(), false)]);
    window.press("shift-up");
    window.drag_out("photos");
    let both = [("photos".to_owned(), true), ("plan.txt".to_owned(), false)];
    assert_eq!(window.dragged(), both);
    // Nothing exists before the drop. The other app selects the names.
    let target = |name: &str| folder.path().join(name);
    assert!(!target("photos").exists());
    assert_eq!(window.drop_file(0, &target("photos")), Some(Ok(())));
    assert_eq!(window.drop_file(1, &target("plan 2.txt")), Some(Ok(())));
    assert_eq!(fs::read(target("photos/b.jpg")).unwrap().len(), 300);
    assert_eq!(fs::read(target("plan 2.txt")).unwrap(), b"Monday");
    assert!(!target("plan.txt").exists());
    // A problem has an explanation in the window and in the other app.
    let result = window.drop_file(1, &target("trip.zip/plan.txt"));
    assert!(result.is_some_and(|result| result.is_err()));
    assert_eq!(window.notices(), 1);
}

#[gpui_kit::test]
fn a_drag_of_encrypted_items_needs_the_password(cx: &mut TestAppContext) {
    let (folder, mut window) = open_encrypted(cx);
    window.drag_out("photos");
    assert!(window.dragged().is_empty());
    window.input("right");
    window.press("enter");
    window.drag_out("photos");
    let target = folder.path().join("photos");
    assert_eq!(window.drop_file(0, &target), Some(Ok(())));
    assert!(target.join("a.jpg").exists());
}

/// Returns a ZIP file with an empty file, whose name has no Unicode mark.
fn raw_zip(name: &[u8]) -> Vec<u8> {
    let length = u16::try_from(name.len()).unwrap().to_le_bytes();
    let common = [&[20, 0, 0, 0, 0, 0][..], &[0; 16], &length, &[0, 0]].concat();
    let file = [b"PK\x03\x04", &*common, name].concat();
    let directory = [b"PK\x01\x02\x14\x00", &*common, &[0; 14], name].concat();
    let size = u32::try_from(directory.len()).unwrap().to_le_bytes();
    let start = u32::try_from(file.len()).unwrap().to_le_bytes();
    let end = [
        b"PK\x05\x06\0\0\0\0\x01\0\x01\0",
        &size[..],
        &start,
        &[0, 0],
    ]
    .concat();
    [file, directory, end].concat()
}

#[gpui_kit::test]
fn a_held_shortcut_leaves_the_search_empty(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("cmd-f");
    // The user releases the Command key first, so the letter repeats.
    window.repeat("f");
    window.release("f");
    assert!(!window.read(|view, cx| view.is_searching(cx)));
    window.hold("f");
    assert_eq!(window.read(|view, cx| view.search.read(cx).value()), "ffff");
}

#[gpui_kit::test]
fn a_second_return_after_stop_starts_no_extraction(cx: &mut TestAppContext) {
    const MAX_STEPS: usize = 40;
    let (folder, mut window) = open_items(cx);
    window.cx.update(|window, cx| {
        // The test of the archive waits until the end of the function.
        window.press("cmd-t", cx);
        let has_focus = (0..MAX_STEPS).any(|_| {
            window.press("tab", cx);
            window.find("stop").focused() == Some(true)
        });
        assert!(has_focus);
        window.press("enter", cx);
    });
    window.settle();
    assert!(!window.has("stop"));
    // A complete test has a message.
    assert_eq!(window.notices(), 0);
    window.press("enter");
    assert!(!folder.path().join("trip").exists());
}

#[gpui_kit::test]
fn the_keys_of_the_window_work_after_a_failed_reload(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    fs::remove_file(folder.path().join("trip.zip")).unwrap();
    window.press("cmd-r");
    assert!(window.read(|view, _| matches!(view.state, State::Failed(_))));
    window.press("cmd-,");
    assert!(window.has_dialog());
    window.press("escape");
    window.cx.executor().advance_clock(Duration::from_secs(1));
    window.settle();
    // The window does not exist after the key.
    window.cx.update(|window, cx| window.press("cmd-w", cx));
    window.cx.run_until_parked();
    assert!(window.cx.windows().is_empty());
}

#[gpui_kit::test]
fn no_item_leaves_the_archive_while_the_names_change(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    window.press("down");
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // The names with the new encoding arrive after the end of the function.
            view.set_encoding(NameEncoding::Cp437, window, cx);
            view.extract(false, window, cx);
            view.drag_out(window, cx);
        });
    });
    window.settle();
    assert_eq!(names(folder.path()), ["a.zip"]);
    assert!(window.dragged().is_empty());
    // The disk gets the names of the window.
    assert_eq!(window.encoding(), NameEncoding::Cp437);
    let name = window.read(|view, _| {
        let listing = view.listing().unwrap();
        listing.entry(view.list.order[0]).name.clone()
    });
    window.press("cmd-e");
    assert!(folder.path().join(name).exists());
}

/// Returns the names in a folder.
fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

impl TestWindow<ArchiveView> {
    /// Opens the menu of a row, and moves to an item with the key ↓.
    fn open_menu(&mut self, row: usize, steps: usize) {
        let row = self.read(|view, _| ("item", view.list.rows[row].id.index()));
        self.cx.update(|window, cx| window.right_click(row, cx));
        self.settle();
        self.press(&"down ".repeat(steps));
    }
}

#[gpui_kit::test]
fn a_held_return_in_the_search_extracts_nothing(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.press("cmd-f");
    window.input("plan");
    window.hold("enter");
    window.release("enter");
    assert_eq!(window.rows(), ["plan.txt*"]);
    assert_eq!(names(folder.path()), ["trip.zip"]);
    // The next press extracts the result.
    window.press("enter");
    assert_eq!(names(folder.path()), ["plan.txt", "trip.zip"]);
}

#[gpui_kit::test]
fn a_held_return_on_rename_extracts_nothing(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.open_menu(2, 4);
    window.press_down("enter");
    assert!(window.has_dialog());
    window.repeat("enter");
    window.release("enter");
    assert_eq!(names(folder.path()), ["trip.zip"]);
}

#[gpui_kit::test]
fn a_held_return_on_remove_extracts_nothing(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.open_menu(2, 5);
    window.press_down("enter");
    assert_eq!(window.read(|view, _| view.edit.count()), 1);
    window.repeat("enter");
    window.release("enter");
    assert_eq!(names(folder.path()), ["trip.zip"]);
}

#[gpui_kit::test]
fn the_menu_of_a_row_shows_the_key_return(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    window.open_menu(2, 1);
    assert!(window.cx.debug_bounds("kbd:enter").is_some());
    // VoiceOver reads the keys as part of the names.
    let commands = window.accessible_names("MenuItem");
    assert_eq!(
        commands,
        [
            "Extract, ⏎",
            "Extract to…, ⇧⌘E",
            "Add files…, ⇧⌘A",
            "Rename…, F2",
            "Remove from the archive, ⌘⌫"
        ]
    );
    window.press("enter");
    assert_eq!(names(folder.path()), ["plan.txt", "trip.zip"]);
}

#[gpui_kit::test]
fn a_reload_closes_the_list_of_the_encodings(cx: &mut TestAppContext) {
    let folder = folder();
    let mut window = open_japanese(folder.path(), cx);
    window.show_encodings();
    window.press("tab down");
    assert!(window.has(("encoding", 0_usize)));
    window.press("cmd-r");
    assert!(window.read(|view, _| view.listing().is_some()));
    assert!(!window.has(("encoding", 0_usize)));
}

#[gpui_kit::test]
fn the_list_keeps_the_focus_during_a_reload(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("down cmd-r");
    assert_eq!(window.focused_role().as_deref(), Some("List"));
    window.press("down");
    assert_eq!(window.rows(), ["trip", "photos*", "plan.txt"]);
}

#[gpui_kit::test]
fn the_arrows_start_in_the_list_after_the_password(cx: &mut TestAppContext) {
    for key in ["down", "up"] {
        let mut window = open_file(fixture("encrypted-names.7z"), cx);
        window.input("12345678");
        window.press("enter");
        window.press(key);
        assert_eq!(window.rows(), ["bar.txt*"], "{key}");
        assert_eq!(window.focused_role().as_deref(), Some("List"), "{key}");
    }
}

#[gpui_kit::test]
fn the_arrows_stay_in_a_field(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.press("end");
    for field in ["f2", "cmd-f"] {
        window.press(field);
        window.press("up down up");
        assert_eq!(
            window.focused_role().as_deref(),
            Some("TextInput"),
            "{field}"
        );
        assert_eq!(window.rows(), ["trip", "photos", "plan.txt*"], "{field}");
        window.press("escape");
        window.cx.executor().advance_clock(Duration::from_secs(1));
        window.settle();
    }
}

#[gpui_kit::test]
fn voiceover_reads_the_texts_of_an_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(cx);
    let path = folder.path().join("trip.zip");
    let size = format::size(fs::metadata(&path).unwrap().len());
    let summary = format!("ZIP, 3 files, 906 bytes, {size} compressed");
    let location = format::location(&path);
    window.expect_spoken(&["trip.zip", &summary, "ZIP archive", "Location", &location]);
    // The list, the band, and the details describe the selected file.
    window.press("end");
    let (row, texts) = window.read(|view, _| {
        let content = view.content().unwrap();
        let id = view.list.rows[2].id;
        let entry = content.listing.entry(id);
        let modified = entry.modified.unwrap();
        let compressed = format::size(content.listing.compressed(id).unwrap());
        let day = format::day(modified);
        let description = format!("Text, 6 bytes, {compressed} compressed, {day}");
        (id, [description, format::date(modified)])
    });
    let (label, description) = window.cx.update(|window, _| {
        let row = window.find(("item", row.index()));
        let text = |text: Option<&str>| text.unwrap().to_owned();
        (text(row.label()), text(row.description()))
    });
    assert_eq!((label.as_str(), &description), ("plan.txt", &texts[0]));
    window.expect_spoken(&["Modified", &texts[1], "photos", "900 bytes"]);
}

#[gpui_kit::test]
fn voiceover_reads_whether_a_folder_is_open(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    let states = |window: &mut TestWindow<ArchiveView>| -> Vec<String> {
        let ids: Vec<_> = window.read(|view, _| view.list.rows.iter().map(|row| row.id).collect());
        window.cx.update(|window, _| {
            let descriptions = ids.iter().map(|id| {
                let row = window.find(("item", id.index()));
                row.description().unwrap().to_owned()
            });
            descriptions
                .map(|text| text.split(", ").take(2).collect::<Vec<_>>().join(", "))
                .collect()
        })
    };
    let (open, closed) = ("Expanded, Folder", "Collapsed, Folder");
    assert_eq!(states(&mut window), [open, closed, "Text, 6 bytes"]);
    window.press("home left");
    assert_eq!(states(&mut window), [closed]);
}

#[gpui_kit::test]
fn voiceover_reads_a_message(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(cx);
    window.cx.update(|window, cx| {
        window.dispatch_action(Box::new(TestArchive), cx);
    });
    window.settle();
    window.expect_spoken(&["The archive has no errors", "Valise read 4 files"]);
}
