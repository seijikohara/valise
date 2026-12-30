//! Texts for sizes, numbers, times, and paths.

use std::{
    path::{MAIN_SEPARATOR, Path},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};
use valise_core::Progress;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;

/// The symbol for a character that changes the direction of the text.
const DIRECTION: char = '⇄';
/// The symbol for a control character without a picture.
const HIDDEN: char = '␦';

/// Returns a size in the units of the Finder, such as "12.4 MB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1_000 {
        return count(usize::try_from(bytes).unwrap_or_default(), "byte");
    }
    #[expect(clippy::cast_precision_loss, reason = "the text has three digits")]
    let mut value = bytes as f64 / 1_000.;
    let mut unit = 0;
    // 999.5 would become "1000".
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1_000.;
        unit += 1;
    }
    let digits = usize::from(value < 99.95 && unit > 0);
    let text = format!("{value:.digits$}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    format!("{text} {}", UNITS[unit])
}

/// Returns a share in percent, such as "35%". A small share is not zero.
pub fn percent(share: f64) -> String {
    if share > 0. && share < 1. {
        "<1%".to_owned()
    } else {
        format!("{share:.0}%")
    }
}

/// Returns the size of a new archive compared with its content.
pub fn ratio(archive: u64, content: u64) -> Option<String> {
    #[expect(clippy::cast_precision_loss, reason = "the text has two digits")]
    (content > 0).then(|| percent(archive as f64 * 100. / content as f64))
}

/// Describes the speed and the remaining time, such as "120 MB/s, 5 s left".
pub fn speed(progress: &Progress) -> String {
    if progress.bytes_per_second == 0 {
        return String::new();
    }
    let speed = format!("{}/s", size(progress.bytes_per_second));
    let rest = progress
        .total_bytes
        .map(|total| total.saturating_sub(progress.bytes) / progress.bytes_per_second);
    match rest {
        Some(rest) => format!("{speed}, {} left", duration(Duration::from_secs(rest + 1))),
        None => speed,
    }
}

fn duration(time: Duration) -> String {
    match time.as_secs() {
        seconds @ 0..MINUTE => format!("{seconds} s"),
        seconds @ MINUTE..HOUR => format!("{} min", seconds.div_ceil(MINUTE)),
        seconds => format!("{} h", seconds.div_ceil(HOUR)),
    }
}

/// Returns a date and a time, such as "12 Mar 2026, 14:05".
pub fn date(time: Timestamp) -> String {
    time.to_zoned_datetime(TimeZone::system())
        .strftime("%-d %b %Y, %H:%M")
        .to_string()
}

/// Returns a date, such as "12 Mar 2026".
pub fn day(time: Timestamp) -> String {
    time.to_zoned_datetime(TimeZone::system())
        .strftime("%-d %b %Y")
        .to_string()
}

/// Returns a number with its noun, such as "1 file" or "2 files".
pub fn count(number: usize, noun: &str) -> String {
    let digits = digits(number);
    if number == 1 {
        format!("{digits} {noun}")
    } else {
        format!("{digits} {noun}s")
    }
}

/// Returns a number with a separator between the thousands.
pub fn digits(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Returns a name or a message with visible symbols instead of invisible characters.
///
/// A name can contain characters that change the direction of the text, or start a new
/// line. They can hide the real extension of a file. Use the result only on the screen.
pub fn visible(text: &str) -> String {
    text.chars().map(visible_character).collect()
}

fn visible_character(character: char) -> char {
    /// The block "Control Pictures" has the order of the control characters.
    const PICTURES: u32 = 0x2400;
    let code = u32::from(character);
    match character {
        '\0'..='\u{1F}' => char::from_u32(PICTURES + code).unwrap_or(HIDDEN),
        // The three characters start a new line.
        '\u{85}' | '\u{2028}' | '\u{2029}' => '␤',
        '\u{7F}'..='\u{9F}' => HIDDEN,
        '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {
            DIRECTION
        }
        character => character,
    }
}

/// Returns a path for the screen with `~` instead of the home folder.
pub fn path(path: &Path) -> String {
    let text = std::env::home_dir()
        .and_then(|home| {
            let rest = path.strip_prefix(home).ok()?;
            Some(if rest.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~{MAIN_SEPARATOR}{}", rest.display())
            })
        })
        .unwrap_or_else(|| path.display().to_string());
    visible(&text)
}

/// Returns the name of a file for the screen.
pub fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    visible(&name.to_string_lossy())
}

/// Returns the short path of the folder that contains a file.
pub fn location(path: &Path) -> String {
    path.parent().map(self::path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_has_the_units_of_the_finder() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(1_000), "1 KB");
        assert_eq!(size(12_400), "12 KB");
        assert_eq!(size(999_499), "999 KB");
        assert_eq!(size(999_999), "1 MB");
        assert_eq!(size(12_440_000), "12.4 MB");
        assert_eq!(size(124_400_000), "124 MB");
        assert_eq!(size(5_000_000_000), "5 GB");
        assert_eq!(size(u64::MAX), "18447 PB");
    }

    #[test]
    fn a_small_share_is_not_zero() {
        assert_eq!(percent(0.), "0%");
        assert_eq!(percent(0.2), "<1%");
        assert_eq!(percent(34.6), "35%");
        assert_eq!(ratio(25, 100).as_deref(), Some("25%"));
        assert_eq!(ratio(25, 0), None);
    }

    #[test]
    fn the_speed_shows_the_remaining_time() {
        let progress = |bytes, total_bytes| Progress {
            bytes,
            total_bytes,
            bytes_per_second: 1_000_000,
            ..Progress::default()
        };
        assert_eq!(speed(&progress(0, Some(9_500_000))), "1 MB/s, 10 s left");
        assert_eq!(speed(&progress(0, Some(90_000_000))), "1 MB/s, 2 min left");
        assert_eq!(speed(&progress(5, None)), "1 MB/s");
        assert_eq!(speed(&Progress::default()), "");
    }

    #[test]
    fn numbers_have_a_noun() {
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(1_234_567, "file"), "1,234,567 files");
    }

    #[test]
    fn an_invisible_character_has_a_symbol() {
        assert_eq!(visible("photo\u{202E}gpj.exe"), "photo⇄gpj.exe");
        for direction in "\u{61C}\u{200E}\u{200F}\u{202A}\u{2066}\u{2069}".chars() {
            assert_eq!(visible(&format!("a{direction}")), "a⇄");
        }
        assert_eq!(visible("a\nb\r\t\0"), "a␊b␍␉␀");
        assert_eq!(
            visible("\u{1F}\u{7F}\u{85}\u{9F}\u{2028}\u{2029}"),
            "␟␦␤␦␤␤"
        );
        for name in ["旅 1.txt", "שלום.txt", "e\u{301} 👩\u{200D}🚀"] {
            assert_eq!(visible(name), name);
        }
        let folder = Path::new("/a\nb/c\u{202E}.zip");
        assert_eq!(
            (name(folder), location(folder)),
            ("c⇄.zip".into(), "/a␊b".into())
        );
    }

    #[test]
    fn a_path_is_short() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(path(&home), "~");
        assert_eq!(location(&home.join("Downloads/a.zip")), "~/Downloads");
        assert_eq!(name(Path::new("/tmp/a.zip")), "a.zip");
    }
}
