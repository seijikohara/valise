//! Tests of the settings, the list of commands, and the information about the app.

use std::path::PathBuf;

use gpui_kit::TestAppContext;

use super::*;
use crate::{
    desktop::Desktop as _,
    testing::TestWindow,
    ui::start::{self, StartView},
};

/// The positions of the pages.
const COMPRESSION: usize = 1;
const FILE_TYPE_PAGE: usize = 2;
const APPEARANCE: usize = 3;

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
    window.click_within("Move the archive to the Trash", "check");
    window.click_within("Show the new items in the Finder", "check");
    window.select_page(COMPRESSION);
    window.click(("default-format", 1_usize));
    window.click(("default-level", 0_usize));
    window.click_within("Leave out the files of macOS", "check");
    window.click_within("Leave out developer folders", "check");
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
    window.press("escape");
    assert!(!window.has_dialog());
}

#[gpui_kit::test]
fn the_keys_reach_the_controls_of_the_settings(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    // The field for the search has the first focus. The pages and the controls follow.
    let mut roles = vec![window.focused_role()];
    for _ in 0..4 {
        window.press("tab");
        roles.push(window.focused_role());
    }
    let expected = ["TextInput", "Tree", "RadioButton", "RadioButton", "Switch"];
    assert_eq!(roles, expected.map(|role| Some(role.to_owned())));
    window.press("space");
    assert!(values(&window).moves_to_trash);
}

#[gpui_kit::test]
fn the_search_finds_a_setting(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.input("rar");
    assert!(window.has(("open-with-valise", 2_usize)));
    assert!(!window.has(("on-open", 0_usize)));
    // The key Return keeps the settings open. The first Escape removes the text.
    window.press("enter");
    assert!(window.has(("open-with-valise", 2_usize)));
    window.press("escape");
    assert_eq!(window.accessible_names("TreeItem").len(), APPEARANCE + 1);
    window.press("escape");
    assert!(!window.has_dialog());
}

#[gpui_kit::test]
fn a_held_shortcut_writes_no_text(cx: &mut TestAppContext) {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    window.press("cmd-,");
    // The user releases the Command key first, so the comma repeats.
    window.repeat(",");
    assert!(window.has(("on-open", 0_usize)));
    window.release(",");
    window.press("t e x t");
    assert!(window.has("larger-text"));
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
    window.select_page(APPEARANCE);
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
    window.press("escape cmd-,");
    window.select_page(FILE_TYPE_PAGE);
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
fn a_failure_is_visible_on_every_page(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    *window.desktop.default_app_error.borrow_mut() = Some("The user said no.".to_owned());
    window.select_page(FILE_TYPE_PAGE);
    window.click(("open-with-valise", 0_usize));
    let alert = "The app for .zip is the same. The user said no.".to_owned();
    assert!(window.accessible_names("Label").contains(&alert));
    window.select_page(COMPRESSION);
    assert!(window.accessible_names("Label").contains(&alert));
    // The next change removes the message.
    *window.desktop.default_app_error.borrow_mut() = None;
    window.select_page(FILE_TYPE_PAGE);
    window.click(("open-with-valise", 0_usize));
    assert!(!window.accessible_names("Label").contains(&alert));
}

#[gpui_kit::test]
fn the_list_of_commands_runs_a_command(cx: &mut TestAppContext) {
    let mut window = TestWindow::open(Values::default(), cx, StartView::new);
    window.press("cmd-k");
    // The user releases the Command key first, so the letter repeats.
    window.repeat("k");
    window.release("k");
    window.input("sett");
    window.press("enter");
    assert!(window.has(("on-open", 1_usize)));
    window.press("escape cmd-k");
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

#[gpui_kit::test]
fn voiceover_reads_the_texts_of_the_settings(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.expect_spoken(&[
        "Extract to",
        "The items are next to the archive",
        "Afterwards",
        "Valise moves the archive only after a complete extraction",
    ]);
    window.select_page(COMPRESSION);
    window.expect_spoken(&["Files that macOS adds, such as .DS_Store"]);
    window.select_page(APPEARANCE);
    window.expect_spoken(&["The size of the text in all windows", "100%"]);
    window.select_page(FILE_TYPE_PAGE);
    window.expect_spoken(&["A switch makes Valise the default app of the Finder"]);
    let groups = window.accessible_names("Group");
    assert!(groups.contains(&"Default app".to_owned()), "{groups:?}");
}
