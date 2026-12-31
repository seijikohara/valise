//! Commands, key bindings, and menus.

use gpui_kit::{
    Action, App, ClickEvent, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window, actions,
    component::input,
};

use crate::settings::{Settings, Values};

/// The key context of all windows.
pub const WINDOW_CONTEXT: &str = "Valise";
/// The key context of the list of an archive.
pub const LIST_CONTEXT: &str = "ValiseList";

/// The website of the project.
pub const WEBSITE: &str = env!("CARGO_PKG_REPOSITORY");

actions!(
    valise,
    [
        /// Shows the version of the app.
        About,
        /// Shows the settings.
        ShowSettings,
        /// Closes the app.
        Quit,
        /// Hides the windows.
        Hide,
        /// Hides the windows of all other apps.
        HideOthers,
        /// Shows the windows of all apps.
        ShowAll,
        /// Opens the website of the project.
        OpenWebsite,
        /// Selects archives to open.
        OpenArchive,
        /// Selects files for a new archive.
        CompressFiles,
        /// Extracts the selected items, or all items.
        Extract,
        /// Selects a folder, and extracts the items into it.
        ExtractTo,
        /// Reads all items, and reports the damaged ones.
        TestArchive,
        /// Selects files to add to the archive.
        AddFiles,
        /// Asks for a new name of the selected item.
        RenameItem,
        /// Removes the selected items from the archive.
        RemoveItems,
        /// Takes back the unsaved changes of the selected items.
        RevertItems,
        /// Writes the archive with all changes.
        SaveChanges,
        /// Forgets all unsaved changes.
        DiscardChanges,
        /// Shows the archive in the Finder.
        ShowInFinder,
        /// Reads the archive again.
        Reload,
        /// Closes the window.
        CloseWindow,
        /// Moves the window to the Dock.
        Minimize,
        /// Resizes the window to fit the screen.
        Zoom,
        /// Moves the keyboard focus to the search field.
        Find,
        /// Shows or hides the details of the selected item.
        ToggleDetails,
        /// Shows or hides the files that macOS made for its own use.
        ToggleMacMetadata,
        /// Makes the text larger.
        LargerText,
        /// Makes the text smaller.
        SmallerText,
        /// Gives the text its original size.
        ResetTextSize,
        /// Selects the encoding of the names.
        SelectEncoding,
        /// Shows all commands.
        ShowCommands,
        /// Moves the selection to the next row.
        SelectNext,
        /// Moves the selection to the previous row.
        SelectPrevious,
        /// Extends the selection to the next row.
        ExtendNext,
        /// Extends the selection to the previous row.
        ExtendPrevious,
        /// Moves the selection to the first row.
        SelectFirst,
        /// Moves the selection to the last row.
        SelectLast,
        /// Selects all rows.
        SelectAllRows,
        /// Removes the selection.
        SelectNone,
        /// Shows the content of the selected folder.
        Expand,
        /// Hides the content of the selected folder, or selects its parent.
        Collapse,
    ]
);

/// Registers the commands that work without a window, the keys, and the menus.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| crate::work::quit(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &OpenWebsite, cx| cx.open_url(WEBSITE));
    cx.on_action(|_: &LargerText, cx| {
        Settings::update(cx, |values| values.change_text_size(true));
    });
    cx.on_action(|_: &SmallerText, cx| {
        Settings::update(cx, |values| values.change_text_size(false));
    });
    cx.on_action(|_: &ResetTextSize, cx| Settings::update(cx, Values::reset_text_size));

    let window = Some(WINDOW_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        // The text size also changes in front of a window, such as in the settings.
        KeyBinding::new("cmd-=", LargerText, None),
        // The key that types a plus sign needs Shift on most keyboards.
        KeyBinding::new("cmd-+", LargerText, None),
        KeyBinding::new("cmd--", SmallerText, None),
        KeyBinding::new("cmd-0", ResetTextSize, None),
        KeyBinding::new("cmd-,", ShowSettings, window),
        KeyBinding::new("cmd-o", OpenArchive, window),
        KeyBinding::new("cmd-n", CompressFiles, window),
        KeyBinding::new("cmd-e", Extract, window),
        KeyBinding::new("shift-cmd-e", ExtractTo, window),
        KeyBinding::new("cmd-t", TestArchive, window),
        KeyBinding::new("shift-cmd-a", AddFiles, window),
        KeyBinding::new("cmd-s", SaveChanges, window),
        KeyBinding::new("alt-cmd-r", ShowInFinder, window),
        KeyBinding::new("cmd-r", Reload, window),
        KeyBinding::new("cmd-w", CloseWindow, window),
        KeyBinding::new("cmd-m", Minimize, window),
        KeyBinding::new("cmd-f", Find, window),
        KeyBinding::new("alt-cmd-p", ToggleDetails, window),
        KeyBinding::new("shift-cmd-.", ToggleMacMetadata, window),
        KeyBinding::new("cmd-k", ShowCommands, window),
        // The arrow keys lead to the list of an archive if no element has the focus.
        KeyBinding::new("down", SelectNext, window),
        KeyBinding::new("up", SelectPrevious, window),
    ]);

    let list = Some(LIST_CONTEXT);
    // The list handles Return itself, because a binding also acts on a held key.
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, list),
        KeyBinding::new("up", SelectPrevious, list),
        KeyBinding::new("shift-down", ExtendNext, list),
        KeyBinding::new("shift-up", ExtendPrevious, list),
        KeyBinding::new("home", SelectFirst, list),
        KeyBinding::new("end", SelectLast, list),
        KeyBinding::new("cmd-up", SelectFirst, list),
        KeyBinding::new("cmd-down", SelectLast, list),
        KeyBinding::new("right", Expand, list),
        KeyBinding::new("left", Collapse, list),
        KeyBinding::new("cmd-a", SelectAllRows, list),
        KeyBinding::new("escape", SelectNone, list),
        KeyBinding::new("f2", RenameItem, list),
        KeyBinding::new("cmd-backspace", RemoveItems, list),
        KeyBinding::new("alt-cmd-backspace", RevertItems, list),
    ]);
    cx.set_menus(menus());
}

/// Returns a click handler that runs `action`. Buttons, menus, and keys
/// therefore share one implementation.
pub fn dispatch(
    action: impl Action + Clone,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx)
}

fn menus() -> Vec<Menu> {
    let menu = |name: &'static str, items: Vec<MenuItem>| Menu::new(name).items(items);
    vec![
        menu(
            "Valise",
            vec![
                MenuItem::action("About Valise", About),
                MenuItem::separator(),
                MenuItem::action("Settings…", ShowSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide Valise", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit Valise", Quit),
            ],
        ),
        menu(
            "File",
            vec![
                MenuItem::action("Open…", OpenArchive),
                MenuItem::action("Compress…", CompressFiles),
                MenuItem::separator(),
                MenuItem::action("Show in Finder", ShowInFinder),
                MenuItem::action("Close Window", CloseWindow),
            ],
        ),
        menu(
            "Edit",
            vec![
                MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find", Find),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Show or Hide Details", ToggleDetails),
                MenuItem::action("Show or Hide Mac Metadata", ToggleMacMetadata),
                MenuItem::action("Encoding of the Names…", SelectEncoding),
                MenuItem::separator(),
                MenuItem::action("Larger Text", LargerText),
                MenuItem::action("Smaller Text", SmallerText),
                MenuItem::action("Original Text Size", ResetTextSize),
                MenuItem::separator(),
                MenuItem::action("Reload", Reload),
                MenuItem::action("All Commands…", ShowCommands),
            ],
        ),
        menu(
            "Archive",
            vec![
                MenuItem::action("Extract", Extract),
                MenuItem::action("Extract to…", ExtractTo),
                MenuItem::separator(),
                MenuItem::action("Add Files…", AddFiles),
                MenuItem::action("Rename…", RenameItem),
                MenuItem::action("Remove from Archive", RemoveItems),
                MenuItem::action("Take Back Changes of Selection", RevertItems),
                MenuItem::separator(),
                MenuItem::action("Save Changes", SaveChanges),
                MenuItem::action("Discard Changes…", DiscardChanges),
                MenuItem::separator(),
                MenuItem::action("Test Archive", TestArchive),
            ],
        ),
        menu(
            "Window",
            vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
            ],
        ),
        menu(
            "Help",
            vec![MenuItem::action("Valise on GitHub", OpenWebsite)],
        ),
    ]
}
