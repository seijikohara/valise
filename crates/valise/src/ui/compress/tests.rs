//! Tests with the whole window for a new archive.

use std::fs;

use gpui_kit::TestAppContext;
use tempfile::TempDir;
use valise_core::{CreateFormat, Level};

use super::*;
use crate::{
    settings::Values,
    testing::{TestWindow, folder, open, write},
};

fn open_items(
    names: &[&str],
    values: Values,
    cx: &mut TestAppContext,
) -> (TempDir, TestWindow<CompressView>) {
    let folder = folder();
    for name in names {
        write(&folder.path().join(name), name.repeat(200).as_bytes());
    }
    let items = vec![folder.path().join("trip")];
    let window = TestWindow::open(values, cx, |window, cx| {
        CompressView::new(items, window, cx)
    });
    (folder, window)
}

/// Returns the paths of all files in an archive.
fn files(archive: &std::path::Path) -> Vec<String> {
    let archive = open(archive);
    let ids = archive
        .ids()
        .filter(|id| archive.entry(*id).children.is_empty());
    let mut paths: Vec<String> = ids.map(|id| archive.entry_path(id)).collect();
    paths.sort();
    paths
}

const ITEMS: &[&str] = &["trip/plan.txt", "trip/.DS_Store", "trip/.git/HEAD"];

#[gpui_kit::test]
fn return_creates_the_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.read(|view, _| {
        let survey = view.survey.as_ref().unwrap().as_ref().unwrap();
        assert_eq!((survey.files, survey.excluded), (2, 1));
    });
    window.press("enter");
    let path = folder.path().join("trip.zip");
    assert_eq!(files(&path), ["trip/.git/HEAD", "trip/plan.txt"]);
    window.click("show-in-finder");
    assert_eq!(*window.desktop.revealed.borrow(), [path]);
    // The field with the focus is gone, but the keys of the window still work.
    window.press("cmd-,");
    assert!(window.has_dialog());
}

#[gpui_kit::test]
fn the_choices_change_the_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.click(("format", 1_usize));
    window.click("omit-developer-files");
    window.click("protect");
    window.input("right");
    assert!(window.read(|view, _| view.form.problem().is_some()));
    window.press("tab");
    window.input("right");
    assert_eq!(window.read(|view, _| view.form.problem()), None);
    window.click("create");
    let path = folder.path().join("trip.7z");
    assert_eq!(files(&path), ["trip/plan.txt"]);
    assert!(open(&path).is_encrypted());
}

#[gpui_kit::test]
fn the_arrows_select_a_choice(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(ITEMS, Values::default(), cx);
    // The first focus is in the name, and the next one on the button for the folder.
    window.press("tab tab right right right left");
    assert_eq!(window.read(|view, _| view.form.format), CreateFormat::TarGz);
    window.press("tab right");
    assert_eq!(window.read(|view, _| view.form.level), Level::Best);
}

#[gpui_kit::test]
fn the_user_selects_the_size_of_the_parts(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(ITEMS, Values::default(), cx);
    let size = |window: &TestWindow<CompressView>| {
        window.read(|view, _| (view.form.problem(), view.form.options().part_size))
    };
    window.click("split");
    window.press("down enter");
    assert_eq!(size(&window), (None, Some(25_000_000)));
    window.click("split");
    window.press("end enter");
    assert!(window.read(|view, _| view.form.problem().is_some()));
    // The field for the size has the focus.
    window.input("7");
    assert_eq!(size(&window), (None, Some(7_000_000)));
    window.click("split");
    window.press("home enter");
    assert_eq!(size(&window), (None, None));
}

#[gpui_kit::test]
fn a_held_return_only_selects_the_size(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.click("split");
    window.press("end enter");
    window.input("7");
    window.release("7");
    window.click("split");
    window.press("home enter");
    window.click("split");
    window.press("end");
    window.hold("enter");
    window.read(|view, _| assert!(view.is_editing()));
    window.release("enter");
    window.press("enter");
    assert!(folder.path().join("trip.zip").exists());
}

#[gpui_kit::test]
fn the_first_return_after_voiceover_selected_the_size_creates_the_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.click("split");
    window.press("end enter");
    window.input("7");
    window.release("7");
    window.click("split");
    window.press("home enter");
    // VoiceOver selects a row without a key.
    let split = window.read(|view, _| view.inputs.split.clone());
    window.cx.update(|_, cx| {
        split.update(cx, |_, cx| {
            cx.emit(SelectEvent::Confirm(Some(Split::Other.label())));
        });
    });
    window.settle();
    assert_eq!(window.read(|view, _| view.form.split), Split::Other);
    window.press_down("enter");
    assert!(folder.path().join("trip.zip").exists());
}

#[gpui_kit::test]
fn the_metadata_of_the_mac_is_a_choice(cx: &mut TestAppContext) {
    const TAG: &str = "com.apple.metadata:_kMDItemUserTags";
    let (folder, mut window) = open_items(&["trip/plan.txt"], Values::default(), cx);
    let plan = folder.path().join("trip/plan.txt");
    let flags = rustix::fs::XattrFlags::empty();
    rustix::fs::setxattr(&plan, TAG, b"Red", flags).unwrap();
    window.click("keep-mac-metadata");
    assert!(window.read(|view, _| view.form.keeps_mac_metadata));
    window.click("create");
    let path = folder.path().join("trip.zip");
    assert_eq!(files(&path), ["__MACOSX/trip/._plan.txt", "trip/plan.txt"]);
}

#[gpui_kit::test]
fn an_existing_archive_is_a_question(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    let path = folder.path().join("trip.zip");
    fs::write(&path, "old").unwrap();
    window.click("create");
    assert!(window.has_dialog());
    window.click("cancel");
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert!(window.desktop.replaced.lock().unwrap().is_empty());
    window.click("create");
    window.click("confirm");
    assert_eq!(files(&path).len(), 2);
    let replaced = window.desktop.replaced.lock().unwrap();
    assert_eq!(*replaced, [std::path::Path::new("trip.zip")]);
}

#[gpui_kit::test]
fn a_volume_without_a_trash_needs_a_second_permission(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    let path = folder.path().join("trip.zip");
    fs::write(&path, "old").unwrap();
    *window.desktop.replace_error.lock().unwrap() = Some("The volume has no trash.".to_owned());
    for answer in ["enter", "escape"] {
        window.click("create");
        window.click("confirm");
        assert!(window.has_dialog());
        // The first focus is on "Cancel".
        window.press(answer);
        assert!(!window.has_dialog());
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }
    window.click("create");
    window.click("confirm");
    window.click("confirm");
    assert_eq!(files(&path).len(), 2);
}

#[gpui_kit::test]
fn the_permission_to_replace_belongs_to_one_file(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    let path = folder.path().join("trip.zip");
    let other = folder.path().join("other");
    for path in [&path, &other.join("trip.zip")] {
        write(path, b"old");
    }
    // The panel for the folder does not block the window.
    window.click("select-folder");
    window.click("create");
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![other.clone()]));
    window.settle();
    window.click("confirm");
    assert!(window.has_dialog());
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(fs::read(other.join("trip.zip")).unwrap(), b"old");
    window.click("confirm");
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(files(&other.join("trip.zip")).len(), 2);
}

#[gpui_kit::test]
fn an_error_leaves_the_form_open(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    fs::rename(folder.path().join("trip"), folder.path().join("moved")).unwrap();
    window.click("create");
    window.read(|view, _| {
        assert!(matches!(&view.state, State::Editing { error: Some(error) } if !error.is_empty()));
    });
}

#[gpui_kit::test]
fn the_list_of_items_changes(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.click(("remove", 0_usize));
    window.read(|view, _| {
        assert!(view.form.items.is_empty() && view.survey.is_none());
    });
    let view = window.view.clone();
    let plan = folder.path().join("trip/plan.txt");
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| view.receive(&[plan], window, cx));
    });
    window.settle();
    window.read(|view, _| {
        let survey = view.survey.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(survey.files, 1);
    });
}

#[gpui_kit::test]
fn the_settings_select_the_choices(cx: &mut TestAppContext) {
    let values = Values {
        format: CreateFormat::TarZst,
        omits_mac_files: false,
        omits_developer_files: true,
        ..Values::default()
    };
    let (folder, mut window) = open_items(ITEMS, values, cx);
    window.press("enter");
    let path = folder.path().join("trip.tar.zst");
    assert_eq!(files(&path), ["trip/.DS_Store", "trip/plan.txt"]);
}

#[gpui_kit::test]
fn the_window_has_the_height_of_its_content(cx: &mut TestAppContext) {
    let (_folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.settle();
    let height = |window: &mut TestWindow<CompressView>| {
        window
            .cx
            .update(|window, _| f32::from(window.viewport_size().height))
    };
    let before = height(&mut window);
    window.click("protect");
    window.settle();
    assert!(height(&mut window) > before);
    window.click("protect");
    window.click("create");
    window.settle();
    assert!(height(&mut window) < before);
}

#[gpui_kit::test]
fn a_held_return_in_the_commands_creates_no_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    window.press("cmd-k");
    window.input("larger text");
    window.press_down("enter");
    // The name has the focus again.
    assert!(!window.has_dialog());
    assert_eq!(window.focused_role().as_deref(), Some("TextInput"));
    window.repeat("enter");
    window.release("enter");
    assert!(window.read(|view, _| view.is_editing()));
    window.press("enter");
    assert!(folder.path().join("trip.zip").exists());
}

#[gpui_kit::test]
fn voiceover_reads_the_texts_of_a_new_archive(cx: &mut TestAppContext) {
    let (folder, mut window) = open_items(ITEMS, Values::default(), cx);
    let location = format::path(folder.path());
    let survey = window.read(|view, _| describe(view.survey.as_ref().unwrap().as_ref().unwrap()));
    window.expect_spoken(&["New archive", "trip", &location, "Folder", "Parts", &survey]);
    window.expect_spoken(&["Finder tags, extended attributes, and access control lists"]);
    // The field has the name, so the visible text beside it has no node.
    assert!(
        !window
            .accessible_names("Label")
            .contains(&"Name".to_owned())
    );
    window.expect_spoken(&["Name"]);
    window.press("enter");
    window.expect_spoken(&["The archive is ready", "trip.zip", "2 files"]);
}
