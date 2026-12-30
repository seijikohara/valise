//! The report about an operation that an earlier run of the app did not complete.

use gpui_kit::{App, SharedString, Window};
use valise_core::Recovery;

use super::dialogs::{self, Report};
use crate::format;

/// Shows which replaced items are back, and why the others are not.
pub fn report(recovery: &Recovery, window: &mut Window, cx: &mut App) {
    dialogs::report(describe(recovery), window, cx);
}

fn describe(recovery: &Recovery) -> Report {
    let (restored, failures) = (&recovery.restored, &recovery.failures);
    let mut text = "Valise ended before an operation was complete.".to_owned();
    if !restored.is_empty() {
        text.push_str(
            " The items that it was about to replace are in their folders again. An item has a \
             number if the folder already contains a new item with its name.",
        );
    }
    if !failures.is_empty() {
        text.push_str(
            " Some items are still in a hidden folder. Valise tries to move them back at its next \
             start.",
        );
    }
    let title = match restored.len() {
        0 => "Valise did not move all items back".to_owned(),
        1 => "1 item is back in its folder".to_owned(),
        count => format!("{} are back in their folders", format::count(count, "item")),
    };
    let restored_rows = restored.iter().map(|path| {
        let name = SharedString::from(format::name(path));
        (name, format::location(path).into())
    });
    let failure_rows = failures
        .iter()
        .map(|error| ("Not moved back".into(), error.to_string().into()));
    Report {
        title: title.into(),
        text: text.into(),
        rows: restored_rows.chain(failure_rows).collect(),
        items: restored.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use valise_core::Error;

    use super::*;

    #[test]
    fn the_report_names_each_item() {
        let report = describe(&Recovery {
            restored: vec!["/a/plan 2.txt".into(), "/b/trip".into()],
            failures: vec![Error::AlreadyExists(PathBuf::from("/c"))],
        });
        assert_eq!(report.title, "2 items are back in their folders");
        assert!(report.text.contains("next start"));
        assert_eq!(report.rows[0], ("plan 2.txt".into(), "/a".into()));
        assert_eq!(report.rows.len(), 3);
        assert_eq!(report.items.len(), 2);

        let failure = describe(&Recovery {
            failures: vec![Error::Canceled],
            ..Recovery::default()
        });
        assert_eq!(failure.title, "Valise did not move all items back");
        assert!(!failure.text.contains("in their folders again"));
    }
}
