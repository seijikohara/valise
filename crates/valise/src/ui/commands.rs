//! The list of all commands.

use std::path::PathBuf;

use gpui_kit::{App, Window, component::WindowExt as _};

use super::palette::{self, Entry, Run};
use crate::{
    actions::{
        About, AddFiles, CloseWindow, CompressFiles, DiscardChanges, Extract, ExtractTo, Find,
        LargerText, OpenArchive, OpenWebsite, Reload, RemoveItems, RenameItem, ResetTextSize,
        RevertItems, SaveChanges, SelectEncoding, ShowInFinder, ShowSettings, SmallerText,
        TestArchive, ToggleDetails, ToggleMacMetadata,
    },
    assets::IconName,
    format,
    settings::Settings,
    windows,
};

/// Shows the commands that work in the window now, and the latest archives.
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let mut entries = commands();
    entries.retain(|entry| match &entry.run {
        Run::Action(action) => window.is_action_available(action.as_ref(), cx),
        Run::Call(_) => true,
    });
    entries.extend(recent_archives(cx));
    palette::open("Search the commands", entries, window, cx);
}

fn recent_archives(cx: &App) -> Vec<Entry> {
    let open = |path: &PathBuf| {
        let path = path.clone();
        move |_: &mut Window, cx: &mut App| windows::open(path.clone(), cx)
    };
    Settings::get(cx)
        .recent
        .iter()
        .map(|path| {
            Entry::call(
                "Recent archives",
                IconName::FileArchive,
                format::name(path),
                open(path),
            )
            .detail(format::location(path))
        })
        .collect()
}

fn commands() -> Vec<Entry> {
    const ARCHIVE: &str = "Archive";
    const VIEW: &str = "View";
    const APP: &str = "App";
    vec![
        Entry::action(ARCHIVE, IconName::PackageOpen, "Extract", Extract),
        Entry::action(ARCHIVE, IconName::FolderOpen, "Extract to…", ExtractTo),
        Entry::action(ARCHIVE, IconName::Plus, "Add Files…", AddFiles),
        Entry::action(ARCHIVE, IconName::Pencil, "Rename…", RenameItem),
        Entry::action(ARCHIVE, IconName::Trash, "Remove from Archive", RemoveItems),
        Entry::action(
            ARCHIVE,
            IconName::Undo,
            "Take Back Changes of Selection",
            RevertItems,
        ),
        Entry::action(ARCHIVE, IconName::Save, "Save Changes", SaveChanges),
        Entry::action(ARCHIVE, IconName::X, "Discard Changes…", DiscardChanges),
        Entry::action(ARCHIVE, IconName::ShieldCheck, "Test Archive", TestArchive),
        Entry::action(ARCHIVE, IconName::Folder, "Show in Finder", ShowInFinder),
        Entry::action(ARCHIVE, IconName::RefreshCw, "Reload", Reload),
        Entry::action(VIEW, IconName::Search, "Find", Find),
        Entry::action(
            VIEW,
            IconName::Languages,
            "Encoding of the Names…",
            SelectEncoding,
        ),
        Entry::action(
            VIEW,
            IconName::PanelRight,
            "Show or Hide Details",
            ToggleDetails,
        ),
        Entry::action(
            VIEW,
            IconName::Eye,
            "Show or Hide Mac Metadata",
            ToggleMacMetadata,
        ),
        Entry::action(VIEW, IconName::ALargeSmall, "Larger Text", LargerText),
        Entry::action(VIEW, IconName::ALargeSmall, "Smaller Text", SmallerText),
        Entry::action(
            VIEW,
            IconName::ALargeSmall,
            "Original Text Size",
            ResetTextSize,
        ),
        Entry::action(APP, IconName::FileArchive, "Open…", OpenArchive),
        Entry::action(APP, IconName::Package, "Compress…", CompressFiles),
        Entry::action(APP, IconName::Settings, "Settings…", ShowSettings),
        Entry::action(APP, IconName::X, "Close Window", CloseWindow),
        Entry::action(APP, IconName::Info, "About Valise", About),
        Entry::action(APP, IconName::ExternalLink, "Valise on GitHub", OpenWebsite),
    ]
}
