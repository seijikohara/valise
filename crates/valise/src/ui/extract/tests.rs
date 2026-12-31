//! Tests with the whole window.

use std::{fs, path::Path};

use gpui_kit::{TestAppContext, test::TestWindowExt as _};
use valise_core::{CreateFormat, CreateOptions};

use super::*;
use crate::{
    settings::{Destination, Values},
    testing::{TestWindow, archive_file, archive_file_with, folder, write},
};

/// Opens the window with a damaged archive at the end, so that it stays open.
fn open_archives(
    mut paths: Vec<PathBuf>,
    folder: &Path,
    values: Values,
    cx: &mut TestAppContext,
) -> TestWindow<ExtractView> {
    let broken = folder.join("broken.zip");
    write(&broken, b"no archive");
    paths.push(broken);
    TestWindow::open(values, cx, |window, cx| ExtractView::new(paths, window, cx))
}

/// Returns the first letters of the states.
fn states(window: &TestWindow<ExtractView>) -> String {
    let letter = |row: &Row| match &row.state {
        State::Waiting => 'w',
        State::Reading { .. } => 'r',
        State::Asking => 'a',
        State::Running { .. } => 'x',
        State::Done { .. } => 'd',
        State::Failed(_) => 'f',
    };
    window.read(|view, _| view.rows.iter().map(letter).collect())
}

#[gpui_kit::test]
fn a_problem_keeps_the_window_open(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
    let mut window = open_archives(vec![archive], folder.path(), Values::default(), cx);
    assert_eq!(states(&window), "df");
    assert!(window.has("close-window"));
    window.click(("show", 0_usize));
    let item = folder.path().join("b.txt");
    assert_eq!(*window.desktop.revealed.borrow(), [item]);
}

#[gpui_kit::test]
fn an_archive_outside_the_trash_is_a_problem(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
    let mut window = open_archives(Vec::new(), folder.path(), Values::default(), cx);
    *window.desktop.trash_error.borrow_mut() = Some("The volume has no trash.".to_owned());
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        Settings::update(cx, |values| values.moves_to_trash = true);
        view.update(cx, |view, cx| view.add(vec![archive], window, cx));
    });
    window.settle();
    window.read(|view, _| match &view.rows[1].state {
        State::Done {
            text, has_problem, ..
        } => assert!(
            *has_problem && text.ends_with("The volume has no trash."),
            "{text}"
        ),
        _ => panic!("the extraction is not complete"),
    });
}

#[gpui_kit::test]
fn an_existing_name_is_a_question(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
    fs::write(folder.path().join("b.txt"), "old").unwrap();
    let mut window = open_archives(vec![archive.clone()], folder.path(), Values::default(), cx);
    // The next archive waits for the answer.
    assert_eq!(states(&window), "xw");
    window.press("enter");
    assert_eq!(states(&window), "df");
    assert_eq!(fs::read(folder.path().join("b.txt")).unwrap(), b"old");
    assert_eq!(fs::read(folder.path().join("b 2.txt")).unwrap(), b"new");
    // The user cancels the second try.
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| view.add(vec![archive], window, cx));
    });
    window.settle();
    assert_eq!(states(&window), "dfx");
    window.press("escape");
    assert_eq!(states(&window), "df");
}

#[gpui_kit::test]
fn a_deletion_needs_one_answer(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = archive_file(folder.path(), "a.zip", &[("b.txt", b"new")]);
    let existing = folder.path().join("b.txt");
    fs::write(&existing, "old").unwrap();
    let mut window = open_archives(vec![archive.clone()], folder.path(), Values::default(), cx);
    *window.desktop.replace_error.lock().unwrap() = Some("The volume has no trash.".to_owned());
    window.click("replace");
    assert!(window.has_dialog());
    // The first focus is on "Cancel".
    window.press("enter");
    assert_eq!(states(&window), "f");
    assert_eq!(fs::read(&existing).unwrap(), b"old");
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| view.add(vec![archive], window, cx));
    });
    window.settle();
    window.click("replace");
    window.click("confirm");
    assert_eq!(states(&window), "fd");
    assert_eq!(fs::read(&existing).unwrap(), b"new");
}

#[gpui_kit::test]
fn encrypted_names_need_the_password_once(cx: &mut TestAppContext) {
    let folder = folder();
    let options = CreateOptions {
        format: CreateFormat::SevenZip,
        password: Some("right".to_owned()),
        encrypts_names: true,
        ..CreateOptions::default()
    };
    let archive = archive_file_with(folder.path(), "a.7z", &[("b.txt", b"new")], options);
    let mut window = open_archives(vec![archive], folder.path(), Values::default(), cx);
    assert_eq!(states(&window), "aw");
    for (password, expected) in [("wrong", "aw"), ("right", "df")] {
        window.press("cmd-a");
        window.input(password);
        window.press("enter");
        assert_eq!(states(&window), expected);
    }
    assert!(folder.path().join("b.txt").exists());
}

#[gpui_kit::test]
fn each_archive_can_have_another_folder(cx: &mut TestAppContext) {
    let folder = folder();
    let archive = |name| archive_file(folder.path(), name, &[("b.txt", b"new")]);
    let archives = vec![archive("a.zip"), archive("b.zip")];
    let values = Values {
        destination: Destination::Ask,
        ..Values::default()
    };
    let mut window = open_archives(archives, folder.path(), values, cx);
    assert_eq!(states(&window), "aww");
    let target = folder.path().join("target");
    fs::create_dir(&target).unwrap();
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![target.clone()]));
    window.settle();
    assert!(target.join("b.txt").exists());
    // Without a folder, the archive leaves the list.
    assert_eq!(states(&window), "daw");
    window.cx.simulate_path_prompt_response(|_| None);
    window.settle();
    assert_eq!(states(&window), "df");
}

#[gpui_kit::test]
fn a_second_return_after_stop_keeps_the_next_archive(cx: &mut TestAppContext) {
    let folder = folder();
    let items = ["a", "b"].map(|name| (format!("{name}.zip"), format!("{name}.txt")));
    let archives =
        items.map(|(name, item)| archive_file(folder.path(), &name, &[(&item, &b"new"[..])]));
    let mut window = open_archives(Vec::new(), folder.path(), Values::default(), cx);
    let view = window.view.clone();
    window.cx.update(|window, cx| {
        view.update(cx, |view, cx| view.add(archives.to_vec(), window, cx));
        // The background threads wait until the end of the function.
        window.press("tab", cx);
        assert_eq!(window.find(("stop", 1_usize)).focused(), Some(true));
        window.press("enter", cx);
        assert_eq!(view.read(cx).rows.len(), 2);
        window.press("enter", cx);
    });
    window.settle();
    assert!(!folder.path().join("a.txt").exists());
    assert!(folder.path().join("b.txt").exists());
    // No button has the focus any more, but the keys of the window still work.
    window.press("cmd-,");
    assert!(window.has_dialog());
}
