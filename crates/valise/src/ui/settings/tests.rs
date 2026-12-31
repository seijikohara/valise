//! Tests of the settings, the list of commands, and the information about the app.

use std::path::PathBuf;

use gpui_kit::TestAppContext;

use super::*;
use crate::{
    desktop::Desktop as _,
    testing::TestWindow,
    ui::start::{self, StartView},
};

fn open_settings(cx: &mut TestAppContext) -> TestWindow<StartView> {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    window.press("cmd-,");
    window
}

fn values(window: &TestWindow<StartView>) -> Values {
    window.read(|_, cx| Settings::get(cx).clone())
}

#[gpui_kit::test]
fn every_change_applies_at_once(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click(("on-open", 1_usize));
    window.click(("destination", 1_usize));
    window.click("move-to-trash");
    window.click("reveal-items");
    window.click(1_usize);
    window.click(("default-format", 1_usize));
    window.click(("default-level", 0_usize));
    window.click("default-omit-mac-files");
    window.click("default-omit-developer-files");
    let expected = Values {
        on_open: OnOpen::Extract,
        destination: Destination::Ask,
        moves_to_trash: true,
        reveals_items: true,
        format: CreateFormat::SevenZip,
        level: LEVELS[0],
        omits_mac_files: false,
        omits_developer_files: true,
        ..Values::default()
    };
    assert_eq!(values(&window), expected);
    window.click("done");
    assert!(!window.has_dialog());
}

#[gpui_kit::test]
fn the_text_size_has_keys_and_buttons(cx: &mut TestAppContext) {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    let size = |window: &TestWindow<StartView>| window.read(|_, cx| Settings::get(cx).text_size);
    let rem = |window: &mut TestWindow<StartView>| window.cx.update(|window, _| window.rem_size());
    let width = |window: &mut TestWindow<StartView>| {
        window.cx.update(|window, _| window.viewport_size().width)
    };
    let expected = |size: u8| start::window_size(f32::from(size) / 16.).width;
    let original = size(&window);
    window.press("cmd-=");
    assert!(size(&window) > original);
    assert_eq!(rem(&mut window), px(f32::from(size(&window))));
    // The size of the window is fixed, so it follows the text.
    assert_eq!(width(&mut window), expected(size(&window)));
    window.press("cmd-+ cmd-0");
    assert_eq!(size(&window), original);
    assert_eq!(width(&mut window), start::WINDOW_SIZE.width);
    window.press("cmd--");
    assert!(size(&window) < original);

    window.press("cmd-,");
    window.click("larger-text");
    assert_eq!(size(&window), original);
    window.click("larger-text");
    window.click("reset-text");
    window.click("smaller-text");
    assert!(size(&window) < original);
    // The keys also work in front of the window.
    window.press("cmd-0");
    assert_eq!(size(&window), original);
}

#[gpui_kit::test]
fn the_app_starts_with_the_saved_text_size(cx: &mut TestAppContext) {
    let values = Values {
        text_size: 20,
        ..Values::default()
    };
    let mut window = TestWindow::open(values, cx, StartView::new);
    let size = window.cx.update(|window, _| window.rem_size());
    assert_eq!(size, px(20.));
}

#[gpui_kit::test]
fn one_folder_needs_a_folder(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click(("destination", 2_usize));
    assert_eq!(values(&window).destination, Destination::SameFolder);
    window
        .cx
        .simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/Trips")]));
    window.settle();
    let changed = values(&window);
    assert_eq!(changed.destination, Destination::Folder);
    assert_eq!(changed.folder, Some("/Trips".into()));
    // The next change needs no question.
    window.click(("destination", 0_usize));
    window.click(("destination", 2_usize));
    assert_eq!(values(&window).destination, Destination::Folder);
}

#[gpui_kit::test]
fn a_switch_changes_the_default_app(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    let utility = PathBuf::from("/Archive Utility.app");
    let set = |extension: &str| {
        let mut apps = window.desktop.apps.borrow_mut();
        apps.insert(extension.to_owned(), vec![utility.clone()]);
    };
    FILE_TYPES
        .iter()
        .flat_map(|file_type| file_type.extensions)
        .for_each(|extension| set(extension));
    window.click("done");
    window.press("cmd-,");
    window.click(2_usize);
    let default = |window: &TestWindow<StartView>, extension: &str| {
        window.desktop.apps.borrow()[extension][0].clone()
    };
    let own = window.desktop.own_app().unwrap();
    assert_eq!(default(&window, "zip"), utility);
    window.click(("open-with-valise", 0_usize));
    assert_eq!(default(&window, "zip"), own);
    assert_eq!(default(&window, "7z"), utility);
    window.click(("open-with-valise", 0_usize));
    assert_eq!(default(&window, "zip"), utility);
    window.click("use-for-all");
    assert_eq!(default(&window, "tzst"), own);
    assert_eq!(values(&window).previous_apps["tzst"], utility);
}

#[gpui_kit::test]
fn the_list_of_commands_runs_a_command(cx: &mut TestAppContext) {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    window.press("cmd-k");
    window.input("sett");
    window.press("enter");
    assert!(window.has(("on-open", 1_usize)));
    window.click("done");
    window.press("cmd-k");
    // This command needs an archive.
    window.input("test archive");
    window.press("enter");
    assert!(window.has_dialog());
}

#[gpui_kit::test]
fn the_information_about_the_app_has_links(cx: &mut TestAppContext) {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    window.cx.update(|window, cx| {
        window.dispatch_action(Box::new(crate::actions::About), cx);
    });
    window.settle();
    window.click("website");
    let website = crate::actions::WEBSITE;
    assert_eq!(window.cx.opened_url().as_deref(), Some(website));
    window.click("license");
    let license = format!("{website}/blob/main/LICENSE");
    assert_eq!(window.cx.opened_url(), Some(license));
}
