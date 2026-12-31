//! The settings of the app.
//!
//! macOS keeps the settings in the user defaults. The app reads them at the
//! start, and writes them after every change.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use gpui_kit::{App, Global, Pixels, component::Theme, px};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use valise_core::{CreateFormat, Level};

/// The key in the user defaults.
const KEY: &str = "settings";
/// The number of archives that the app remembers. The list of commands shows all of
/// them, and the first window shows the latest ones.
const RECENT_LIMIT: usize = 20;
/// The text sizes in pixels, from the smallest to the largest.
const TEXT_SIZES: [u8; 9] = [12, 13, 14, 15, 16, 17, 18, 20, 22];
const DEFAULT_TEXT_SIZE: u8 = 16;

/// The values that a user can change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    /// What the app does with an archive from the Finder.
    pub on_open: OnOpen,
    /// Where the button Extract writes the items.
    pub destination: Destination,
    /// The folder for [`Destination::Folder`].
    pub folder: Option<PathBuf>,
    /// Whether the archive moves to the trash after an extraction.
    pub moves_to_trash: bool,
    /// Whether the Finder shows the items after an extraction.
    pub reveals_items: bool,
    /// The format of a new archive.
    #[serde(with = "FormatValue")]
    pub format: CreateFormat,
    /// The strength of the compression.
    #[serde(with = "LevelValue")]
    pub level: Level,
    /// Whether a new archive contains no files that macOS made for its own use.
    pub omits_mac_files: bool,
    /// Whether a new archive contains no files that programs can create again.
    pub omits_developer_files: bool,
    /// Whether the list shows the files that macOS made for its own use.
    pub shows_mac_metadata: bool,
    /// Whether the window hides the details of the selected item.
    pub hides_details: bool,
    /// The size of the text in pixels.
    pub text_size: u8,
    /// The width and the height of the last window with an archive.
    pub window_size: Option<(f32, f32)>,
    /// The latest archives. The first one was open most recently.
    pub recent: Vec<PathBuf>,
    /// The apps that opened a file type before the user selected Valise. The key
    /// is the extension.
    pub previous_apps: BTreeMap<String, PathBuf>,
}

/// What the app does with an archive from the Finder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnOpen {
    /// Shows the items in a window.
    #[default]
    ShowContent,
    /// Extracts all items without a window for the archive.
    Extract,
}

/// Where the button Extract writes the items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Destination {
    /// The folder that contains the archive.
    #[default]
    SameFolder,
    /// The user selects a folder each time.
    Ask,
    /// Always the same folder.
    Folder,
}

/// The names of [`CreateFormat`] in the user defaults.
#[derive(Serialize, Deserialize)]
#[serde(remote = "CreateFormat")]
enum FormatValue {
    Zip,
    SevenZip,
    TarGz,
    TarXz,
    TarZst,
}

/// The names of [`Level`] in the user defaults.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Level")]
enum LevelValue {
    Fast,
    Normal,
    Best,
}

/// The current settings.
#[derive(Debug)]
pub struct Settings {
    values: Values,
    is_saved: bool,
}

impl Global for Settings {}

impl Default for Values {
    fn default() -> Self {
        Self {
            on_open: OnOpen::default(),
            destination: Destination::default(),
            folder: None,
            moves_to_trash: false,
            reveals_items: false,
            format: CreateFormat::default(),
            level: Level::default(),
            omits_mac_files: true,
            omits_developer_files: false,
            shows_mac_metadata: false,
            hides_details: false,
            text_size: DEFAULT_TEXT_SIZE,
            window_size: None,
            recent: Vec::new(),
            previous_apps: BTreeMap::new(),
        }
    }
}

impl Values {
    /// Reads every value on its own. A value that another version of the app
    /// wrote must not reset all other values.
    fn read(text: &str) -> Self {
        let saved: Map<String, Value> = serde_json::from_str(text)
            .inspect_err(|error| log::warn!("the settings are not valid: {error}"))
            .unwrap_or_default();
        let mut values = Self::default();
        for (name, value) in saved {
            let Ok(Value::Object(mut fields)) = serde_json::to_value(&values) else {
                break;
            };
            fields.insert(name.clone(), value);
            match serde_json::from_value(Value::Object(fields)) {
                Ok(changed) => values = changed,
                Err(error) => log::warn!("the setting {name} is not valid: {error}"),
            }
        }
        values
    }

    /// Moves an archive to the start of the list, or adds it.
    pub fn remember(&mut self, archive: &Path) {
        self.forget(archive);
        self.recent.insert(0, archive.to_owned());
        self.recent.truncate(RECENT_LIMIT);
    }

    /// Removes an archive from the list.
    pub fn forget(&mut self, archive: &Path) {
        self.recent.retain(|known| known != archive);
    }

    /// Selects the next larger or smaller text.
    pub fn change_text_size(&mut self, is_larger: bool) {
        let larger = TEXT_SIZES.iter().find(|size| **size > self.text_size);
        let smaller = TEXT_SIZES.iter().rfind(|size| **size < self.text_size);
        if let Some(size) = if is_larger { larger } else { smaller } {
            self.text_size = *size;
        }
    }

    /// Selects the text size of a new installation.
    pub fn reset_text_size(&mut self) {
        self.text_size = DEFAULT_TEXT_SIZE;
    }

    /// Returns the text size in percent of the original one.
    pub fn text_percent(&self) -> u16 {
        u16::from(self.text_size) * 100 / u16::from(DEFAULT_TEXT_SIZE)
    }

    fn text_size(&self) -> Pixels {
        // A damaged file must not make the windows unusable.
        let limits = (TEXT_SIZES[0], TEXT_SIZES[TEXT_SIZES.len() - 1]);
        px(f32::from(self.text_size.clamp(limits.0, limits.1)))
    }
}

impl Settings {
    /// Reads the settings, and makes them available.
    pub fn load(cx: &mut App) {
        let values = valise_macos::read_text(KEY).map(|text| Values::read(&text));
        Self::install(values.unwrap_or_default(), true, cx);
    }

    /// Makes settings available that the app never saves.
    pub fn temporary(values: Values, cx: &mut App) {
        Self::install(values, false, cx);
    }

    fn install(values: Values, is_saved: bool, cx: &mut App) {
        cx.set_global(Self { values, is_saved });
    }

    /// Returns the current values.
    pub fn get(cx: &App) -> &Values {
        &cx.global::<Self>().values
    }

    /// Changes the values, and saves them.
    pub fn update(cx: &mut App, change: impl FnOnce(&mut Values)) {
        let mut values = Self::get(cx).clone();
        change(&mut values);
        if values == *Self::get(cx) {
            return;
        }
        let is_saved = cx.global::<Self>().is_saved;
        if is_saved {
            match serde_json::to_string(&values) {
                Ok(text) => valise_macos::write_text(KEY, &text),
                Err(error) => log::error!("the settings are not saved: {error}"),
            }
        }
        // The assignment informs the observers of the global.
        cx.set_global(Self { values, is_saved });
        Self::apply_text_size(cx);
    }

    /// Gives the text the size in the settings. Call the function after a new theme.
    pub fn apply_text_size(cx: &mut App) {
        let size = Self::get(cx).text_size();
        if Theme::global(cx).font_size != size {
            Theme::update(cx, |theme| theme.font_size = size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_archive_is_the_first() {
        let mut values = Values::default();
        for name in ["/a.zip", "/b.zip", "/a.zip"] {
            values.remember(Path::new(name));
        }
        assert_eq!(values.recent, [Path::new("/a.zip"), Path::new("/b.zip")]);
        values.forget(Path::new("/a.zip"));
        assert_eq!(values.recent, [Path::new("/b.zip")]);
        for number in 0..=RECENT_LIMIT {
            values.remember(Path::new(&number.to_string()));
        }
        assert_eq!(values.recent.len(), RECENT_LIMIT);
    }

    #[test]
    fn the_text_size_has_limits() {
        let mut values = Values::default();
        for _ in TEXT_SIZES {
            values.change_text_size(true);
        }
        assert_eq!(values.text_size, 22);
        for _ in TEXT_SIZES {
            values.change_text_size(false);
        }
        assert_eq!(values.text_size, 12);
        values.reset_text_size();
        assert_eq!(values.text_percent(), 100);
        values.text_size = 200;
        assert_eq!(values.text_size(), px(22.));
    }

    #[test]
    fn missing_and_unknown_values_are_no_problem() {
        let expected = Values {
            moves_to_trash: true,
            format: CreateFormat::TarZst,
            ..Values::default()
        };
        // A later version can add a format or a value.
        let read = Values::read(
            r#"{"moves_to_trash":true,"unknown":1,"level":"Ultra","format":"TarZst"}"#,
        );
        assert_eq!(read, expected);
        assert_eq!(Values::read("{"), Values::default());
        let text = serde_json::to_string(&expected).unwrap();
        assert_eq!(Values::read(&text), expected);
    }
}
